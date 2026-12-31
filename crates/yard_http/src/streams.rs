use crate::{
    HttpClient,
    client::{StreamRoute, StreamRouteError, is_socks},
};
use futures::future::{BoxFuture, Either, FutureExt as _, Shared, select};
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
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead as _, ReadBuf},
    net::TcpStream,
    task::JoinSet,
};
use tokio_tungstenite::tungstenite::handshake::{client::generate_key, derive_accept_key};

mod lifetime;
mod sse;
mod websocket;
pub use lifetime::StreamScope;
pub use sse::*;
pub use websocket::*;
use websocket::{ConnectionSpan, RuntimeClock};

const MAX_URL_BYTES: usize = 8 * 1024;
const MAX_HEADER_BYTES: usize = 16 * 1024;
const OPEN_TIMEOUT: Duration = Duration::from_secs(10);

/// Allows a test or tour to open a stream directly to one loopback endpoint.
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

    /// Trusts a fixture certificate authority for WebSocket upgrades to this endpoint.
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
    clock: Arc<dyn WebSocketClock>,
}

impl WebSocketOptions {
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            headers: Vec::new(),
            protocols: Vec::new(),
            loopback: None,
            open_timeout: OPEN_TIMEOUT,
            clock: Arc::new(RuntimeClock),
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

    #[doc(hidden)]
    pub fn with_clock_for_test(mut self, clock: Arc<dyn WebSocketClock>) -> Self {
        self.clock = clock;
        self
    }

    fn parse_url(&self) -> Result<Url, WebSocketError> {
        parse_stream_url(&self.url, &["http", "https", "ws", "wss"])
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
        let (mut headers, mut bytes) = stream_request_headers(&self.headers, None)?;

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

fn parse_stream_url(raw: &str, schemes: &[&str]) -> Result<Url, WebSocketError> {
    if raw.len() > MAX_URL_BYTES {
        return Err(WebSocketError::UrlTooLong);
    }
    if raw.chars().any(char::is_control) {
        return Err(WebSocketError::InvalidUrl);
    }
    let url = Url::parse(raw).map_err(|_| WebSocketError::InvalidUrl)?;
    if !schemes.contains(&url.scheme()) {
        return Err(WebSocketError::DisallowedScheme);
    }
    // The URL parser can repair missing slashes or treat the path as a host.
    let authority = raw
        .split_once(':')
        .and_then(|(_, rest)| rest.strip_prefix("//"))
        .map(|rest| rest.split(['/', '?', '#']).next().unwrap_or_default());
    if authority.is_none_or(|value| value.is_empty() || value.contains(['@', '\\']))
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(WebSocketError::InvalidUrl);
    }
    Ok(url)
}

fn stream_request_headers(
    fields: &[(String, String)],
    reserved: Option<&str>,
) -> Result<(HeaderMap, usize), WebSocketError> {
    let mut headers = HeaderMap::new();
    let mut bytes = 0;
    for (name, value) in fields {
        bytes += name.len() + value.len() + 4; // ": " and CRLF
        if bytes > MAX_HEADER_BYTES {
            return Err(WebSocketError::HeadersTooLarge);
        }
        let name = HeaderName::from_bytes(name.as_bytes())
            .map_err(|_| WebSocketError::DisallowedHeader)?;
        if reserved == Some(name.as_str())
            || name.as_str().starts_with("sec-websocket-")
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

    Ok((headers, bytes))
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

/// A WebSocket failure with no raw URL, headers, payload, or transport error.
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
    QueueFull,
    MessageTooLarge,
    InvalidCloseCode,
    CloseReasonTooLong,
    Protocol,
    Closed,
    Cancelled,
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
            Self::Timeout => "WebSocket timed out",
            Self::Proxy => "WebSocket proxy route failed",
            Self::Tls => "WebSocket TLS handshake failed",
            Self::Transport => "WebSocket transport failed",
            Self::QueueFull => "WebSocket send queue is full",
            Self::MessageTooLarge => "WebSocket message or frame exceeds the size limit",
            Self::InvalidCloseCode => "invalid WebSocket close code",
            Self::CloseReasonTooLong => "WebSocket close reason exceeds the size limit",
            Self::Protocol => "WebSocket protocol error",
            Self::Closed => "WebSocket is closed",
            Self::Cancelled => "WebSocket was cancelled",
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
        let deadline = OpenDeadline::new(&options);
        let url = options.parse_url();
        let mut span = ConnectionSpan::new(self, &url);
        let result = self
            .open_websocket(options, url, &deadline, &mut span)
            .await;
        if result.is_ok() {
            span.take();
        }
        result
    }

    async fn open_websocket(
        &self,
        options: WebSocketOptions,
        url: Result<Url, WebSocketError>,
        deadline: &OpenDeadline,
        span: &mut ConnectionSpan,
    ) -> Result<WebSocketUpgrade, WebSocketError> {
        let mut open = std::pin::pin!(async {
            if self.stream_context().is_none() {
                return Err(WebSocketError::Unavailable);
            }
            let url = options.upgrade_url(url?)?;
            let headers = options.request_headers()?;
            let loopback = options.loopback.filter(|cap| cap.matches(&url));
            let route = self.stream_route(&url, loopback.is_some()).await?;
            let test_root = loopback.and_then(|cap| cap.test_root);
            open_websocket(route, url, headers, options.protocols, deadline, test_root).await
        });
        let mut timeout = None;
        let result = poll_fn(|cx| {
            let _runtime = reqwest_client::runtime().enter();
            let remaining = deadline.remaining()?;
            let timeout = timeout.get_or_insert_with(|| deadline.clock.sleep(remaining));
            if timeout.as_mut().poll(cx).is_ready() {
                return std::task::Poll::Ready(Err(WebSocketError::Timeout));
            }
            span.as_span().in_scope(|| open.as_mut().poll(cx))
        })
        .await;
        if let Err(error) = result {
            span.finish_open_error(error);
        }
        result
    }
}

struct OpenDeadline {
    at: Instant,
    clock: Arc<dyn WebSocketClock>,
}

impl OpenDeadline {
    fn new(options: &WebSocketOptions) -> Self {
        Self {
            at: options.clock.now() + options.open_timeout,
            clock: options.clock.clone(),
        }
    }

    fn remaining(&self) -> Result<Duration, WebSocketError> {
        let remaining = self.at.saturating_duration_since(self.clock.now());
        if remaining.is_zero() {
            return Err(WebSocketError::Timeout);
        }
        Ok(remaining)
    }
}

async fn resolve_socks_proxy(
    mut proxy: Url,
    deadline: &OpenDeadline,
    #[cfg(any(test, feature = "test-support"))] resolver: Option<crate::client::SocksLookup>,
) -> Result<Url, WebSocketError> {
    let host = proxy.host_str().expect("validated proxy has a host");
    if host.trim_matches(['[', ']']).parse::<IpAddr>().is_ok() {
        return Ok(proxy);
    }
    let host = host.to_owned();
    let port = proxy.port().unwrap_or(1080);
    deadline.remaining()?;
    // Dropping the task set aborts a queued lookup. Only a system lookup already
    // executing can outlive the open, and it never dials anything.
    let mut lookup = JoinSet::new();
    lookup.spawn_blocking(move || {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(resolve) = resolver {
            return resolve(&host, port).map(Vec::into_iter);
        }
        (host.as_str(), port).to_socket_addrs()
    });
    let mut addresses = lookup
        .join_next()
        .await
        .expect("lookup task was spawned")
        .map_err(|_| WebSocketError::Transport)?
        .map_err(|_| WebSocketError::Proxy)?;
    while let Some(address) = addresses.next() {
        // Reserve part of the remaining budget for later addresses.
        let attempt = deadline.remaining()?.div_f64(addresses.len() as f64 + 1.0);
        let connect = std::pin::pin!(TcpStream::connect(address));
        if matches!(
            select(connect, deadline.clock.sleep(attempt)).await,
            Either::Left((Ok(_), _))
        ) {
            proxy
                .set_ip_host(address.ip())
                .map_err(|_| WebSocketError::Transport)?;
            return Ok(proxy);
        }
    }
    deadline.remaining()?;
    Err(WebSocketError::Proxy)
}

impl From<StreamRouteError> for WebSocketError {
    fn from(error: StreamRouteError) -> Self {
        match error {
            StreamRouteError::Unavailable => Self::Unavailable,
            StreamRouteError::InvalidProxy => Self::Proxy,
        }
    }
}

type StreamSetup<T> = Shared<BoxFuture<'static, Result<T, &'static str>>>;

#[derive(Default)]
struct StreamProfiles {
    sse: OnceLock<StreamSetup<zed_reqwest::Client>>,
    websocket: OnceLock<StreamSetup<zed_reqwest::Client>>,
}

fn shared_stream_setup<T: Clone + Send + Sync + 'static>(
    build: impl FnOnce() -> Result<T, &'static str> + Send + 'static,
) -> StreamSetup<T> {
    // This work serves all callers of the profile. Cancelling a stream drops
    // its wait, and the build cannot resolve or dial the stream destination.
    reqwest_client::runtime()
        .spawn_blocking(build)
        .map(|result| result.unwrap_or(Err("HTTP streaming profile could not be initialized")))
        .boxed()
        .shared()
}

async fn streaming_client(
    mut route: StreamRoute,
    http1_only: bool,
    test_root: Option<CertificateDer<'static>>,
    deadline: &OpenDeadline,
) -> Result<zed_reqwest::Client, WebSocketError> {
    deadline.remaining()?;
    let socks = route.proxy.as_ref().is_some_and(is_socks);
    if !socks && test_root.is_none() {
        let profiles = route
            .profiles()
            .get_or_init(|| Box::new(StreamProfiles::default()))
            .downcast_ref::<StreamProfiles>()
            .expect("the HTTP stream route stores streaming profiles");
        let profile = if http1_only {
            &profiles.websocket
        } else {
            &profiles.sse
        };
        let client = profile
            .get_or_init(|| {
                let route = route.clone();
                shared_stream_setup(move || {
                    build_streaming_client(route, http1_only, http_client_tls::tls_config())
                })
            })
            .clone();
        return client.await.map_err(|_| WebSocketError::Transport);
    }

    if socks {
        let proxy = route.proxy.take().expect("SOCKS route has a proxy");
        route.proxy = Some(
            resolve_socks_proxy(
                proxy,
                deadline,
                #[cfg(any(test, feature = "test-support"))]
                route.socks_lookup(),
            )
            .await?,
        );
    }
    // Initialize the process-wide verifier once. A SOCKS address or fixture
    // trust root belongs to this open and is only used after shared setup.
    static TLS: OnceLock<StreamSetup<rustls::ClientConfig>> = OnceLock::new();
    let mut tls = TLS
        .get_or_init(|| shared_stream_setup(|| Ok(http_client_tls::tls_config())))
        .clone()
        .await
        .map_err(|_| WebSocketError::Tls)?;
    if let Some(root) = test_root {
        let mut roots = RootCertStore::empty();
        roots.add(root).map_err(|_| WebSocketError::Tls)?;
        tls = rustls::ClientConfig::builder_with_provider(Arc::clone(tls.crypto_provider()))
            .with_safe_default_protocol_versions()
            .map_err(|_| WebSocketError::Tls)?
            .with_root_certificates(roots)
            .with_no_client_auth();
    }
    deadline.remaining()?;
    build_streaming_client(route, http1_only, tls).map_err(|_| WebSocketError::Transport)
}

fn build_streaming_client(
    route: StreamRoute,
    http1_only: bool,
    mut tls: rustls::ClientConfig,
) -> Result<zed_reqwest::Client, &'static str> {
    let mut builder = route.builder()?;
    if http1_only {
        tls.alpn_protocols = vec![b"http/1.1".to_vec()];
        builder = builder.http1_only();
    }
    builder
        .use_preconfigured_tls(tls)
        // A stream owns its socket. With pooling disabled the connector also
        // stays in the request future through DNS and dialing.
        .pool_max_idle_per_host(0)
        .redirect_policy(zed_reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| "HTTP streaming profile could not be configured")
}

async fn open_websocket(
    route: StreamRoute,
    url: Url,
    mut headers: HeaderMap,
    protocols: Vec<String>,
    deadline: &OpenDeadline,
    test_root: Option<CertificateDer<'static>>,
) -> Result<WebSocketUpgrade, WebSocketError> {
    let explicit_proxy = route.proxy.is_some();
    let test_root = test_root.filter(|_| url.scheme() == "https");
    let client = streaming_client(route, true, test_root, deadline).await?;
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
    deadline.remaining()?;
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
