mod error;
mod proxy;
pub use error::{HttpError, HttpErrorKind};
#[cfg(all(target_os = "linux", feature = "test-support"))]
#[doc(hidden)]
pub use proxy::gsettings_program_for_tests;
#[cfg(feature = "test-support")]
#[doc(hidden)]
pub use proxy::{
    GsettingsRun, KdeFile, SharedReadForTests, WindowsIeConfig, WindowsProxyAnswer,
    desktop_source_for_tests, proxy_routes_for_tests, try_proxy_routes_for_tests,
    windows_autoproxy_options_for_tests, windows_proxy_decision_for_tests,
};

use anyhow::{Result, anyhow};
use futures::{
    channel::oneshot,
    future::{BoxFuture, Either, FutureExt as _, Shared, select},
    io::{AsyncRead, AsyncReadExt as _},
};
use http_client::{
    AsyncBody, HttpClient as _, HttpRequestExt as _, Inner, Method, RedirectPolicy, Request,
    RequestTimeout, Response, StatusCode, Url,
    http::{HeaderValue, header},
};
use reqwest_client::ReqwestClient;
use serde::Deserialize as _;
use std::{
    any::Any,
    future::Future,
    io,
    net::{IpAddr, TcpStream},
    pin::Pin,
    sync::{Arc, Mutex, OnceLock, RwLock},
    task::{Context, Poll, ready},
    time::{Duration, Instant},
};
use tracing::Instrument as _;

const MAX_REDIRECTS: u32 = 10;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Maximum wait for the next response body bytes. Defaults to 60 seconds
/// when absent from a request. Insert `BodyIdleTimeout(None)` to disable it.
#[derive(Clone, Copy, Debug)]
pub struct BodyIdleTimeout(pub Option<Duration>);

type ResponseFuture = Pin<Box<dyn Future<Output = Result<Response<AsyncBody>>> + Send + 'static>>;

struct SharedClient {
    user_agent: HeaderValue,
    transport: RwLock<Result<Arc<Routes>, HttpError>>,
    stream_context: OnceLock<Arc<dyn Any + Send + Sync>>,
    direct_streams: OnceLock<Arc<Transport>>,
    #[cfg(any(test, feature = "test-support"))]
    stream_root: OnceLock<Vec<u8>>,
}

#[cfg(feature = "test-support")]
type ProxyResolver = Arc<dyn Fn(&Url) -> Result<Vec<String>, String> + Send + Sync>;

enum Routes {
    Single(SingleRoute),
    Automatic(
        Mutex<std::collections::HashMap<String, Arc<Transport>>>,
        Arc<proxy::Resolver>,
    ),
}

struct SingleRoute {
    transport: Arc<Transport>,
    // Managed and injected transports allow no exceptions, even from the environment.
    exceptions: Option<String>,
    direct: OnceLock<Arc<Transport>>,
}

impl Routes {
    fn single(transport: Arc<Transport>, exceptions: Option<String>) -> Self {
        Self::Single(SingleRoute {
            transport,
            exceptions,
            direct: OnceLock::new(),
        })
    }

    fn cached_route(
        cache: &Mutex<std::collections::HashMap<String, Arc<Transport>>>,
        route: &str,
    ) -> Arc<Transport> {
        cache
            .lock()
            .unwrap()
            .entry(route.to_owned())
            .or_insert_with(|| {
                Transport::new(
                    if route == "DIRECT" {
                        None
                    } else {
                        Url::parse(route).ok()
                    },
                    false,
                )
            })
            .clone()
    }

    async fn resolve(
        resolver: Arc<proxy::Resolver>,
        url: &Url,
        timeout: Option<Duration>,
        started: Instant,
    ) -> Result<Vec<String>> {
        let target = url.clone();
        let span = tracing::Span::current();
        let resolve = reqwest_client::runtime()
            .spawn_blocking(move || span.in_scope(|| resolver.discover(&target)));
        let budget = timeout
            .map(|timeout| remaining_timeout(timeout, started))
            .transpose()?
            .unwrap_or(CONNECT_TIMEOUT)
            .min(CONNECT_TIMEOUT);
        let timer = {
            let _runtime = reqwest_client::runtime().enter();
            Box::pin(tokio::time::sleep(budget))
        };
        let routes = match select(resolve, timer).await {
            Either::Left((Ok(routes), _)) => routes?,
            Either::Left((Err(_), _)) => {
                return Err(anyhow!(proxy::failure("OS proxy resolution failed")));
            }
            Either::Right(_) => {
                if timeout.is_some_and(|timeout| started.elapsed() >= timeout) {
                    return Err(warn_failure(
                        HttpErrorKind::Timeout,
                        "HTTP request timed out",
                    ));
                }
                return Err(anyhow!(proxy::failure("OS proxy resolution timed out")));
            }
        };
        Ok(routes)
    }

    async fn send(
        &self,
        url: &Url,
        user_agent: &HeaderValue,
        request: Request<AsyncBody>,
        timeout: Option<Duration>,
        started: Instant,
    ) -> Result<Response<AsyncBody>> {
        let (cache, resolver) = match self {
            Self::Single(route) => {
                return route
                    .select(url)
                    .send(user_agent, request, timeout, started)
                    .await;
            }
            Self::Automatic(cache, resolver) => (cache, resolver),
        };
        let routes = Self::resolve(resolver.clone(), url, timeout, started).await?;
        let (parts, body) = request.into_parts();
        let replay = match &body.0 {
            Inner::Empty => Some(AsyncBody::empty()),
            Inner::Bytes(cursor) => Some(AsyncBody(Inner::Bytes(cursor.clone()))),
            Inner::AsyncReader(_) => None,
        };
        let mut first = Some(body);
        let mut cursor = 0;
        let mut failure = None;
        while let Some(route) = proxy::next_route(&routes, &mut cursor) {
            let body = if let Some(body) = first.take() {
                body
            } else {
                match &replay {
                    Some(body) => match &body.0 {
                        Inner::Empty => AsyncBody::empty(),
                        Inner::Bytes(cursor) => AsyncBody(Inner::Bytes(cursor.clone())),
                        _ => unreachable!(),
                    },
                    None => break,
                }
            };
            let mut request = Request::builder()
                .method(parts.method.clone())
                .uri(parts.uri.clone())
                .version(parts.version)
                .body(body)?;
            *request.headers_mut() = parts.headers.clone();
            *request.extensions_mut() = parts.extensions.clone();
            match Self::cached_route(cache, route)
                .send(user_agent, request, timeout, started)
                .await
            {
                Ok(response) => return Ok(response),
                Err(error) => {
                    // A response may have been lost after an origin accepted a request.
                    // Replay only idempotent methods or when nothing was sent (Proxy or Connect).
                    if !matches!(
                        parts.method,
                        Method::GET
                            | Method::HEAD
                            | Method::OPTIONS
                            | Method::TRACE
                            | Method::PUT
                            | Method::DELETE
                    ) && !error.downcast_ref::<HttpError>().is_some_and(|error| {
                        matches!(error.kind(), HttpErrorKind::Proxy | HttpErrorKind::Connect)
                    }) {
                        return Err(error);
                    }
                    failure = Some(error);
                }
            }
        }
        Err(failure
            .unwrap_or_else(|| warn_failure(HttpErrorKind::Proxy, "HTTP proxy resolution failed")))
    }
}

impl SingleRoute {
    fn select(&self, url: &Url) -> Arc<Transport> {
        if self.exceptions.as_ref().is_some_and(|setting| {
            let env = std::env::var("NO_PROXY").or_else(|_| std::env::var("no_proxy"));
            proxy::excepted(url, setting, env.as_deref().ok())
        }) {
            return self
                .direct
                .get_or_init(|| Transport::new(None, false))
                .clone();
        }
        self.transport.clone()
    }
}

#[cfg(any(test, feature = "test-support"))]
pub(crate) type SocksLookup =
    Arc<dyn Fn(&str, u16) -> io::Result<Vec<std::net::SocketAddr>> + Send + Sync>;

struct Transport {
    #[cfg(any(test, feature = "test-support"))]
    socks_lookup: OnceLock<SocksLookup>,
    injected: Option<Arc<dyn http_client::HttpClient>>,
    proxy: Option<Url>,
    automatic: bool,
    state: Mutex<BuildState>,
    #[allow(dead_code)]
    stream_profiles: OnceLock<Box<dyn Any + Send + Sync>>,
}

type BuildResult = Result<Arc<ReqwestClient>, HttpError>;
type Build = Shared<BoxFuture<'static, BuildResult>>;

enum BuildState {
    Idle,
    Building(Build),
    Ready(Arc<ReqwestClient>),
}

impl BuildState {
    fn pending(&self) -> Option<Build> {
        match self {
            Self::Ready(client) => {
                Some(futures::future::ready(Ok(client.clone())).boxed().shared())
            }
            Self::Building(build) => Some(build.clone()),
            Self::Idle => None,
        }
    }
}

impl Transport {
    fn new(proxy: Option<Url>, automatic: bool) -> Arc<Self> {
        Arc::new(Self {
            #[cfg(any(test, feature = "test-support"))]
            socks_lookup: OnceLock::new(),
            injected: None,
            proxy,
            automatic,
            state: Mutex::new(BuildState::Idle),
            stream_profiles: OnceLock::new(),
        })
    }

    fn build(self: &Arc<Self>, build: impl FnOnce() -> BuildResult + Send + 'static) -> Build {
        let mut state = self.state.lock().unwrap();
        if let Some(build) = state.pending() {
            return build;
        }
        let (sender, receiver) = oneshot::channel();
        let pending = receiver
            .map(|result| {
                result.unwrap_or_else(|_| {
                    Err(HttpError::new(
                        HttpErrorKind::Unavailable,
                        "HTTP client could not be initialized",
                    ))
                })
            })
            .boxed()
            .shared();
        *state = BuildState::Building(pending.clone());

        // The producer outlives request waiters, so cancellation cannot leave a second
        // blocking build queued behind the first.
        let transport = self.clone();
        let runtime = reqwest_client::runtime();
        let build = runtime.spawn_blocking(build);
        runtime.spawn(async move {
            let result = build.await.unwrap_or_else(|_| {
                Err(HttpError::new(
                    HttpErrorKind::Unavailable,
                    "HTTP client could not be initialized",
                ))
            });
            *transport.state.lock().unwrap() = match &result {
                Ok(client) => BuildState::Ready(client.clone()),
                Err(_) => BuildState::Idle,
            };
            // Fails only when all waiters have gone; the transport state is already updated.
            sender.send(result).ok();
        });
        pending
    }

    async fn client(
        self: &Arc<Self>,
        timeout: Option<Duration>,
        started: Instant,
        build: impl FnOnce(Instant) -> BuildResult + Send + 'static,
    ) -> Result<Arc<ReqwestClient>> {
        let remaining = timeout
            .map(|timeout| remaining_timeout(timeout, started))
            .transpose()?;
        let connect_started = Instant::now();
        let wait = if self.proxy.as_ref().is_some_and(is_socks) {
            Some(remaining.map_or(CONNECT_TIMEOUT, |remaining| remaining.min(CONNECT_TIMEOUT)))
        } else {
            remaining
        };
        // The producer may outlive this caller and still serve longer-lived waiters.
        let pending = self.build(move || build(connect_started + CONNECT_TIMEOUT));
        let result = if let Some(wait) = wait {
            let timer = {
                let _runtime = reqwest_client::runtime().enter();
                Box::pin(tokio::time::sleep(
                    wait.saturating_sub(connect_started.elapsed()),
                ))
            };
            match select(pending, timer).await {
                Either::Left((result, _)) => result,
                Either::Right(_) => {
                    return Err(warn_failure(
                        HttpErrorKind::Timeout,
                        "HTTP request timed out",
                    ));
                }
            }
        } else {
            pending.await
        };
        result.map_err(warn_error)
    }

    async fn send(
        self: &Arc<Self>,
        user_agent: &HeaderValue,
        mut request: Request<AsyncBody>,
        timeout: Option<Duration>,
        started: Instant,
    ) -> Result<Response<AsyncBody>> {
        if let Some(transport) = &self.injected {
            if !request.headers().contains_key(header::USER_AGENT) {
                request
                    .headers_mut()
                    .insert(header::USER_AGENT, user_agent.clone());
            }
            if let Some(timeout) = timeout {
                request
                    .extensions_mut()
                    .insert(RequestTimeout(remaining_timeout(timeout, started)?));
            }
            return transport
                .send(request)
                .await
                .map_err(|_| warn_failure(HttpErrorKind::Transport, "HTTP request failed"));
        }
        #[cfg(any(test, feature = "test-support"))]
        let lookup = self.socks_lookup.get().cloned();
        let proxy = self.proxy.clone();
        let automatic = self.automatic;
        let user_agent = user_agent.clone();
        let client = self
            .client(timeout, started, move |connect_deadline| {
                build_client(
                    proxy,
                    automatic,
                    user_agent,
                    connect_deadline,
                    #[cfg(any(test, feature = "test-support"))]
                    lookup,
                )
                .map(Arc::new)
            })
            .await?;
        if let Some(timeout) = timeout {
            request
                .extensions_mut()
                .insert(RequestTimeout(remaining_timeout(timeout, started)?));
        }
        client.send(request).await.map_err(|error| {
            let (timed_out, connect) = error
                .downcast_ref::<zed_reqwest::Error>()
                .map_or((false, false), |error| {
                    (error.is_timeout(), error.is_connect())
                });
            warn_error(self.send_failure(&client, timed_out, connect))
        })
    }

    fn send_failure(
        &self,
        client: &Arc<ReqwestClient>,
        timed_out: bool,
        connect: bool,
    ) -> HttpError {
        let socks = self.proxy.as_ref().is_some_and(is_socks);
        if socks && (connect || timed_out) {
            let mut state = self.state.lock().unwrap();
            if matches!(&*state, BuildState::Ready(cached) if Arc::ptr_eq(cached, client)) {
                *state = BuildState::Idle;
            }
        }
        if timed_out {
            HttpError::new(HttpErrorKind::Timeout, "HTTP request timed out")
        } else if connect {
            if socks {
                HttpError::new(HttpErrorKind::Proxy, "HTTP proxy connection failed")
            } else {
                HttpError::new(HttpErrorKind::Connect, "HTTP request failed")
            }
        } else {
            HttpError::new(HttpErrorKind::Transport, "HTTP request failed")
        }
    }
}

/// A handle to the application's shared HTTP client.
#[derive(Clone)]
pub struct HttpClient {
    shared: Arc<OnceLock<Arc<SharedClient>>>,
    caller: Arc<str>,
    #[allow(dead_code)]
    pub(crate) stream_owner: Option<Arc<dyn Any + Send + Sync>>,
}

impl HttpClient {
    pub fn new(user_agent: &str, network: &NetworkSettings) -> Result<Self> {
        Self::new_with_managed_proxy(user_agent, network, false)
    }

    /// Supplies a transport while retaining YARD's request policy and logging.
    #[cfg(any(test, feature = "test-support"))]
    pub fn with_transport(
        user_agent: &str,
        network: &NetworkSettings,
        transport: Arc<dyn http_client::HttpClient>,
    ) -> Result<Self> {
        let client = Self::new(user_agent, network)?;
        let mut injected = Transport::new(None, false);
        Arc::get_mut(&mut injected).expect("new transport").injected = Some(transport);
        *client
            .shared
            .get()
            .expect("initialized client")
            .transport
            .write()
            .unwrap() = Ok(Arc::new(Routes::single(injected, None)));
        Ok(client)
    }

    /// Supplies DNS results for this explicit SOCKS proxy only.
    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn with_socks_lookup_for_test(self, lookup: SocksLookup) -> Self {
        {
            let routes = self.shared.get().unwrap().transport.read().unwrap();
            let Routes::Single(SingleRoute { transport, .. }) = routes.as_ref().unwrap().as_ref()
            else {
                panic!("expected an explicit proxy");
            };
            assert!(transport.proxy.as_ref().is_some_and(is_socks));
            assert!(transport.socks_lookup.set(lookup).is_ok());
        }
        self
    }

    /// Trusts a fixture certificate authority for stream opens on this client.
    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn with_stream_root_for_test(self, der: &[u8]) -> Self {
        assert!(
            self.shared
                .get()
                .expect("initialized client")
                .stream_root
                .set(der.to_vec())
                .is_ok()
        );
        self
    }

    /// Configures a proxy while keeping managed values out of diagnostics.
    pub fn new_with_managed_proxy(
        user_agent: &str,
        network: &NetworkSettings,
        managed_proxy: bool,
    ) -> Result<Self> {
        let user_agent =
            HeaderValue::from_str(user_agent).map_err(|_| anyhow!("invalid HTTP user agent"))?;
        let transport = RwLock::new(configure(network, managed_proxy));
        Ok(Self {
            shared: Arc::new(OnceLock::from(Arc::new(SharedClient {
                user_agent,
                transport,
                stream_context: OnceLock::new(),
                direct_streams: OnceLock::new(),
                #[cfg(any(test, feature = "test-support"))]
                stream_root: OnceLock::new(),
            }))),
            caller: Arc::from("app"),
            stream_owner: None,
        })
    }

    #[cfg(feature = "test-support")]
    #[doc(hidden)]
    pub fn with_proxy_resolver_for_test(self, resolver: ProxyResolver) -> Self {
        if let Some(shared) = self.shared.get()
            && let Ok(Routes::Automatic(_, automatic)) = shared.transport.read().unwrap().as_deref()
        {
            assert!(automatic.injected.set(resolver).is_ok());
        }
        self
    }

    /// A handle that refuses requests until the application installs a client.
    #[doc(hidden)]
    pub fn unavailable() -> Self {
        Self {
            shared: Arc::new(OnceLock::new()),
            caller: Arc::from("app"),
            stream_owner: None,
        }
    }

    /// Installs the transport for a waiting handle and its existing clones.
    #[doc(hidden)]
    pub fn activate(&self, client: &Self) {
        if let Some(shared) = client.shared.get() {
            // The first transport stays active.
            self.shared.set(shared.clone()).ok();
        }
    }

    pub fn reconfigure(&self, network: &NetworkSettings) {
        self.reconfigure_with_managed_proxy(network, false);
    }

    /// Reconfigures without logging managed proxy values.
    pub fn reconfigure_with_managed_proxy(&self, network: &NetworkSettings, managed_proxy: bool) {
        if let Some(shared) = self.shared.get() {
            let mut transport = shared.transport.write().unwrap();
            if matches!(&*transport, Ok(routes) if matches!(routes.as_ref(), Routes::Single(route) if route.transport.injected.is_some()))
            {
                return;
            }
            *transport = configure(network, managed_proxy);
        }
    }

    pub fn for_caller(&self, caller: &str) -> HttpClient {
        Self {
            shared: self.shared.clone(),
            caller: Arc::from(caller),
            stream_owner: self.stream_owner.clone(),
        }
    }

    // Carries the stream context with the shared transport, including delayed activation.
    #[allow(dead_code)]
    pub(crate) fn stream_context(&self) -> Option<&OnceLock<Arc<dyn Any + Send + Sync>>> {
        Some(&self.shared.get()?.stream_context)
    }

    // Used by the streams part while it is in dev.
    #[allow(dead_code)]
    pub(crate) fn caller(&self) -> &str {
        &self.caller
    }

    #[allow(dead_code)]
    pub(crate) async fn stream_route(
        &self,
        url: &Url,
        direct: bool,
    ) -> Result<Vec<StreamRoute>, StreamRouteError> {
        let shared = self.shared.get().ok_or(StreamRouteError::Unavailable)?;
        let stream = |transport: Arc<Transport>| StreamRoute {
            user_agent: shared.user_agent.clone(),
            proxy: transport.proxy.clone(),
            transport,
            #[cfg(any(test, feature = "test-support"))]
            stream_root: shared.stream_root.get().cloned(),
        };
        if direct {
            let transport = shared
                .direct_streams
                .get_or_init(|| Transport::new(None, false));
            return Ok(vec![stream(transport.clone())]);
        }
        let routes = shared
            .transport
            .read()
            .unwrap()
            .as_ref()
            .map_err(|_| StreamRouteError::InvalidProxy)?
            .clone();
        let (cache, resolver) = match routes.as_ref() {
            Routes::Single(route) => return Ok(vec![stream(route.select(url))]),
            Routes::Automatic(cache, resolver) => (cache, resolver),
        };
        let answer = Routes::resolve(resolver.clone(), url, None, Instant::now())
            .await
            .map_err(|_| StreamRouteError::Resolution)?;
        Ok(answer
            .iter()
            .filter_map(|route| {
                let transport = Routes::cached_route(cache, route);
                (route == "DIRECT" || transport.proxy.is_some()).then(|| stream(transport))
            })
            .collect())
    }
}

#[allow(dead_code)]
pub(crate) enum StreamRouteError {
    Unavailable,
    InvalidProxy,
    Resolution,
}

#[allow(dead_code)]
#[derive(Clone)]
pub(crate) struct StreamRoute {
    user_agent: HeaderValue,
    pub(crate) proxy: Option<Url>,
    transport: Arc<Transport>,
    #[cfg(any(test, feature = "test-support"))]
    stream_root: Option<Vec<u8>>,
}

#[allow(dead_code)]
impl StreamRoute {
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn socks_lookup(&self) -> Option<SocksLookup> {
        self.transport.socks_lookup.get().cloned()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn stream_root(&self) -> Option<Vec<u8>> {
        self.stream_root.clone()
    }

    pub(crate) fn profiles(&self) -> &OnceLock<Box<dyn Any + Send + Sync>> {
        &self.transport.stream_profiles
    }

    pub(crate) fn builder(self) -> Result<zed_reqwest::ClientBuilder, &'static str> {
        let proxy = self
            .proxy
            .map(explicit_proxy)
            .transpose()
            .map_err(|_| "HTTP proxy could not be configured")?;
        Ok(apply_proxy(
            client_builder_without_tls(self.user_agent),
            proxy,
            self.transport.automatic,
        ))
    }
}

impl http_client::HttpClient for HttpClient {
    fn user_agent(&self) -> Option<&HeaderValue> {
        self.shared.get().map(|shared| &shared.user_agent)
    }

    fn proxy(&self) -> Option<&Url> {
        // The route can change after reconfiguration and depends on the destination.
        None
    }

    fn send(&self, request: Request<AsyncBody>) -> ResponseFuture {
        let caller = self.caller.clone();
        let shared = self.shared.clone();
        Box::pin(async move {
            let span = tracing::info_span!(
                "http-request",
                caller = %caller,
                method = %request.method(),
                host = request.uri().host().unwrap_or(""),
            );
            let body_span = span.clone();
            async move {
                let started = Instant::now();
                let Some(shared) = shared.get() else {
                    tracing::info!("HTTP client unavailable");
                    return Err(anyhow!(HttpError::new(
                        HttpErrorKind::Unavailable,
                        "HTTP client unavailable",
                    )));
                };
                let transport = shared
                    .transport
                    .read()
                    .unwrap()
                    .clone()
                    .map_err(|error| anyhow!(error))?;
                let idle_timeout = request
                    .extensions()
                    .get::<BodyIdleTimeout>()
                    .map_or(Some(Duration::from_secs(60)), |timeout| timeout.0);
                let response =
                    send_request(&transport, &shared.user_agent, request, started).await?;
                tracing::debug!(
                    status = response.status().as_u16(),
                    elapsed_ms = started.elapsed().as_millis() as u64,
                    "request finished"
                );
                Ok(response.map(|body| sanitize_body(body, idle_timeout, body_span)))
            }
            .instrument(span)
            .await
        })
    }
}

fn configure(network: &NetworkSettings, managed_proxy: bool) -> Result<Arc<Routes>, HttpError> {
    let proxy = network
        .proxy
        .as_deref()
        .filter(|value| !value.is_empty())
        .map(parse_proxy)
        .transpose();
    let label = if managed_proxy {
        String::from("managed")
    } else {
        match &proxy {
            Ok(Some(url)) => {
                let port = url.port_or_known_default().unwrap_or(1080);
                format!("{}://{}:{port}", url.scheme(), url.host_str().unwrap_or(""))
            }
            Ok(None) => "automatic".into(),
            Err(_) => "invalid".into(),
        }
    };
    let (no_proxy, invalid_no_proxy) = match network.no_proxy.as_deref() {
        Some(INVALID_PROXY) => ("", true),
        value => (value.unwrap_or_default(), false),
    };
    let _span = tracing::info_span!(
        "http-configure",
        proxy = %label,
        no_proxy_entries = proxy_entries(no_proxy).count(),
    )
    .entered();
    if invalid_no_proxy {
        log::warn!("network.no_proxy must be text, ignoring proxy exceptions");
    }
    match &proxy {
        Ok(_) => tracing::debug!("configured"),
        Err(reason) => log::warn!("{reason}"),
    }
    proxy.map(|proxy| {
        Arc::new(match proxy {
            Some(mut proxy) => {
                if proxy.scheme() == "socks5" {
                    proxy
                        .set_scheme("socks5h")
                        .expect("SOCKS schemes use the same URL syntax");
                }
                Routes::single(
                    Transport::new(Some(proxy), false),
                    (!managed_proxy).then(|| no_proxy.to_owned()),
                )
            }
            None => Routes::Automatic(
                Mutex::default(),
                Arc::new(proxy::Resolver::new(no_proxy.to_owned())),
            ),
        })
    })
}

pub(crate) fn is_socks(url: &Url) -> bool {
    matches!(url.scheme(), "socks4" | "socks4a" | "socks5" | "socks5h")
}

fn proxy_entries(exclusions: &str) -> impl Iterator<Item = &str> {
    exclusions
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn proxy_address(value: &str) -> Option<IpAddr> {
    if let Some(literal) = value.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
        return literal.parse().ok().map(IpAddr::V6);
    }
    value.parse().ok()
}

fn bypass_proxy(url: &Url, exclusions: &str) -> bool {
    let host = url.host_str().unwrap_or("");
    let address = proxy_address(host);
    let host = host.strip_suffix('.').unwrap_or(host);
    proxy_entries(exclusions).any(|entry| {
        if entry == "*" {
            return true;
        }
        if let Some(address) = address {
            let Some((network, prefix)) = entry.split_once('/') else {
                return proxy_address(entry) == Some(address);
            };
            if !prefix.bytes().all(|byte| byte.is_ascii_digit()) {
                return false;
            }
            let Ok(prefix) = prefix.parse::<u32>() else {
                return false;
            };
            return match (address, proxy_address(network)) {
                (IpAddr::V4(address), Some(IpAddr::V4(network))) => {
                    (u32::from(address) ^ u32::from(network)).leading_zeros() >= prefix
                }
                (IpAddr::V6(address), Some(IpAddr::V6(network))) => {
                    (u128::from(address) ^ u128::from(network)).leading_zeros() >= prefix
                }
                _ => false,
            };
        }
        let entry = entry.strip_suffix('.').unwrap_or(entry);
        let domain = entry
            .strip_prefix("*.")
            .or_else(|| entry.strip_prefix('.'))
            .unwrap_or(entry)
            .to_ascii_lowercase();
        !domain.is_empty()
            && host
                .strip_suffix(&domain)
                .is_some_and(|prefix| prefix.is_empty() || prefix.ends_with('.'))
    })
}

fn resolve_socks_proxy(
    mut proxy: Url,
    deadline: Instant,
    #[cfg(any(test, feature = "test-support"))] lookup: Option<SocksLookup>,
) -> Result<Url, HttpError> {
    if !is_socks(&proxy)
        || proxy
            .host_str()
            .is_some_and(|host| host.trim_matches(['[', ']']).parse::<IpAddr>().is_ok())
    {
        return Ok(proxy);
    }
    let resolve = || proxy.socket_addrs(|| Some(1080));
    #[cfg(any(test, feature = "test-support"))]
    let resolve = || match lookup {
        Some(lookup) => lookup(proxy.host_str().unwrap(), proxy.port().unwrap_or(1080)),
        None => resolve(),
    };
    let addresses = resolve().map_err(|_| {
        HttpError::new(
            HttpErrorKind::Proxy,
            "HTTP proxy host could not be resolved",
        )
    })?;
    let mut addresses = addresses.into_iter();
    let address = loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(HttpError::new(
                HttpErrorKind::Proxy,
                "HTTP proxy connection timed out",
            ));
        }
        let Some(address) = addresses.next() else {
            return Err(HttpError::new(
                HttpErrorKind::Proxy,
                "HTTP proxy host could not be reached",
            ));
        };
        // Reserve part of the remaining build time for later addresses.
        let attempt = remaining.div_f64(addresses.len() as f64 + 1.0);
        if !attempt.is_zero() && TcpStream::connect_timeout(&address, attempt).is_ok() {
            break address;
        }
    };
    proxy
        .set_ip_host(address.ip())
        .map_err(|_| HttpError::new(HttpErrorKind::Proxy, "invalid HTTP proxy host"))?;
    proxy
        .set_port(Some(address.port()))
        .map_err(|_| HttpError::new(HttpErrorKind::Proxy, "invalid HTTP proxy port"))?;
    Ok(proxy)
}

fn build_client(
    proxy: Option<Url>,
    automatic: bool,
    user_agent: HeaderValue,
    connect_deadline: Instant,
    #[cfg(any(test, feature = "test-support"))] lookup: Option<SocksLookup>,
) -> Result<ReqwestClient, HttpError> {
    if automatic {
        let agent = std::str::from_utf8(user_agent.as_bytes())
            .expect("the user agent was constructed from a string");
        return ReqwestClient::proxy_and_user_agent(None, agent).map_err(|_| {
            HttpError::new(
                HttpErrorKind::Unavailable,
                "HTTP transport could not be configured",
            )
        });
    }

    let socks_deadline = proxy
        .as_ref()
        .filter(|proxy| is_socks(proxy))
        .map(|_| connect_deadline);
    let proxy = proxy
        .map(|proxy| {
            resolve_socks_proxy(
                proxy,
                connect_deadline,
                #[cfg(any(test, feature = "test-support"))]
                lookup,
            )
        })
        .transpose()?
        .map(explicit_proxy)
        .transpose()?;
    let builder = client_builder(user_agent, socks_deadline)?;
    apply_proxy(builder, proxy, false)
        .build()
        .map(ReqwestClient::from)
        .map_err(|_| HttpError::new(HttpErrorKind::Proxy, "HTTP proxy could not be configured"))
}

fn client_builder(
    user_agent: HeaderValue,
    socks_deadline: Option<Instant>,
) -> Result<zed_reqwest::ClientBuilder, HttpError> {
    let tls = http_client_tls::tls_config();
    if socks_deadline.is_some_and(|deadline| Instant::now() >= deadline) {
        return Err(HttpError::new(
            HttpErrorKind::Proxy,
            "HTTP proxy connection timed out",
        ));
    }
    // Probe time belongs to the build. A cached transport gets a fresh
    // connection budget when it opens any connection.
    Ok(client_builder_without_tls(user_agent).use_preconfigured_tls(tls))
}

fn client_builder_without_tls(user_agent: HeaderValue) -> zed_reqwest::ClientBuilder {
    let mut headers = http_client::http::HeaderMap::new();
    headers.insert(header::USER_AGENT, user_agent);
    zed_reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .tcp_keepalive(Duration::from_secs(30))
        .pool_idle_timeout(Duration::from_secs(30))
        .http2_keep_alive_interval(Duration::from_secs(15))
        .http2_keep_alive_timeout(Duration::from_secs(10))
        .http2_keep_alive_while_idle(true)
        .default_headers(headers)
}

fn explicit_proxy(proxy: Url) -> Result<zed_reqwest::Proxy, HttpError> {
    // Zed's explicit proxy constructor attaches NO_PROXY. Build this route without exclusions.
    zed_reqwest::Proxy::all(proxy)
        .map_err(|_| HttpError::new(HttpErrorKind::Proxy, "HTTP proxy could not be configured"))
}

fn apply_proxy(
    builder: zed_reqwest::ClientBuilder,
    proxy: Option<zed_reqwest::Proxy>,
    automatic: bool,
) -> zed_reqwest::ClientBuilder {
    match proxy {
        Some(proxy) => builder.proxy(proxy),
        None if automatic => builder,
        None => builder.no_proxy(),
    }
}

fn parse_proxy(value: &str) -> Result<Url, HttpError> {
    if let Some(problem) = yard_settings::proxy_problem(value) {
        return Err(HttpError::new(HttpErrorKind::Proxy, problem.diagnostic()));
    }
    Url::parse(value.trim()).map_err(|_| {
        HttpError::new(
            HttpErrorKind::Proxy,
            yard_settings::ProxyProblem::Invalid.diagnostic(),
        )
    })
}

async fn send_request(
    routes: &Routes,
    user_agent: &HeaderValue,
    request: Request<AsyncBody>,
    started: Instant,
) -> Result<Response<AsyncBody>> {
    let (mut parts, mut body) = request.into_parts();
    let mut url =
        Url::parse(&parts.uri.to_string()).map_err(|_| refuse("invalid HTTP request URL"))?;
    check_scheme(&url)?;
    let timeout = parts
        .extensions
        .get::<RequestTimeout>()
        .map(|timeout| timeout.0);
    let limit = match parts.extensions.remove::<RedirectPolicy>() {
        Some(RedirectPolicy::NoFollow) => {
            parts.extensions.insert(RedirectPolicy::NoFollow);
            return routes
                .send(
                    &url,
                    user_agent,
                    Request::from_parts(parts, body),
                    timeout,
                    started,
                )
                .await;
        }
        Some(RedirectPolicy::FollowLimit(limit)) => limit.min(MAX_REDIRECTS),
        Some(RedirectPolicy::FollowAll) | None => MAX_REDIRECTS,
    };
    // Disable upstream redirects to check each destination before sending anything to it.
    for hops in 0..=limit {
        let replay = match &body.0 {
            Inner::Empty => Some(AsyncBody::empty()),
            Inner::Bytes(cursor) => Some(AsyncBody(Inner::Bytes(cursor.clone()))),
            Inner::AsyncReader(_) => None,
        };
        let hop = Request::builder()
            .method(parts.method.clone())
            .uri(parts.uri.clone())
            .follow_redirects(RedirectPolicy::NoFollow);
        let mut hop = hop.body(body).map_err(|_| refuse("invalid HTTP request"))?;
        *hop.headers_mut() = parts.headers.clone();
        let response = routes.send(&url, user_agent, hop, timeout, started).await?;
        let status = response.status();
        if !matches!(
            status,
            StatusCode::MOVED_PERMANENTLY
                | StatusCode::FOUND
                | StatusCode::SEE_OTHER
                | StatusCode::TEMPORARY_REDIRECT
                | StatusCode::PERMANENT_REDIRECT
        ) {
            return Ok(response);
        }
        let Some(mut next) = response
            .headers()
            .get(header::LOCATION)
            .and_then(|value| std::str::from_utf8(value.as_bytes()).ok())
            .and_then(|location| url.join(location).ok())
        else {
            return Ok(response);
        };
        check_redirect(&url, &next)?;
        body = match status {
            StatusCode::TEMPORARY_REDIRECT | StatusCode::PERMANENT_REDIRECT => {
                let Some(replay) = replay else {
                    return Ok(response);
                };
                replay
            }
            _ => {
                if !matches!(parts.method, Method::GET | Method::HEAD) {
                    parts.method = Method::GET;
                }
                for header in [
                    header::TRANSFER_ENCODING,
                    header::CONTENT_ENCODING,
                    header::CONTENT_TYPE,
                    header::CONTENT_LENGTH,
                ] {
                    parts.headers.remove(header);
                }
                AsyncBody::empty()
            }
        };
        if hops == limit {
            return Err(refuse("HTTP redirect limit exceeded"));
        }
        if url.origin() != next.origin() {
            for header in [
                header::AUTHORIZATION,
                header::PROXY_AUTHORIZATION,
                header::COOKIE,
                header::WWW_AUTHENTICATE,
                header::HOST,
                header::REFERER,
            ] {
                parts.headers.remove(header);
            }
            parts.headers.remove("cookie2");
        }
        next.set_fragment(None);
        parts.uri = next
            .as_str()
            .parse()
            .map_err(|_| refuse("invalid HTTP redirect URL"))?;
        url = next;
    }
    unreachable!("every path at the redirect limit returns")
}

fn remaining_timeout(timeout: Duration, started: Instant) -> Result<Duration> {
    let remaining = timeout.saturating_sub(started.elapsed());
    if remaining.is_zero() {
        return Err(warn_failure(
            HttpErrorKind::Timeout,
            "HTTP request timed out",
        ));
    }
    Ok(remaining)
}

fn check_scheme(url: &Url) -> Result<()> {
    if matches!(url.scheme(), "http" | "https") {
        Ok(())
    } else {
        Err(refuse("HTTP URL scheme refused"))
    }
}

fn check_redirect(from: &Url, to: &Url) -> Result<()> {
    check_scheme(to)?;
    if from.scheme() == "https" && to.scheme() == "http" {
        return Err(refuse("HTTPS to HTTP redirect refused"));
    }
    Ok(())
}

fn refuse(reason: &'static str) -> anyhow::Error {
    tracing::info!("{reason}");
    anyhow!(HttpError::new(HttpErrorKind::Refused, reason))
}

fn warn_error(error: HttpError) -> anyhow::Error {
    // Transport and body errors can contain request URLs or arbitrary caller data.
    log::warn!("{error}");
    anyhow!(error)
}

fn warn_failure(kind: HttpErrorKind, reason: &'static str) -> anyhow::Error {
    warn_error(HttpError::new(kind, reason))
}

const BODY_READ_ERROR: &str = "HTTP response body could not be read";
const BODY_IDLE_TIMEOUT: &str = "HTTP response body idle timeout";

fn body_io_error(error: &HttpError, kind: io::ErrorKind) -> io::Error {
    io::Error::new(kind, error.clone())
}

struct LoggedBody {
    reader: Result<Pin<Box<dyn AsyncRead + Send + Sync>>, (HttpError, io::ErrorKind)>,
    idle_timeout: Option<Duration>,
    timer: Option<Pin<Box<tokio::time::Sleep>>>,
    span: tracing::Span,
}

impl AsyncRead for LoggedBody {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut [u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        let reader = this
            .reader
            .as_mut()
            .map_err(|(error, kind)| body_io_error(error, *kind))?;
        if buffer.is_empty() {
            return Poll::Ready(Ok(0));
        }
        let failure = match reader.as_mut().poll_read(cx, buffer) {
            Poll::Ready(Ok(count)) => {
                this.timer = None;
                return Poll::Ready(Ok(count));
            }
            Poll::Ready(Err(_)) => (
                HttpError::new(HttpErrorKind::BodyRead, BODY_READ_ERROR),
                io::ErrorKind::Other,
            ),
            Poll::Pending => {
                let Some(timeout) = this.idle_timeout else {
                    return Poll::Pending;
                };
                let timer = this.timer.get_or_insert_with(|| {
                    let _runtime = reqwest_client::runtime().enter();
                    Box::pin(tokio::time::sleep(timeout))
                });
                ready!(timer.as_mut().poll(cx));
                (
                    HttpError::new(HttpErrorKind::BodyRead, BODY_IDLE_TIMEOUT),
                    io::ErrorKind::TimedOut,
                )
            }
        };
        this.timer = None;
        let io_error = body_io_error(&failure.0, failure.1);
        this.span.in_scope(|| log::warn!("{}", failure.0));
        this.reader = Err(failure);
        Poll::Ready(Err(io_error))
    }
}

fn sanitize_body(
    body: AsyncBody,
    idle_timeout: Option<Duration>,
    span: tracing::Span,
) -> AsyncBody {
    match body.0 {
        Inner::AsyncReader(reader) => AsyncBody::from_reader(LoggedBody {
            reader: Ok(reader),
            idle_timeout,
            timer: None,
            span,
        }),
        _ => body,
    }
}

#[tracing::instrument(name = "http-read-limited", skip(response))]
pub async fn read_limited(response: Response<AsyncBody>, max: usize) -> Result<Vec<u8>> {
    let mut body = response.into_body();
    let mut output = Vec::new();
    let mut buffer = [0; 8192];
    loop {
        let capacity = buffer.len().min((max - output.len()).saturating_add(1));
        let chunk = &mut buffer[..capacity];
        let read = body.read(chunk).await.map_err(|error| {
            if error
                .get_ref()
                .and_then(|source| source.downcast_ref::<HttpError>())
                .is_some_and(|source| source.kind() == HttpErrorKind::BodyRead)
            {
                anyhow!(HttpError::new(HttpErrorKind::BodyRead, BODY_READ_ERROR))
            } else {
                warn_failure(HttpErrorKind::BodyRead, BODY_READ_ERROR)
            }
        })?;
        if read == 0 {
            return Ok(output);
        }
        if read > max - output.len() {
            return Err(warn_failure(
                HttpErrorKind::TooLarge,
                "HTTP response body exceeds the size limit",
            ));
        }
        output.extend_from_slice(&chunk[..read]);
    }
}

/// Network
#[derive(Clone, Default, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
#[schemars(extend("x-yard-page" = "network", "x-yard-groups" = [
    {"key": "proxy", "fields": ["proxy", "no_proxy"]}
]))]
pub struct NetworkSettings {
    /// The proxy URL to use for network requests.
    #[serde(default, deserialize_with = "deserialize_proxy")]
    #[schemars(extend("x-yard-url-credentials" = "hide"))]
    pub proxy: Option<String>,
    /// Comma-separated hosts, IP addresses, CIDR networks or * to reach directly.
    /// Ignored when an administrator sets the proxy.
    #[serde(default, deserialize_with = "deserialize_proxy")]
    pub no_proxy: Option<String>,
}

const INVALID_PROXY: &str = "<invalid proxy>";

#[derive(serde::Deserialize)]
#[serde(untagged)]
enum ProxyValue {
    Text(String),
    Invalid(serde::de::IgnoredAny),
}

fn deserialize_proxy<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<String>, D::Error> {
    Ok(
        Option::<ProxyValue>::deserialize(deserializer)?.map(|value| match value {
            ProxyValue::Text(text) => text,
            ProxyValue::Invalid(_) => String::from(INVALID_PROXY),
        }),
    )
}

impl yard_settings::Settings for NetworkSettings {
    const KEY: &'static str = "network";

    fn validate(&self) -> Result<(), &'static str> {
        self.proxy
            .as_deref()
            .filter(|value| !value.is_empty())
            .and_then(yard_settings::proxy_problem)
            .map_or(Ok(()), |problem| Err(problem.key()))
    }
}

pub fn user_agent(name: &str, version: &str) -> String {
    let os = std::env::consts::OS;
    let arch = std::env::consts::ARCH;
    format!("{name}/{version} ({os}; {arch})")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn socks_transport() -> Arc<Transport> {
        Transport::new(Some(Url::parse("socks5://127.0.0.1:1080").unwrap()), false)
    }

    #[test]
    fn short_socks_waiter_does_not_shorten_the_shared_build() {
        reqwest_client::runtime();
        let transport = socks_transport();
        let (building, producer_started) = std::sync::mpsc::channel();
        let (release, blocked) = std::sync::mpsc::channel();
        let started = Instant::now();
        let mut short = std::pin::pin!(transport.client(
            Some(Duration::from_millis(100)),
            started,
            move |deadline| {
                building.send(deadline).unwrap();
                blocked.recv().unwrap();
                Err(HttpError::new(
                    HttpErrorKind::Unavailable,
                    "shared producer finished",
                ))
            },
        ));
        assert!(short.as_mut().now_or_never().is_none());
        let deadline = producer_started
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
        assert!(deadline >= started + CONNECT_TIMEOUT);

        let mut long = std::pin::pin!(transport.client(None, Instant::now(), |_| {
            Err(HttpError::new(
                HttpErrorKind::Unavailable,
                "unexpected second build",
            ))
        }));
        assert!(long.as_mut().now_or_never().is_none());
        let timeout = futures::executor::block_on(short).err().unwrap();
        assert_eq!(timeout.to_string(), "HTTP request timed out");
        release.send(()).unwrap();
        let result = futures::executor::block_on(long).err().unwrap();
        assert_eq!(result.to_string(), "shared producer finished");
    }

    #[test]
    fn socks_build_keeps_the_full_cached_connect_timeout() {
        http_client_tls::tls_config();
        let user_agent = HeaderValue::from_static("Test/1.0");
        let almost_expired = Instant::now() + Duration::from_secs(2);
        let builder = client_builder(user_agent.clone(), Some(almost_expired)).unwrap();
        assert!(format!("{builder:?}").contains("connect_timeout: 10s"));

        let expired = client_builder(user_agent, Some(Instant::now())).unwrap_err();
        assert_eq!(expired.to_string(), "HTTP proxy connection timed out");
        assert_eq!(expired.kind(), HttpErrorKind::Proxy);
    }

    #[test]
    fn socks_timeout_invalidates_only_the_current_route_and_takes_priority() {
        let transport = socks_transport();
        let new_client = || {
            Arc::new(ReqwestClient::from(
                zed_reqwest::Client::builder().no_proxy().build().unwrap(),
            ))
        };
        let stale = new_client();
        let current = new_client();
        for (timed_out, connect, message) in [
            (true, false, "HTTP request timed out"),
            (true, true, "HTTP request timed out"),
            (false, true, "HTTP proxy connection failed"),
        ] {
            *transport.state.lock().unwrap() = BuildState::Ready(current.clone());
            assert_eq!(
                transport
                    .send_failure(&stale, timed_out, connect)
                    .to_string(),
                message
            );
            assert!(
                matches!(&*transport.state.lock().unwrap(), BuildState::Ready(client) if Arc::ptr_eq(client, &current))
            );
            assert_eq!(
                transport
                    .send_failure(&current, timed_out, connect)
                    .to_string(),
                message
            );
            assert!(matches!(
                &*transport.state.lock().unwrap(),
                BuildState::Idle
            ));
        }
    }

    #[test]
    fn cancelled_waiter_keeps_one_build_and_failed_build_can_be_retried() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let transport = Transport::new(None, false);
        let starts = Arc::new(AtomicUsize::new(0));
        let (signal_started, first_started) = std::sync::mpsc::channel();
        let (release, building) = std::sync::mpsc::channel();
        let first_starts = starts.clone();
        let first = transport.build(move || {
            first_starts.fetch_add(1, Ordering::SeqCst);
            signal_started.send(()).unwrap();
            building.recv().unwrap();
            Err(HttpError::new(
                HttpErrorKind::Unavailable,
                "first attempt failed",
            ))
        });
        first_started.recv_timeout(Duration::from_secs(5)).unwrap();
        drop(first);
        let waiter = |count: Arc<AtomicUsize>| {
            transport.build(move || {
                count.fetch_add(1, Ordering::SeqCst);
                Err(HttpError::new(
                    HttpErrorKind::Unavailable,
                    "unexpected overlapping build",
                ))
            })
        };
        let second = waiter(starts.clone());
        let third = waiter(starts.clone());
        assert_eq!(starts.load(Ordering::SeqCst), 1);
        release.send(()).unwrap();
        let (second, third) = futures::executor::block_on(futures::future::join(second, third));
        assert_eq!(
            second.err(),
            Some(HttpError::new(
                HttpErrorKind::Unavailable,
                "first attempt failed"
            ))
        );
        assert_eq!(
            third.err(),
            Some(HttpError::new(
                HttpErrorKind::Unavailable,
                "first attempt failed"
            ))
        );
        let retry_starts = starts.clone();
        let retry = transport.build(move || {
            retry_starts.fetch_add(1, Ordering::SeqCst);
            Err(HttpError::new(
                HttpErrorKind::Unavailable,
                "second attempt failed",
            ))
        });
        assert_eq!(
            futures::executor::block_on(retry).err(),
            Some(HttpError::new(
                HttpErrorKind::Unavailable,
                "second attempt failed"
            ))
        );
        assert_eq!(starts.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn rejects_https_downgrade() {
        let secure = Url::parse("https://example.test").unwrap();
        let plain = Url::parse("http://example.test").unwrap();
        assert!(check_redirect(&secure, &plain).is_err());
        assert!(check_redirect(&secure, &secure).is_ok());
        assert!(check_redirect(&plain, &secure).is_ok());
    }
}
