use crate::{
    HttpClient,
    client::{StreamRoute, StreamRouteError, is_socks},
};
use futures::future::{BoxFuture, Either, FutureExt as _, Shared, select};
use http_client::{
    StatusCode, Url,
    http::{HeaderMap, HeaderName, HeaderValue, Version, header},
};
#[cfg(any(test, feature = "test-support"))]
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
pub use sse::{EventStream, EventStreamError, EventStreamEvent, EventStreamOptions};
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub use sse::{
    EventStreamConnector, EventStreamFailure, EventStreamJitter, EventStreamRequest,
    EventStreamResponse,
};
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub use websocket::WebSocketClock;
#[cfg(not(any(test, feature = "test-support")))]
use websocket::WebSocketClock;
use websocket::{ConnectionSpan, RuntimeClock};
pub use websocket::{WebSocketConnection, WebSocketMessage, WebSocketReceiver};

const MAX_URL_BYTES: usize = 8 * 1024;
const MAX_HEADER_BYTES: usize = 16 * 1024;
const OPEN_TIMEOUT: Duration = Duration::from_secs(10);

fn valid_stream_limit(bytes: usize) -> bool {
    (1..=16 * 1024 * 1024).contains(&bytes)
}

/// Allows a test or tour to open a stream directly to one loopback endpoint.
#[derive(Clone, Debug)]
pub struct LoopbackCapability {
    addr: SocketAddr,
    #[cfg(any(test, feature = "test-support"))]
    test_root: Option<CertificateDer<'static>>,
}

impl LoopbackCapability {
    pub fn new(addr: SocketAddr) -> Option<Self> {
        (addr.ip().is_loopback() && addr.port() != 0).then_some(Self {
            addr,
            #[cfg(any(test, feature = "test-support"))]
            test_root: None,
        })
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Trusts a fixture certificate authority for WebSocket upgrades to this endpoint.
    #[cfg(any(test, feature = "test-support"))]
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
    max_message_bytes: usize,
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
            max_message_bytes: 1024 * 1024,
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

    /// Limits each message and frame to 1 byte through 16 MiB. Defaults to 1 MiB.
    pub fn max_message_bytes(mut self, bytes: usize) -> Self {
        self.max_message_bytes = bytes;
        self
    }

    pub fn open_timeout(&self) -> Duration {
        self.open_timeout
    }

    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn with_open_timeout_for_test(mut self, timeout: Duration) -> Self {
        self.open_timeout = OPEN_TIMEOUT.min(timeout);
        self
    }

    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn with_clock_for_test(mut self, clock: Arc<dyn WebSocketClock>) -> Self {
        self.clock = clock;
        self
    }

    fn parse_url(&self) -> Result<Url, WebSocketError> {
        parse_stream_url(&self.url, &["http", "https", "ws", "wss"])
    }

    fn validate_upgrade(&self, mut url: Url) -> Result<(Url, HeaderMap), WebSocketError> {
        if !valid_stream_limit(self.max_message_bytes) {
            return Err(WebSocketError::InvalidLimit);
        }
        let scheme = match url.scheme() {
            "https" | "wss" => "https",
            _ if self.loopback.as_ref().is_some_and(|cap| cap.matches(&url)) => "http",
            _ => return Err(WebSocketError::DisallowedScheme),
        };
        url.set_scheme(scheme)
            .map_err(|_| WebSocketError::InvalidUrl)?;
        Ok((url, self.request_headers()?))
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
    InvalidLimit,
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
            Self::InvalidLimit => "invalid WebSocket size limit",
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
            let (url, headers) = options.validate_upgrade(url?)?;
            let loopback = options.loopback.filter(|cap| cap.matches(&url));
            open_websocket(
                self,
                url,
                headers,
                options.protocols,
                deadline,
                loopback.as_ref(),
            )
            .await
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

struct OpenFailure {
    error: WebSocketError,
    temporary: bool,
    before_server: bool,
}

impl OpenFailure {
    fn proxy(temporary: bool) -> Self {
        Self {
            error: WebSocketError::Proxy,
            temporary,
            before_server: true,
        }
    }

    fn unreachable(proxy: bool) -> Self {
        if proxy {
            Self::proxy(true)
        } else {
            Self {
                error: WebSocketError::Transport,
                temporary: true,
                before_server: true,
            }
        }
    }
}

impl From<WebSocketError> for OpenFailure {
    fn from(error: WebSocketError) -> Self {
        Self {
            error,
            temporary: matches!(error, WebSocketError::Timeout | WebSocketError::Transport),
            before_server: false,
        }
    }
}

impl From<StreamRouteError> for OpenFailure {
    fn from(error: StreamRouteError) -> Self {
        match error {
            StreamRouteError::Unavailable => WebSocketError::Unavailable.into(),
            StreamRouteError::InvalidProxy => Self::proxy(false),
            StreamRouteError::Resolution => Self::proxy(true),
        }
    }
}

async fn prepare_first_hop(
    route: &mut StreamRoute,
    url: &Url,
    routes_left: usize,
    deadline: &OpenDeadline,
) -> Result<(), OpenFailure> {
    let hop = route.proxy.as_ref().unwrap_or(url);
    let socks = is_socks(hop);
    let host = hop
        .host_str()
        .expect("validated first hop has a host")
        .trim_matches(['[', ']']);
    let ip = host.parse::<IpAddr>().ok();
    if routes_left == 1 && (!socks || ip.is_some()) {
        return Ok(());
    }
    let port = hop.port_or_known_default().unwrap_or(1080);
    let unreachable = || OpenFailure::unreachable(route.proxy.is_some());
    let share = deadline.remaining()?.div_f64(routes_left as f64);
    let until = deadline.clock.now() + share;
    let mut addresses = if let Some(ip) = ip {
        vec![SocketAddr::new(ip, port)].into_iter()
    } else {
        let host = host.to_owned();
        #[cfg(any(test, feature = "test-support"))]
        let resolver = route.socks_lookup();
        // Dropping the set aborts a queued lookup. A running system lookup
        // can outlive the open, but never dials anything.
        let mut lookup = JoinSet::new();
        lookup.spawn_blocking(move || {
            #[cfg(any(test, feature = "test-support"))]
            if let Some(resolve) = resolver {
                return resolve(&host, port).map(Vec::into_iter);
            }
            (host.as_str(), port).to_socket_addrs()
        });
        let result = if routes_left == 1 {
            lookup.join_next().await
        } else {
            match select(
                std::pin::pin!(lookup.join_next()),
                deadline.clock.sleep(share),
            )
            .await
            {
                Either::Left((result, _)) => result,
                Either::Right(_) => return Err(unreachable()),
            }
        };
        result
            .expect("lookup task was spawned")
            .map_err(|_| WebSocketError::Transport)?
            .map_err(|_| unreachable())?
    };
    while let Some(address) = addresses.next() {
        deadline.remaining()?;
        let left = until.saturating_duration_since(deadline.clock.now());
        if left.is_zero() {
            break;
        }
        // With no alternative, let reqwest make the only connection.
        if routes_left > 1 || addresses.len() > 0 {
            let attempt = left.div_f64(addresses.len() as f64 + 1.0);
            let connect = std::pin::pin!(TcpStream::connect(address));
            if !matches!(
                select(connect, deadline.clock.sleep(attempt)).await,
                Either::Left((Ok(_), _))
            ) {
                continue;
            }
        }
        if socks {
            let proxy = route.proxy.as_mut().expect("SOCKS route has a proxy");
            proxy
                .set_ip_host(address.ip())
                .map_err(|_| WebSocketError::Transport)?;
            proxy
                .set_port(Some(address.port()))
                .map_err(|_| WebSocketError::Transport)?;
        }
        return Ok(());
    }
    deadline.remaining()?;
    Err(unreachable())
}

type StreamSetup<T> = Shared<BoxFuture<'static, Result<T, &'static str>>>;

#[derive(Default)]
pub(crate) struct StreamProfiles {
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
    route: StreamRoute,
    http1_only: bool,
    #[cfg(any(test, feature = "test-support"))] test_root: Option<CertificateDer<'static>>,
    deadline: &OpenDeadline,
) -> Result<zed_reqwest::Client, WebSocketError> {
    deadline.remaining()?;
    #[cfg(any(test, feature = "test-support"))]
    let test_root = test_root.or_else(|| route.stream_root().map(CertificateDer::from));
    let socks = route.proxy.as_ref().is_some_and(is_socks);
    #[cfg(any(test, feature = "test-support"))]
    let has_test_root = test_root.is_some();
    #[cfg(not(any(test, feature = "test-support")))]
    let has_test_root = false;
    if !socks && !has_test_root {
        let profiles = route.profiles().get_or_init(StreamProfiles::default);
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

    // Initialize the process-wide verifier once. A SOCKS address or fixture
    // trust root belongs to this open and is only used after shared setup.
    static TLS: OnceLock<StreamSetup<rustls::ClientConfig>> = OnceLock::new();
    let tls = TLS
        .get_or_init(|| shared_stream_setup(|| Ok(http_client_tls::tls_config())))
        .clone()
        .await
        .map_err(|_| WebSocketError::Tls)?;
    #[cfg(any(test, feature = "test-support"))]
    let tls = if let Some(root) = test_root {
        let mut roots = RootCertStore::empty();
        roots.add(root).map_err(|_| WebSocketError::Tls)?;
        rustls::ClientConfig::builder_with_provider(Arc::clone(tls.crypto_provider()))
            .with_safe_default_protocol_versions()
            .map_err(|_| WebSocketError::Tls)?
            .with_root_certificates(roots)
            .with_no_client_auth()
    } else {
        tls
    };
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

enum StreamKind {
    WebSocket,
    Sse,
}

impl HttpClient {
    async fn send_stream_request(
        &self,
        url: Url,
        headers: HeaderMap,
        loopback: Option<&LoopbackCapability>,
        kind: StreamKind,
        deadline: &OpenDeadline,
    ) -> Result<zed_reqwest::Response, OpenFailure> {
        let routes = self.stream_route(&url, loopback.is_some()).await?;
        let http1_only = matches!(kind, StreamKind::WebSocket);
        #[cfg(any(test, feature = "test-support"))]
        let test_root = loopback
            .filter(|_| http1_only && url.scheme() == "https")
            .and_then(|cap| cap.test_root.clone());
        let mut temporary = false;
        let mut routes = routes.into_iter();
        while let Some(mut route) = routes.next() {
            let result = async {
                prepare_first_hop(&mut route, &url, routes.len() + 1, deadline).await?;
                let explicit_proxy = route.proxy.is_some();
                let client = streaming_client(
                    route,
                    http1_only,
                    #[cfg(any(test, feature = "test-support"))]
                    test_root.clone(),
                    deadline,
                )
                .await?;
                deadline.remaining()?;
                client
                    .get(url.clone())
                    .headers(headers.clone())
                    .send()
                    .await
                    .map_err(|error| open_error(&error, explicit_proxy))
            }
            .await;
            match result {
                Err(mut failure) if failure.before_server => {
                    temporary |= failure.temporary;
                    if routes.len() == 0 {
                        failure.temporary = temporary;
                        return Err(failure);
                    }
                    let reason = match kind {
                        StreamKind::WebSocket => failure.error.reason(),
                        StreamKind::Sse => {
                            EventStreamError::from_shared_error(failure.error).reason()
                        }
                    };
                    log::warn!("{reason}, trying next stream route");
                }
                result => return result,
            }
        }
        Err(OpenFailure::proxy(true))
    }
}

async fn open_websocket(
    client: &HttpClient,
    url: Url,
    mut headers: HeaderMap,
    protocols: Vec<String>,
    deadline: &OpenDeadline,
    loopback: Option<&LoopbackCapability>,
) -> Result<WebSocketUpgrade, WebSocketError> {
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
    let response = client
        .send_stream_request(url, headers, loopback, StreamKind::WebSocket, deadline)
        .await
        .map_err(|failure| failure.error)?;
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
        .map_err(|error| open_error(&error, false).error)?;
    Ok(WebSocketUpgrade {
        stream,
        subprotocol,
    })
}

fn open_error(error: &zed_reqwest::Error, explicit_proxy: bool) -> OpenFailure {
    if error.is_timeout() {
        return WebSocketError::Timeout.into();
    }
    if !error.is_connect() {
        return WebSocketError::Transport.into();
    }
    let mut source = error.source();
    while let Some(cause) = source {
        if cause.is::<rustls::Error>() {
            return WebSocketError::Tls.into();
        }
        // The pinned connector erases CONNECT and SOCKS failure types. Match
        // its fixed causes only within the connector error chain.
        match cause.to_string().as_str() {
            "proxy authentication required" | "proxy headers too long for tunnel" => {
                return OpenFailure::proxy(false);
            }
            "unsuccessful tunnel" | "unexpected eof while tunneling" => {
                return OpenFailure::proxy(true);
            }
            "tcp connect error" | "dns error" => return OpenFailure::unreachable(explicit_proxy),
            "tls handshake eof" => {
                return OpenFailure {
                    error: WebSocketError::Tls,
                    temporary: true,
                    before_server: false,
                };
            }
            detail => {
                if let Some(reason) = detail.strip_prefix("socks connect error: ") {
                    let auth = matches!(
                        reason,
                        "Authorization required"
                            | "No acceptable auth methods"
                            | "Unknown auth method"
                            | "Request rejected because SOCKS server cannot connect to identd on the client"
                            | "Request rejected because the client program and identd report different user-ids"
                    ) || reason.starts_with("Password auth failure, code: ")
                        || reason.starts_with("Invalid auth values: ");
                    return OpenFailure::proxy(!auth);
                }
            }
        }
        source = match cause.downcast_ref::<io::Error>() {
            // Hyper Rustls wraps the TLS I/O error, which in turn wraps the
            // Rustls error. Error::source can skip one of those wrappers.
            Some(error) => error.get_ref().map(|inner| inner as &dyn Error),
            None => cause.source(),
        };
    }
    WebSocketError::Transport.into()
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
