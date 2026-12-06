use crate::{
    HttpClient,
    client::{UpgradeRoute, UpgradeRouteError, is_socks},
};
use http_client::{
    StatusCode, Url,
    http::{HeaderMap, HeaderName, HeaderValue, Version, header},
};
use rustls::{RootCertStore, pki_types::CertificateDer};
use std::{
    error::Error,
    fmt,
    future::{Future, poll_fn},
    io,
    net::{IpAddr, SocketAddr, ToSocketAddrs},
    pin::Pin,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead as _, ReadBuf},
    net::TcpStream,
    task::JoinSet,
};
use tokio_tungstenite::tungstenite::handshake::{client::generate_key, derive_accept_key};
use tracing::Instrument as _;

const MAX_URL_BYTES: usize = 8 * 1024;
const MAX_HEADER_BYTES: usize = 16 * 1024;
const OPEN_TIMEOUT: Duration = Duration::from_secs(10);

/// Allows a test or tour to open a WebSocket directly to one loopback endpoint.
#[derive(Clone, Debug)]
pub struct LoopbackCapability {
    addr: SocketAddr,
    test_root: Option<CertificateDer<'static>>,
}

impl LoopbackCapability {
    pub fn new(addr: SocketAddr) -> Option<Self> {
        (addr.ip().is_loopback() && addr.port() != 0).then_some(Self {
            addr,
            test_root: None,
        })
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Trusts a fixture certificate authority on this endpoint alone.
    #[doc(hidden)]
    pub fn trust_root_der(mut self, der: &[u8]) -> Self {
        self.test_root = Some(CertificateDer::from(der.to_vec()));
        self
    }

    fn matches(&self, url: &Url) -> bool {
        let ip = url
            .host_str()
            .and_then(|host| host.trim_matches(['[', ']']).parse::<IpAddr>().ok());
        ip.zip(url.port_or_known_default())
            .is_some_and(|(ip, port)| SocketAddr::new(ip, port) == self.addr)
    }
}

/// The destination, application headers, and offered subprotocols for one upgrade.
#[must_use]
pub struct WebSocketOptions {
    url: String,
    headers: Vec<(String, String)>,
    protocols: Vec<String>,
    loopback: Option<LoopbackCapability>,
    open_timeout: Duration,
}

impl WebSocketOptions {
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            headers: Vec::new(),
            protocols: Vec::new(),
            loopback: None,
            open_timeout: OPEN_TIMEOUT,
        }
    }

    pub fn loopback(mut self, capability: LoopbackCapability) -> Self {
        self.loopback = Some(capability);
        self
    }

    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    pub fn authorization(self, value: impl Into<String>) -> Self {
        self.header("authorization", value)
    }

    pub fn subprotocol(mut self, protocol: impl Into<String>) -> Self {
        self.protocols.push(protocol.into());
        self
    }

    pub fn open_timeout(&self) -> Duration {
        self.open_timeout
    }

    #[doc(hidden)]
    pub fn with_open_timeout_for_test(mut self, timeout: Duration) -> Self {
        self.open_timeout = OPEN_TIMEOUT.min(timeout);
        self
    }

    fn parse_url(&self) -> Result<Url, WebSocketError> {
        if self.url.len() > MAX_URL_BYTES {
            return Err(WebSocketError::UrlTooLong);
        }
        if self.url.chars().any(char::is_control) {
            return Err(WebSocketError::InvalidUrl);
        }
        let url = Url::parse(&self.url).map_err(|_| WebSocketError::InvalidUrl)?;
        if !matches!(url.scheme(), "http" | "https" | "ws" | "wss") {
            return Err(WebSocketError::DisallowedScheme);
        }
        // The URL parser can repair missing slashes or treat the path as a host.
        let authority = self
            .url
            .split_once("://")
            .map(|(_, rest)| rest.split(['/', '?', '#']).next().unwrap_or_default());
        if authority.is_none_or(|value| value.is_empty() || value.contains(['@', '\\']))
            || !url.has_host()
            || url.fragment().is_some()
        {
            return Err(WebSocketError::InvalidUrl);
        }
        Ok(url)
    }

    fn upgrade_url(&self, mut url: Url) -> Result<Url, WebSocketError> {
        let scheme = match url.scheme() {
            "https" | "wss" => "https",
            _ if self.loopback.as_ref().is_some_and(|cap| cap.matches(&url)) => "http",
            _ => return Err(WebSocketError::DisallowedScheme),
        };
        url.set_scheme(scheme)
            .map_err(|_| WebSocketError::InvalidUrl)?;
        Ok(url)
    }

    fn request_headers(&self) -> Result<HeaderMap, WebSocketError> {
        let mut headers = HeaderMap::new();
        let mut bytes = 0;
        for (name, value) in &self.headers {
            bytes += name.len() + value.len() + 4; // ": " and CRLF
            if bytes > MAX_HEADER_BYTES {
                return Err(WebSocketError::HeadersTooLarge);
            }
            let name = HeaderName::from_bytes(name.as_bytes())
                .map_err(|_| WebSocketError::DisallowedHeader)?;
            if name.as_str().starts_with("sec-websocket-")
                || matches!(
                    name.as_str(),
                    "host"
                        | "cookie"
                        | "cookie2"
                        | "proxy-authorization"
                        | "proxy-authenticate"
                        | "proxy-connection"
                        | "connection"
                        | "keep-alive"
                        | "te"
                        | "trailer"
                        | "transfer-encoding"
                        | "upgrade"
                )
            {
                return Err(WebSocketError::DisallowedHeader);
            }
            let mut value =
                HeaderValue::from_str(value).map_err(|_| WebSocketError::DisallowedHeader)?;
            value.set_sensitive(true);
            headers.append(name, value);
        }

        if !self.protocols.is_empty() {
            bytes += header::SEC_WEBSOCKET_PROTOCOL.as_str().len() + 4;
            for (index, protocol) in self.protocols.iter().enumerate() {
                bytes += protocol.len() + if index == 0 { 0 } else { 2 };
                if bytes > MAX_HEADER_BYTES {
                    return Err(WebSocketError::HeadersTooLarge);
                }
                // HTTP field names and WebSocket subprotocol names share the token grammar.
                HeaderName::from_bytes(protocol.as_bytes())
                    .map_err(|_| WebSocketError::DisallowedHeader)?;
            }
            let mut value = HeaderValue::from_str(&self.protocols.join(", "))
                .map_err(|_| WebSocketError::DisallowedHeader)?;
            value.set_sensitive(true);
            headers.insert(header::SEC_WEBSOCKET_PROTOCOL, value);
        }
        Ok(headers)
    }
}

/// A validated upgrade and the HTTP/1.1 connection handed over by reqwest.
pub struct WebSocketUpgrade {
    stream: zed_reqwest::Upgraded,
    subprotocol: Option<String>,
}

impl WebSocketUpgrade {
    pub fn subprotocol(&self) -> Option<&str> {
        self.subprotocol.as_deref()
    }

    /// Reads raw WebSocket bytes, starting with any bytes received with the 101 response.
    pub async fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        let mut buffer = ReadBuf::new(output);
        poll_fn(|cx| {
            let _runtime = reqwest_client::runtime().enter();
            std::task::ready!(Pin::new(&mut self.stream).poll_read(cx, &mut buffer))
                .map(|()| buffer.filled().len())
                .map_err(|error| io::Error::new(error.kind(), "WebSocket read failed"))
                .into()
        })
        .await
    }
}

/// A WebSocket opening failure with no raw URL, headers, or transport error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WebSocketError {
    InvalidUrl,
    UrlTooLong,
    DisallowedScheme,
    DisallowedHeader,
    HeadersTooLarge,
    BadStatus(u16),
    RedirectRefused(u16),
    InvalidHandshake,
    Unavailable,
    Timeout,
    Proxy,
    Tls,
    Transport,
}

impl fmt::Display for WebSocketError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.reason())?;
        match self {
            Self::BadStatus(status) | Self::RedirectRefused(status) => {
                write!(formatter, " ({status})")
            }
            _ => Ok(()),
        }
    }
}

impl Error for WebSocketError {}

impl WebSocketError {
    fn reason(self) -> &'static str {
        match self {
            Self::InvalidUrl => "invalid WebSocket URL",
            Self::UrlTooLong => "WebSocket URL exceeds the size limit",
            Self::DisallowedScheme => "WebSocket URL scheme refused",
            Self::DisallowedHeader => "WebSocket request header refused",
            Self::HeadersTooLarge => "WebSocket request headers exceed the size limit",
            Self::BadStatus(_) => "unexpected WebSocket status",
            Self::RedirectRefused(_) => "WebSocket redirect refused",
            Self::InvalidHandshake => "invalid WebSocket handshake",
            Self::Unavailable => "HTTP client unavailable",
            Self::Timeout => "WebSocket open timed out",
            Self::Proxy => "WebSocket proxy route failed",
            Self::Tls => "WebSocket TLS handshake failed",
            Self::Transport => "WebSocket transport failed",
        }
    }

    fn is_transport_failure(self) -> bool {
        matches!(
            self,
            Self::Timeout | Self::Proxy | Self::Tls | Self::Transport
        )
    }
}

impl HttpClient {
    pub async fn upgrade_websocket(
        &self,
        options: WebSocketOptions,
    ) -> Result<WebSocketUpgrade, WebSocketError> {
        let deadline = Instant::now() + options.open_timeout;
        let url = options.parse_url();
        let span = tracing::info_span!(
            "websocket-connection",
            caller = %self.caller(),
            host = url.as_ref().ok().and_then(Url::host_str).unwrap_or(""),
        );

        async move {
            let result = async {
                let url = options.upgrade_url(url?)?;
                let headers = options.request_headers()?;
                let loopback = options.loopback.filter(|cap| cap.matches(&url));
                let route = self
                    .upgrade_route(&url, loopback.is_some())
                    .map_err(|error| match error {
                        UpgradeRouteError::Unavailable => WebSocketError::Unavailable,
                        UpgradeRouteError::InvalidProxy => WebSocketError::Proxy,
                    })?;
                let test_root = loopback.and_then(|cap| cap.test_root);
                let mut open = std::pin::pin!(async {
                    tokio::time::timeout_at(
                        deadline.into(),
                        open_websocket(route, url, headers, options.protocols, deadline, test_root),
                    )
                    .await
                    .map_err(|_| WebSocketError::Timeout)?
                });
                poll_fn(|cx| {
                    check_deadline(deadline)?;
                    let _runtime = reqwest_client::runtime().enter();
                    open.as_mut().poll(cx)
                })
                .await
            }
            .await;
            if let Err(error) = result.as_ref() {
                let reason = error.reason();
                if error.is_transport_failure() {
                    log::warn!("{reason}");
                } else {
                    tracing::info!(reason, "WebSocket open refused");
                }
            }
            result
        }
        .instrument(span)
        .await
    }
}

fn check_deadline(deadline: Instant) -> Result<Duration, WebSocketError> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(WebSocketError::Timeout);
    }
    Ok(remaining)
}

async fn resolve_socks_proxy(mut proxy: Url, deadline: Instant) -> Result<Url, WebSocketError> {
    let host = proxy.host_str().expect("validated proxy has a host");
    if host.trim_matches(['[', ']']).parse::<IpAddr>().is_ok() {
        return Ok(proxy);
    }
    let host = host.to_owned();
    let port = proxy.port().unwrap_or(1080);
    check_deadline(deadline)?;
    // Dropping the task set aborts a queued lookup. Only a system lookup already
    // executing can outlive the open, and it never dials anything.
    let mut lookup = JoinSet::new();
    lookup.spawn_blocking(move || (host.as_str(), port).to_socket_addrs());
    let mut addresses = lookup
        .join_next()
        .await
        .expect("lookup task was spawned")
        .map_err(|_| WebSocketError::Transport)?
        .map_err(|_| WebSocketError::Proxy)?;
    while let Some(address) = addresses.next() {
        // Reserve part of the remaining budget for later addresses.
        let attempt = check_deadline(deadline)?.div_f64(addresses.len() as f64 + 1.0);
        if matches!(
            tokio::time::timeout(attempt, TcpStream::connect(address)).await,
            Ok(Ok(_))
        ) {
            proxy
                .set_ip_host(address.ip())
                .map_err(|_| WebSocketError::Transport)?;
            return Ok(proxy);
        }
    }
    check_deadline(deadline)?;
    Err(WebSocketError::Proxy)
}

async fn open_websocket(
    mut route: UpgradeRoute,
    url: Url,
    mut headers: HeaderMap,
    protocols: Vec<String>,
    deadline: Instant,
    test_root: Option<CertificateDer<'static>>,
) -> Result<WebSocketUpgrade, WebSocketError> {
    let explicit_proxy = route.proxy.is_some();
    if route.proxy.as_ref().is_some_and(is_socks) {
        let proxy = route.proxy.take().expect("SOCKS route has a proxy");
        route.proxy = Some(resolve_socks_proxy(proxy, deadline).await?);
    }
    check_deadline(deadline)?;
    // Shared verifier initialization may block. The task does no per-open
    // resolution or dialing.
    let mut tls = reqwest_client::runtime()
        .spawn_blocking(http_client_tls::tls_config)
        .await
        .map_err(|_| WebSocketError::Tls)?;
    if let Some(root) = test_root.filter(|_| url.scheme() == "https") {
        // This alternate verifier is reachable only on a direct, single-endpoint
        // upgrade. Use the same crypto provider and leave the shared verifier alone.
        let mut roots = RootCertStore::empty();
        roots.add(root).map_err(|_| WebSocketError::Tls)?;
        tls = rustls::ClientConfig::builder_with_provider(Arc::clone(tls.crypto_provider()))
            .with_safe_default_protocol_versions()
            .map_err(|_| WebSocketError::Tls)?
            .with_root_certificates(roots)
            .with_no_client_auth();
    }
    tls.alpn_protocols = vec![b"http/1.1".to_vec()];
    check_deadline(deadline)?;
    // Reqwest can consult the system proxy settings while building. Drop
    // queued setup with the open and let a running system call return on its own.
    let mut setup = JoinSet::new();
    setup.spawn_blocking(move || {
        check_deadline(deadline)?;
        route
            .builder()
            .map_err(|_| WebSocketError::Transport)?
            .use_preconfigured_tls(tls)
            .http1_only()
            // With pooling disabled, the connector stays in the request future
            // throughout DNS and dialing.
            .pool_max_idle_per_host(0)
            .redirect_policy(zed_reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| WebSocketError::Transport)
    });
    let client = setup
        .join_next()
        .await
        .expect("profile setup task was spawned")
        .map_err(|_| WebSocketError::Transport)??;
    let key = generate_key();
    let accept = derive_accept_key(key.as_bytes());
    headers.insert(
        header::SEC_WEBSOCKET_KEY,
        HeaderValue::from_str(&key).expect("base64 key"),
    );
    headers.insert(
        header::SEC_WEBSOCKET_VERSION,
        HeaderValue::from_static("13"),
    );
    headers.insert(header::UPGRADE, HeaderValue::from_static("websocket"));
    headers.insert(header::CONNECTION, HeaderValue::from_static("Upgrade"));
    check_deadline(deadline)?;
    let response = client
        .get(url)
        .headers(headers)
        .send()
        .await
        .map_err(|error| open_error(&error, explicit_proxy))?;
    let status = response.status();
    if status.is_redirection() {
        return Err(WebSocketError::RedirectRefused(status.as_u16()));
    }
    if status != StatusCode::SWITCHING_PROTOCOLS {
        return Err(WebSocketError::BadStatus(status.as_u16()));
    }

    let headers = response.headers();
    if response.version() != Version::HTTP_11
        || !single_header(headers, header::UPGRADE)?
            .is_some_and(|value| value.eq_ignore_ascii_case("websocket"))
        || !connection_upgrades(headers)?
        || single_header(headers, header::SEC_WEBSOCKET_ACCEPT)? != Some(accept.as_str())
        || headers.contains_key(header::SEC_WEBSOCKET_EXTENSIONS)
    {
        return Err(WebSocketError::InvalidHandshake);
    }
    let subprotocol = single_header(headers, header::SEC_WEBSOCKET_PROTOCOL)?;
    if subprotocol.is_some_and(|selected| !protocols.iter().any(|offered| offered == selected)) {
        return Err(WebSocketError::InvalidHandshake);
    }
    let subprotocol = subprotocol.map(str::to_owned);
    let stream = response
        .upgrade()
        .await
        .map_err(|error| open_error(&error, explicit_proxy))?;
    Ok(WebSocketUpgrade {
        stream,
        subprotocol,
    })
}

fn open_error(error: &zed_reqwest::Error, explicit_proxy: bool) -> WebSocketError {
    if error.is_timeout() {
        return WebSocketError::Timeout;
    }
    if !error.is_connect() {
        return WebSocketError::Transport;
    }
    let mut source = error.source();
    while let Some(cause) = source {
        if cause.is::<rustls::Error>() {
            return WebSocketError::Tls;
        }
        // The pinned connector erases CONNECT and SOCKS failure types. Match
        // its fixed causes only within the connector error chain.
        let detail = cause.to_string();
        if matches!(
            detail.as_str(),
            "proxy authentication required"
                | "unsuccessful tunnel"
                | "proxy headers too long for tunnel"
                | "unexpected eof while tunneling"
        ) || detail.starts_with("socks connect error: ")
            || (explicit_proxy && matches!(detail.as_str(), "tcp connect error" | "dns error"))
        {
            return WebSocketError::Proxy;
        }
        if detail == "tls handshake eof" {
            return WebSocketError::Tls;
        }
        source = match cause.downcast_ref::<io::Error>() {
            // Hyper Rustls wraps the TLS I/O error, which in turn wraps the
            // Rustls error. Error::source can skip one of those wrappers.
            Some(error) => error.get_ref().map(|inner| inner as &dyn Error),
            None => cause.source(),
        };
    }
    WebSocketError::Transport
}

fn single_header(headers: &HeaderMap, name: HeaderName) -> Result<Option<&str>, WebSocketError> {
    let values = headers.get_all(name);
    let mut values = values.iter();
    let Some(value) = values.next() else {
        return Ok(None);
    };
    if values.next().is_some() {
        return Err(WebSocketError::InvalidHandshake);
    }
    value
        .to_str()
        .map(Some)
        .map_err(|_| WebSocketError::InvalidHandshake)
}

fn connection_upgrades(headers: &HeaderMap) -> Result<bool, WebSocketError> {
    let mut upgrade = false;
    for value in headers.get_all(header::CONNECTION) {
        let value = value
            .to_str()
            .map_err(|_| WebSocketError::InvalidHandshake)?;
        for token in value
            .split(',')
            .map(str::trim)
            .filter(|token| !token.is_empty())
        {
            HeaderName::from_bytes(token.as_bytes())
                .map_err(|_| WebSocketError::InvalidHandshake)?;
            upgrade |= token.eq_ignore_ascii_case("upgrade");
        }
    }
    Ok(upgrade)
}
