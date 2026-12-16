use super::{
    HttpClient, LoopbackCapability, MAX_HEADER_BYTES, OPEN_TIMEOUT, OpenDeadline, RuntimeClock,
    WebSocketClock, WebSocketError, lifetime::run_open, open_error, parse_stream_url,
    single_header, stream_request_headers, streaming_client,
};
use futures::{
    TryStreamExt as _,
    channel::oneshot,
    future::{BoxFuture, Either, select},
    io::AsyncRead as _,
    task::AtomicWaker,
};
use http_client::{
    AsyncBody, StatusCode, Url,
    http::{HeaderMap, HeaderValue, Uri, header},
};
use std::{
    collections::{VecDeque, hash_map::RandomState},
    fmt,
    future::{Future, poll_fn},
    hash::BuildHasher as _,
    io,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
    time::Duration,
};
use tokio::io::{AsyncRead, AsyncReadExt as _, ReadBuf};
use tracing::{Instrument as _, Span, instrument::WithSubscriber as _};

mod parser;
use parser::{BufferedEvent, MAX_ID_BYTES, Parser};

const MAX_QUEUE_EVENTS: usize = 16;
const MAX_QUEUE_BYTES: usize = 1024 * 1024;
const INITIAL_RETRY: Duration = Duration::from_secs(3);
const MIN_RETRY: Duration = Duration::from_millis(250);
const MAX_RETRY: Duration = Duration::from_secs(60);
const LAST_EVENT_ID: &str = "last-event-id";

/// The destination, request headers, and reconnect policy for one SSE subscription.
#[must_use]
pub struct EventStreamOptions {
    url: String,
    headers: Vec<(String, String)>,
    loopback: Option<LoopbackCapability>,
    last_event_id: Option<String>,
    reconnect: bool,
    tour_retries: Option<TourRetries>,
    idle_timeout: Option<Duration>,
    open_timeout: Duration,
    clock: Arc<dyn WebSocketClock>,
    jitter: Arc<dyn EventStreamJitter>,
}

impl EventStreamOptions {
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            headers: Vec::new(),
            loopback: None,
            last_event_id: None,
            reconnect: false,
            tour_retries: None,
            idle_timeout: Some(Duration::from_secs(90)),
            open_timeout: OPEN_TIMEOUT,
            clock: Arc::new(RuntimeClock),
            jitter: Arc::new(RandomJitter),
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

    pub fn last_event_id(mut self, id: impl Into<String>) -> Self {
        let id = id.into();
        self.last_event_id = (!id.is_empty()).then_some(id);
        self
    }

    pub fn reconnect(mut self, reconnect: bool) -> Self {
        self.reconnect = reconnect;
        self
    }

    /// Bounds reconnects and reports each actual delay for the disconnect tour.
    #[doc(hidden)]
    pub fn with_retries_for_tour(
        mut self,
        limit: u32,
        on_retry: impl Fn(Duration) + Send + Sync + 'static,
    ) -> Self {
        self.reconnect = true;
        self.tour_retries = Some(TourRetries {
            remaining: limit,
            on_retry: Box::new(on_retry),
        });
        self
    }

    pub fn idle_timeout(mut self, timeout: Option<Duration>) -> Self {
        self.idle_timeout = timeout;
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

    #[doc(hidden)]
    pub fn with_jitter_for_test(mut self, jitter: Arc<dyn EventStreamJitter>) -> Self {
        self.jitter = jitter;
        self
    }
}

/// A server-sent event, including its last event ID when one is set.
#[derive(Clone, PartialEq, Eq)]
pub struct EventStreamEvent {
    pub event: String,
    pub data: String,
    pub id: Option<String>,
}

impl fmt::Debug for EventStreamEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EventStreamEvent")
            .field("data_bytes", &self.data.len())
            .finish()
    }
}

/// An SSE failure with a fixed message and no request or stream content.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventStreamError {
    InvalidUrl,
    UrlTooLong,
    DisallowedScheme,
    DisallowedHeader,
    HeadersTooLarge,
    InvalidLastEventId,
    BadStatus(u16),
    RedirectRefused(u16),
    InvalidContentType,
    Unavailable,
    Timeout,
    Proxy,
    Tls,
    Transport,
    LineTooLong,
    EventTooLarge,
    IdTooLong,
    Cancelled,
}

impl fmt::Display for EventStreamError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.reason())?;
        if let Self::BadStatus(status) | Self::RedirectRefused(status) = self {
            write!(f, " ({status})")?;
        }
        Ok(())
    }
}

impl std::error::Error for EventStreamError {}

impl EventStreamError {
    fn reason(self) -> &'static str {
        match self {
            Self::InvalidUrl => "invalid SSE URL",
            Self::UrlTooLong => "SSE URL exceeds the size limit",
            Self::DisallowedScheme => "SSE URL scheme refused",
            Self::DisallowedHeader => "SSE request header refused",
            Self::HeadersTooLarge => "SSE request headers exceed the size limit",
            Self::InvalidLastEventId => "invalid SSE resume ID",
            Self::BadStatus(_) => "unexpected SSE response status",
            Self::RedirectRefused(_) => "SSE redirect refused",
            Self::InvalidContentType => "SSE response content type refused",
            Self::Unavailable => "HTTP client unavailable",
            Self::Timeout => "SSE attempt timed out",
            Self::Proxy => "SSE proxy connection failed",
            Self::Tls => "SSE TLS connection failed",
            Self::Transport => "SSE transport failed",
            Self::LineTooLong => "SSE line exceeds the size limit",
            Self::EventTooLarge => "SSE event exceeds the size limit",
            Self::IdTooLong => "SSE ID exceeds the size limit",
            Self::Cancelled => "SSE attempt cancelled",
        }
    }

    fn retryable(self) -> bool {
        matches!(
            self,
            Self::Timeout | Self::Transport | Self::BadStatus(429 | 500..=599)
        )
    }

    fn result(self) -> &'static str {
        match self {
            Self::Cancelled => "cancelled",
            Self::Timeout
            | Self::Proxy
            | Self::Tls
            | Self::Transport
            | Self::LineTooLong
            | Self::EventTooLarge
            | Self::IdTooLong => "failed",
            _ => "refused",
        }
    }

    fn report(self) {
        if matches!(
            self,
            Self::Timeout
                | Self::Proxy
                | Self::Tls
                | Self::Transport
                | Self::LineTooLong
                | Self::EventTooLarge
                | Self::IdTooLong
                | Self::Unavailable
        ) {
            log::warn!("{}", self.reason());
        } else if self.result() == "refused" {
            self.report_refusal();
        } else {
            tracing::debug!(reason = self.reason(), "SSE attempt stopped");
        }
    }

    fn report_refusal(self) {
        tracing::info!(reason = self.reason(), "SSE request refused");
    }

    fn from_shared_error(error: WebSocketError) -> Self {
        match error {
            WebSocketError::InvalidUrl => Self::InvalidUrl,
            WebSocketError::UrlTooLong => Self::UrlTooLong,
            WebSocketError::DisallowedScheme => Self::DisallowedScheme,
            WebSocketError::DisallowedHeader => Self::DisallowedHeader,
            WebSocketError::HeadersTooLarge => Self::HeadersTooLarge,
            WebSocketError::Unavailable => Self::Unavailable,
            WebSocketError::Timeout => Self::Timeout,
            WebSocketError::Proxy => Self::Proxy,
            WebSocketError::Tls => Self::Tls,
            _ => Self::Transport,
        }
    }
}

#[doc(hidden)]
pub trait EventStreamJitter: Send + Sync {
    fn jitter(&self, delay: Duration) -> Duration;
}

struct RandomJitter;

impl EventStreamJitter for RandomJitter {
    fn jitter(&self, delay: Duration) -> Duration {
        let window_ms = delay.as_millis() as u64 / 5;
        let extra_ms = RandomState::new().hash_one(delay) % (window_ms + 1);
        delay + Duration::from_millis(extra_ms)
    }
}

#[doc(hidden)]
pub struct EventStreamRequest {
    pub url: String,
    pub headers: HeaderMap,
    pub attempt: u32,
}

type Body = Pin<Box<dyn AsyncRead + Send>>;

#[doc(hidden)]
pub struct EventStreamResponse {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Body,
}

#[doc(hidden)]
pub trait EventStreamConnector: Send + Sync {
    fn connect(
        &self,
        request: EventStreamRequest,
    ) -> BoxFuture<'static, Result<EventStreamResponse, EventStreamError>>;
}

struct SharedConnector {
    client: HttpClient,
    loopback: Option<LoopbackCapability>,
    clock: Arc<dyn WebSocketClock>,
    open_timeout: Duration,
}

impl EventStreamConnector for SharedConnector {
    fn connect(
        &self,
        request: EventStreamRequest,
    ) -> BoxFuture<'static, Result<EventStreamResponse, EventStreamError>> {
        let client = self.client.clone();
        let loopback = self.loopback.clone();
        let deadline = OpenDeadline {
            at: self.clock.now() + self.open_timeout,
            clock: self.clock.clone(),
        };
        Box::pin(async move {
            let url = Url::parse(&request.url).map_err(|_| EventStreamError::InvalidUrl)?;
            let direct = loopback.is_some_and(|cap| cap.matches(&url));
            let route = client
                .stream_route(&url, direct)
                .await
                .map_err(|error| EventStreamError::from_shared_error(error.into()))?;
            let explicit_proxy = route.proxy.is_some();
            let client = streaming_client(route, false, None, &deadline)
                .await
                .map_err(EventStreamError::from_shared_error)?;
            deadline
                .remaining()
                .map_err(EventStreamError::from_shared_error)?;
            let mut response = client
                .get(url)
                .headers(request.headers)
                .send()
                .await
                .map_err(|error| {
                    EventStreamError::from_shared_error(open_error(&error, explicit_proxy))
                })?;
            let status = response.status();
            let headers = std::mem::take(response.headers_mut());
            let body = response
                .bytes_stream()
                .map_err(io::Error::other)
                .into_async_read();
            Ok(EventStreamResponse {
                status,
                headers,
                body: Box::pin(SharedBody(AsyncBody::from_reader(body))),
            })
        })
    }
}

struct SharedBody(AsyncBody);

impl AsyncRead for SharedBody {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let count =
            std::task::ready!(Pin::new(&mut self.0).poll_read(cx, buf.initialize_unfilled()))?;
        buf.advance(count);
        Poll::Ready(Ok(()))
    }
}

/// An owned SSE subscription. Dropping it cancels the current read or reconnect.
pub struct EventStream {
    queue: Arc<Queue>,
    cancel: Mutex<Option<oneshot::Sender<()>>>,
}

impl fmt::Debug for EventStream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EventStream").finish_non_exhaustive()
    }
}

impl EventStream {
    /// Receive the next event or the terminal error, if any.
    pub async fn next(&mut self) -> Option<Result<EventStreamEvent, EventStreamError>> {
        poll_fn(|cx| {
            let mut state = self.queue.state.lock().unwrap();
            if let Some((event, bytes)) = state.events.pop_front() {
                state.bytes -= bytes;
                drop(state);
                self.queue.space.wake();
                Poll::Ready(Some(Ok(event.into_public())))
            } else if state.ended {
                Poll::Ready(state.error.take().map(Err))
            } else {
                self.queue.readable.register(cx.waker());
                Poll::Pending
            }
        })
        .await
    }

    /// Close the subscription and discard buffered events.
    pub fn close(&self) {
        if let Some(cancel) = self.cancel.lock().unwrap().take() {
            let _ = cancel.send(());
            let mut state = self.queue.state.lock().unwrap();
            state.events.clear();
            state.bytes = 0;
            state.error = None;
            state.ended = true;
            drop(state);
            self.queue.readable.wake();
        }
    }
}

#[derive(Default)]
struct Queue {
    state: Mutex<Queued>,
    space: AtomicWaker,
    readable: AtomicWaker,
}

#[derive(Default)]
struct Queued {
    events: VecDeque<(BufferedEvent, usize)>,
    bytes: usize,
    ended: bool,
    error: Option<EventStreamError>,
}

impl Queue {
    async fn wait_until(&self, ready: impl Fn(&Queued) -> bool) {
        poll_fn(|cx| {
            let state = self.state.lock().unwrap();
            if ready(&state) || state.ended {
                Poll::Ready(())
            } else {
                self.space.register(cx.waker());
                Poll::Pending
            }
        })
        .await;
    }

    async fn push(&self, event: BufferedEvent) {
        let bytes = event.bytes();
        self.wait_until(|state| state.bytes + bytes <= MAX_QUEUE_BYTES)
            .await;
        let mut state = self.state.lock().unwrap();
        if !state.ended {
            state.bytes += bytes;
            state.events.push_back((event, bytes));
            drop(state);
            tracing::trace!(direction = "recv", kind = "event");
            self.readable.wake();
        }
    }

    fn finish(&self, error: Option<EventStreamError>) {
        let mut state = self.state.lock().unwrap();
        if !state.ended {
            state.ended = true;
            state.error = error;
        }
        drop(state);
        self.readable.wake();
    }
}

struct StreamSpan(Option<Span>);

impl StreamSpan {
    fn span(&self) -> &Span {
        self.0.as_ref().unwrap()
    }

    fn take(&mut self) -> Span {
        self.0.take().unwrap()
    }

    fn finish(&mut self, result: &'static str) {
        let span = self.take();
        Span::with_subscriber(&span, |(_, subscriber)| {
            tracing::dispatcher::with_default(subscriber, || {
                span.in_scope(|| tracing::debug!(result, "SSE stream ended"));
            });
        });
    }
}

impl Drop for StreamSpan {
    fn drop(&mut self) {
        if self.0.is_some() {
            self.finish("cancelled");
        }
    }
}

impl HttpClient {
    pub async fn open_event_stream(
        &self,
        options: EventStreamOptions,
    ) -> Result<EventStream, EventStreamError> {
        let connector = Arc::new(SharedConnector {
            client: self.clone(),
            loopback: options.loopback.clone(),
            clock: options.clock.clone(),
            open_timeout: options.open_timeout,
        });
        self.open_sse(options, connector).await
    }

    #[doc(hidden)]
    pub async fn open_event_stream_with_connector_for_test<
        C: EventStreamConnector + ?Sized + 'static,
    >(
        &self,
        options: EventStreamOptions,
        connector: Arc<C>,
    ) -> Result<EventStream, EventStreamError> {
        self.open_sse(options, connector).await
    }

    async fn open_sse<C: EventStreamConnector + ?Sized + 'static>(
        &self,
        options: EventStreamOptions,
        connector: Arc<C>,
    ) -> Result<EventStream, EventStreamError> {
        let url = parse_stream_url(&options.url, &["http", "https"]);
        let lifetime = self.stream_lifetime();
        let span = tracing::info_span!(
            "sse-stream",
            caller = %self.caller(),
            host = url.as_ref().ok().and_then(Url::host_str).unwrap_or(""),
        );
        let group = StreamSpan(Some(span));
        let lifetime = lifetime.map_err(|()| EventStreamError::Cancelled)?;
        let scoped = lifetime.is_scoped();
        let unavailable = self.stream_context().is_none();
        run_open(scoped, async move {
            let mut group = group;
            if unavailable {
                group
                    .span()
                    .in_scope(|| EventStreamError::Unavailable.report());
                group.finish("refused");
                return Err(EventStreamError::Unavailable);
            }
            let validated = group
                .span()
                .in_scope(|| Subscription::new(options, connector, url));
            let mut subscription = match validated {
                Ok(subscription) => subscription,
                Err(error) => {
                    group.span().in_scope(|| error.report_refusal());
                    group.finish("refused");
                    return Err(error);
                }
            };
            let opened = {
                let open = async {
                    let mut open = std::pin::pin!(subscription.open());
                    poll_fn(|cx| {
                        let _runtime = reqwest_client::runtime().enter();
                        group.span().in_scope(|| open.as_mut().poll(cx))
                    })
                    .await
                }
                .with_current_subscriber();
                match select(std::pin::pin!(lifetime.cancelled()), std::pin::pin!(open)).await {
                    Either::Left(_) => return Err(EventStreamError::Cancelled),
                    Either::Right((result, _)) => result,
                }
            };
            let body = match opened {
                Ok(body) => body,
                Err(error) => {
                    group.finish(error.result());
                    return Err(error);
                }
            };

            let queue = Arc::new(Queue::default());
            let (cancel, cancelled) = oneshot::channel();
            if let Some(body) = body {
                let queue = queue.clone();
                let span = group.take();
                reqwest_client::runtime().spawn(
                    async move {
                        async {
                            let run = select(cancelled, Box::pin(subscription.run(body, &queue)));
                            let (result, terminal) =
                                match select(std::pin::pin!(lifetime.cancelled()), run).await {
                                    Either::Left(_) => ("cancelled", None),
                                    Either::Right((Either::Left((Ok(()), _)), _)) => {
                                        ("closed", None)
                                    }
                                    Either::Right((Either::Left((Err(_), _)), _)) => {
                                        ("cancelled", None)
                                    }
                                    Either::Right((Either::Right((Ok(()), _)), _)) => {
                                        ("ended", None)
                                    }
                                    Either::Right((Either::Right((Err(error), _)), _)) => {
                                        (error.result(), Some(error))
                                    }
                                };
                            tracing::debug!(result, "SSE stream ended");
                            queue.finish(terminal);
                        }
                        .instrument(span)
                        .await;
                        drop(lifetime);
                    }
                    .with_current_subscriber(),
                );
            } else {
                group.finish("ended");
                queue.finish(None);
            }
            Ok(EventStream {
                queue,
                cancel: Mutex::new(Some(cancel)),
            })
        })
        .await
    }
}

struct TourRetries {
    remaining: u32,
    on_retry: Box<dyn Fn(Duration) + Send + Sync>,
}

struct Subscription<C: ?Sized> {
    connector: Arc<C>,
    url: Url,
    headers: HeaderMap,
    caller_header_bytes: usize,
    checkpoint: Option<String>,
    reconnect: bool,
    tour_retries: Option<TourRetries>,
    idle_timeout: Option<Duration>,
    open_timeout: Duration,
    clock: Arc<dyn WebSocketClock>,
    jitter: Arc<dyn EventStreamJitter>,
    attempt: u32,
    consecutive_failures: u32,
    retry: Duration,
}

impl<C: EventStreamConnector + ?Sized> Subscription<C> {
    fn new(
        options: EventStreamOptions,
        connector: Arc<C>,
        url: Result<Url, WebSocketError>,
    ) -> Result<Self, EventStreamError> {
        let url = url.map_err(EventStreamError::from_shared_error)?;
        if url.scheme() == "http" && !options.loopback.is_some_and(|cap| cap.matches(&url)) {
            return Err(EventStreamError::DisallowedScheme);
        }
        url.as_str()
            .parse::<Uri>()
            .map_err(|_| EventStreamError::InvalidUrl)?;
        let (mut headers, caller_header_bytes) =
            stream_request_headers(&options.headers, Some(LAST_EVENT_ID))
                .map_err(EventStreamError::from_shared_error)?;
        if let Some(id) = &options.last_event_id {
            resume_header(id, caller_header_bytes)?;
        }
        headers
            .entry(header::ACCEPT)
            .or_insert(HeaderValue::from_static("text/event-stream"));
        Ok(Self {
            connector,
            url,
            headers,
            caller_header_bytes,
            checkpoint: options.last_event_id,
            reconnect: options.reconnect,
            tour_retries: options.tour_retries,
            idle_timeout: options.idle_timeout,
            open_timeout: options.open_timeout,
            clock: options.clock,
            jitter: options.jitter,
            attempt: 0,
            consecutive_failures: 0,
            retry: INITIAL_RETRY,
        })
    }

    async fn open(&mut self) -> Result<Option<Body>, EventStreamError> {
        loop {
            self.attempt = self.attempt.saturating_add(1);
            let span = tracing::info_span!("sse-connect", attempt = self.attempt);
            let result = async {
                let result = self.connect().await;
                if let Err(error) = result {
                    error.report();
                }
                result
            }
            .instrument(span)
            .await;
            match result {
                Err(error) if self.can_retry() && error.retryable() => {
                    self.wait_to_retry().await;
                }
                result => return result,
            }
        }
    }

    async fn connect(&self) -> Result<Option<Body>, EventStreamError> {
        let mut headers = self.headers.clone();
        if let Some(id) = &self.checkpoint {
            headers.insert(LAST_EVENT_ID, resume_header(id, self.caller_header_bytes)?);
        }
        let request = EventStreamRequest {
            url: self.url.to_string(),
            headers,
            attempt: self.attempt,
        };
        let response = self
            .timed(Some(self.open_timeout), async {
                self.connector.connect(request).await
            })
            .await?;
        match response.status {
            StatusCode::NO_CONTENT => Ok(None),
            StatusCode::OK => {
                let content_type = single_header(&response.headers, header::CONTENT_TYPE)
                    .map_err(|_| EventStreamError::InvalidContentType)?;
                if content_type.is_none_or(|value| {
                    !value
                        .split(';')
                        .next()
                        .unwrap_or("")
                        .trim()
                        .eq_ignore_ascii_case("text/event-stream")
                }) {
                    return Err(EventStreamError::InvalidContentType);
                }
                Ok(Some(response.body))
            }
            status if status.is_redirection() => {
                Err(EventStreamError::RedirectRefused(status.as_u16()))
            }
            status => Err(EventStreamError::BadStatus(status.as_u16())),
        }
    }

    async fn run(mut self, mut body: Body, queue: &Queue) -> Result<(), EventStreamError> {
        loop {
            let result = self.read(body, queue).await;
            if let Err(error) = result {
                error.report();
            }
            if !self.can_retry() || result.is_err_and(|error| !error.retryable()) {
                return result;
            }
            // Deliver every event accepted with this checkpoint before the next GET.
            queue.wait_until(|state| state.events.is_empty()).await;
            self.wait_to_retry().await;
            match self.open().await? {
                Some(next) => body = next,
                None => return Ok(()),
            }
        }
    }

    async fn read(&mut self, mut body: Body, queue: &Queue) -> Result<(), EventStreamError> {
        let mut parser = Parser::new(self.checkpoint.clone());
        let mut buffer = [0; 8 * 1024];
        loop {
            // Idle time measures a body read. A full queue pauses body reads and their timer.
            queue.wait_until(has_room).await;
            let count = self
                .timed(self.idle_timeout, async {
                    body.read(&mut buffer)
                        .await
                        .map_err(|error| match error.kind() {
                            io::ErrorKind::TimedOut => EventStreamError::Timeout,
                            _ => EventStreamError::Transport,
                        })
                })
                .await?;
            if count == 0 {
                return Ok(());
            }
            let mut input = &buffer[..count];
            while !input.is_empty() {
                queue.wait_until(has_room).await;
                if let Some(event) =
                    parser.next(&mut input, &mut self.checkpoint, &mut self.retry)?
                {
                    queue.push(event).await;
                    self.consecutive_failures = 0;
                }
            }
            tokio::task::yield_now().await;
        }
    }

    fn can_retry(&self) -> bool {
        self.reconnect
            && self
                .tour_retries
                .as_ref()
                .is_none_or(|policy| policy.remaining > 0)
    }

    async fn wait_to_retry(&mut self) {
        let base = self.retry.clamp(MIN_RETRY, MAX_RETRY);
        let delay = (base * (1 << self.consecutive_failures.min(8))).min(MAX_RETRY);
        let delay = self.jitter.jitter(delay).clamp(MIN_RETRY, MAX_RETRY);
        self.consecutive_failures = self.consecutive_failures.saturating_add(1);
        tracing::debug!(
            delay_ms = delay.as_millis() as u64,
            "SSE reconnect scheduled"
        );
        if let Some(policy) = &mut self.tour_retries {
            policy.remaining -= 1;
            (policy.on_retry)(delay);
        }
        self.clock.sleep(delay).await;
    }

    async fn timed<T>(
        &self,
        timeout: Option<Duration>,
        work: impl Future<Output = Result<T, EventStreamError>>,
    ) -> Result<T, EventStreamError> {
        if let Some(timeout) = timeout {
            match select(self.clock.sleep(timeout), std::pin::pin!(work)).await {
                Either::Left(_) => Err(EventStreamError::Timeout),
                Either::Right((result, _)) => result,
            }
        } else {
            work.await
        }
    }
}

fn has_room(state: &Queued) -> bool {
    state.events.len() < MAX_QUEUE_EVENTS && state.bytes < MAX_QUEUE_BYTES
}

fn resume_header(id: &str, caller_header_bytes: usize) -> Result<HeaderValue, EventStreamError> {
    if id.len() > MAX_ID_BYTES {
        return Err(EventStreamError::IdTooLong);
    }
    if caller_header_bytes + LAST_EVENT_ID.len() + id.len() + 4 > MAX_HEADER_BYTES {
        return Err(EventStreamError::HeadersTooLarge);
    }
    let mut value = HeaderValue::from_str(id).map_err(|_| EventStreamError::InvalidLastEventId)?;
    value.set_sensitive(true);
    Ok(value)
}
