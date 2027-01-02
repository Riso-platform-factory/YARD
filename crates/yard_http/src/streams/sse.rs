use super::{
    HttpClient, LoopbackCapability, MAX_HEADER_BYTES, OPEN_TIMEOUT, OpenDeadline, RuntimeClock,
    StreamKind, WebSocketClock, WebSocketError,
    lifetime::{StreamLifetime, run_open},
    parse_stream_url, single_header, stream_request_headers, valid_stream_limit,
};
use futures::{
    TryStreamExt as _,
    channel::oneshot,
    future::{BoxFuture, Either, select},
    io::AsyncRead as _,
    task::AtomicWaker,
};
use http_client::{
    AsyncBody, Response, StatusCode, Url,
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
const MIN_QUEUE_BYTES: usize = 1024 * 1024;
const INITIAL_RETRY: Duration = Duration::from_secs(3);
const MIN_RETRY: Duration = Duration::from_millis(250);
const MAX_RETRY: Duration = Duration::from_secs(60);
const LAST_EVENT_ID: &str = "last-event-id";

/// The destination, request headers, and reconnect policy for one SSE subscription.
#[must_use]
pub struct EventStreamOptions {
    url: String,
    max_event_bytes: usize,
    headers: Vec<(String, String)>,
    loopback: Option<LoopbackCapability>,
    last_event_id: Option<String>,
    reconnect: bool,
    reconnect_limit: Option<u32>,
    on_reconnect: Option<Box<dyn Fn(Duration) + Send + Sync>>,
    idle_timeout: Option<Duration>,
    open_timeout: Duration,
    clock: Arc<dyn WebSocketClock>,
    jitter: Arc<dyn EventStreamJitter>,
}

impl EventStreamOptions {
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            max_event_bytes: 256 * 1024,
            headers: Vec::new(),
            loopback: None,
            last_event_id: None,
            reconnect: false,
            reconnect_limit: None,
            on_reconnect: None,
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

    /// Limits each event to 1 byte through 16 MiB. Defaults to 256 KiB.
    pub fn max_event_bytes(mut self, bytes: usize) -> Self {
        self.max_event_bytes = bytes;
        self
    }

    /// Reconnects after end of stream or temporary failures (off by default).
    ///
    /// Use [`Self::reconnect_limit`] to bound consecutive reconnects without an
    /// intervening event, and [`Self::on_reconnect`] to observe each scheduled
    /// wait before it starts.
    pub fn reconnect(mut self, reconnect: bool) -> Self {
        self.reconnect = reconnect;
        self
    }

    /// Limits consecutive reconnects when [`Self::reconnect`] is enabled.
    ///
    /// An arriving event resets the count and backoff. `0` disables retries;
    /// omitting the limit retries indefinitely.
    pub fn reconnect_limit(mut self, reconnects: u32) -> Self {
        self.reconnect_limit = Some(reconnects);
        self
    }

    /// Called once before each reconnect wait with the actual jittered delay.
    ///
    /// Also runs during the initial open; not called when giving up or closing.
    pub fn on_reconnect(mut self, f: impl Fn(Duration) + Send + Sync + 'static) -> Self {
        self.on_reconnect = Some(Box::new(f));
        self
    }

    pub fn idle_timeout(mut self, timeout: Option<Duration>) -> Self {
        self.idle_timeout = timeout;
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

    #[cfg(any(test, feature = "test-support"))]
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
    InvalidLimit,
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
    pub(super) fn reason(self) -> &'static str {
        match self {
            Self::InvalidUrl => "invalid SSE URL",
            Self::InvalidLimit => "invalid SSE size limit",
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

    pub(super) fn from_shared_error(error: WebSocketError) -> Self {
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

pub struct EventStreamRequest {
    pub url: String,
    pub headers: HeaderMap,
    #[cfg(any(test, feature = "test-support"))]
    pub attempt: u32,
}

type Body = Pin<Box<dyn AsyncRead + Send>>;

pub struct EventStreamResponse {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Body,
}

impl EventStreamResponse {
    fn into_body(self) -> Result<Option<Body>, EventStreamError> {
        match self.status {
            StatusCode::NO_CONTENT => Ok(None),
            StatusCode::OK => {
                let content_type = single_header(&self.headers, header::CONTENT_TYPE)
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
                Ok(Some(self.body))
            }
            status if status.is_redirection() => {
                Err(EventStreamError::RedirectRefused(status.as_u16()))
            }
            status => Err(EventStreamError::BadStatus(status.as_u16())),
        }
    }
}

/// Why an attempt failed, and whether waiting may repair it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EventStreamFailure {
    pub error: EventStreamError,
    pub temporary: bool,
}

impl From<EventStreamError> for EventStreamFailure {
    fn from(error: EventStreamError) -> Self {
        Self {
            error,
            temporary: error.retryable(),
        }
    }
}

pub trait EventStreamConnector: Send + Sync {
    fn connect(
        &self,
        request: EventStreamRequest,
    ) -> BoxFuture<'static, Result<EventStreamResponse, EventStreamFailure>>;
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
    ) -> BoxFuture<'static, Result<EventStreamResponse, EventStreamFailure>> {
        let client = self.client.clone();
        let loopback = self.loopback.clone();
        let deadline = OpenDeadline {
            at: self.clock.now() + self.open_timeout,
            clock: self.clock.clone(),
        };
        Box::pin(async move {
            let url = Url::parse(&request.url).map_err(|_| EventStreamError::InvalidUrl)?;
            let loopback = loopback.as_ref().filter(|cap| cap.matches(&url));
            let mut response = client
                .send_stream_request(url, request.headers, loopback, StreamKind::Sse, &deadline)
                .await
                .map_err(|failure| EventStreamFailure {
                    error: EventStreamError::from_shared_error(failure.error),
                    temporary: failure.temporary,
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
            // Fails only when the stream task has exited.
            cancel.send(()).ok();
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
    max_event_bytes: usize,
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
    fn max_queue_bytes(&self) -> usize {
        self.max_event_bytes.max(MIN_QUEUE_BYTES)
    }

    async fn wait_for_room(&self) {
        self.wait_until(|state| {
            state.events.len() < MAX_QUEUE_EVENTS && state.bytes < self.max_queue_bytes()
        })
        .await;
    }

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
        self.wait_until(|state| state.bytes + bytes <= self.max_queue_bytes())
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
    fn begin(
        client: &HttpClient,
        span: Span,
        limit: usize,
    ) -> Result<(Self, StreamLifetime), EventStreamError> {
        let mut group = Self(Some(span));
        let lifetime = client
            .stream_lifetime()
            .map_err(|()| EventStreamError::Cancelled)?;
        if client.stream_context().is_none() {
            group
                .span()
                .in_scope(|| EventStreamError::Unavailable.report());
            group.finish("refused");
            return Err(EventStreamError::Unavailable);
        }
        if !valid_stream_limit(limit) {
            return Err(group.refuse(EventStreamError::InvalidLimit));
        }
        Ok((group, lifetime))
    }

    fn refuse(&mut self, error: EventStreamError) -> EventStreamError {
        self.span().in_scope(|| error.report_refusal());
        self.finish("refused");
        error
    }

    fn start<F>(
        mut self,
        lifetime: StreamLifetime,
        body: Option<Body>,
        max_event_bytes: usize,
        read: impl FnOnce(Body, Arc<Queue>) -> F + Send + 'static,
    ) -> EventStream
    where
        F: Future<Output = Result<(), EventStreamError>> + Send,
    {
        let queue = Arc::new(Queue {
            max_event_bytes,
            ..Queue::default()
        });
        let (cancel, cancelled) = oneshot::channel();
        if let Some(body) = body {
            let queue = queue.clone();
            let span = self.take();
            reqwest_client::runtime().spawn(
                async move {
                    async {
                        let run = select(cancelled, Box::pin(read(body, queue.clone())));
                        let (result, terminal) =
                            match select(std::pin::pin!(lifetime.cancelled()), run).await {
                                Either::Left(_) => ("cancelled", None),
                                Either::Right((Either::Left((Ok(()), _)), _)) => ("closed", None),
                                Either::Right((Either::Left((Err(_), _)), _)) => {
                                    ("cancelled", None)
                                }
                                Either::Right((Either::Right((Ok(()), _)), _)) => ("ended", None),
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
            self.finish("ended");
            queue.finish(None);
        }
        EventStream {
            queue,
            cancel: Mutex::new(Some(cancel)),
        }
    }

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
    /// Reads events from an existing response, without sending or retrying a request.
    pub fn read_event_stream(
        &self,
        response: Response<AsyncBody>,
        max_event_bytes: usize,
    ) -> Result<EventStream, EventStreamError> {
        let span = tracing::info_span!("sse-stream", caller = %self.caller());
        let (mut group, lifetime) = StreamSpan::begin(self, span, max_event_bytes)?;
        let (parts, body) = response.into_parts();
        let body = EventStreamResponse {
            status: parts.status,
            headers: parts.headers,
            body: Box::pin(SharedBody(body)),
        }
        .into_body()
        .map_err(|error| group.refuse(error))?;
        Ok(group.start(lifetime, body, max_event_bytes, EventReader::read_response))
    }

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

    #[cfg(any(test, feature = "test-support"))]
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
        let span = tracing::info_span!(
            "sse-stream",
            caller = %self.caller(),
            host = url.as_ref().ok().and_then(Url::host_str).unwrap_or(""),
        );
        let max_event_bytes = options.max_event_bytes;
        let (mut group, lifetime) = StreamSpan::begin(self, span, max_event_bytes)?;
        run_open(lifetime.is_scoped(), async move {
            let mut subscription = group
                .span()
                .in_scope(|| Subscription::new(options, connector, url))
                .map_err(|error| group.refuse(error))?;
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

            Ok(
                group.start(lifetime, body, max_event_bytes, move |body, queue| {
                    subscription.run(body, queue)
                }),
            )
        })
        .await
    }
}

struct Subscription<C: ?Sized> {
    connector: Arc<C>,
    url: Url,
    headers: HeaderMap,
    caller_header_bytes: usize,
    reader: EventReader,
    reconnect: bool,
    reconnect_limit: Option<u32>,
    on_reconnect: Option<Box<dyn Fn(Duration) + Send + Sync>>,
    idle_timeout: Option<Duration>,
    open_timeout: Duration,
    clock: Arc<dyn WebSocketClock>,
    jitter: Arc<dyn EventStreamJitter>,
    attempt: u32,
}

#[derive(Default)]
struct EventReader {
    checkpoint: Option<String>,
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
            reader: EventReader {
                checkpoint: options.last_event_id,
                retry: INITIAL_RETRY,
                consecutive_failures: 0,
            },
            reconnect: options.reconnect,
            reconnect_limit: options.reconnect_limit,
            on_reconnect: options.on_reconnect,
            idle_timeout: options.idle_timeout,
            open_timeout: options.open_timeout,
            clock: options.clock,
            jitter: options.jitter,
            attempt: 0,
        })
    }

    async fn open(&mut self) -> Result<Option<Body>, EventStreamError> {
        loop {
            self.attempt = self.attempt.saturating_add(1);
            let span = tracing::info_span!("sse-connect", attempt = self.attempt);
            let result = async {
                let result = self.connect().await;
                if let Err(failure) = result {
                    failure.error.report();
                }
                result
            }
            .instrument(span)
            .await;
            match result {
                Err(failure) if self.can_retry() && failure.temporary => {
                    self.wait_to_retry().await;
                }
                result => return result.map_err(|failure| failure.error),
            }
        }
    }

    async fn connect(&self) -> Result<Option<Body>, EventStreamFailure> {
        let mut headers = self.headers.clone();
        if let Some(id) = &self.reader.checkpoint {
            headers.insert(LAST_EVENT_ID, resume_header(id, self.caller_header_bytes)?);
        }
        let request = EventStreamRequest {
            url: self.url.to_string(),
            headers,
            #[cfg(any(test, feature = "test-support"))]
            attempt: self.attempt,
        };
        let response = timed(
            Some((self.clock.as_ref(), self.open_timeout)),
            self.connector.connect(request),
        )
        .await?;
        response.into_body().map_err(Into::into)
    }

    async fn run(mut self, mut body: Body, queue: Arc<Queue>) -> Result<(), EventStreamError> {
        loop {
            let idle = self
                .idle_timeout
                .map(|timeout| (self.clock.as_ref(), timeout));
            let result = self.reader.read(body, &queue, idle).await;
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

    fn can_retry(&self) -> bool {
        self.reconnect
            && self
                .reconnect_limit
                .is_none_or(|limit| self.reader.consecutive_failures < limit)
    }

    async fn wait_to_retry(&mut self) {
        let base = self.reader.retry.clamp(MIN_RETRY, MAX_RETRY);
        let delay = (base * (1 << self.reader.consecutive_failures.min(8))).min(MAX_RETRY);
        let delay = self.jitter.jitter(delay).max(MIN_RETRY);
        self.reader.consecutive_failures = self.reader.consecutive_failures.saturating_add(1);
        tracing::debug!(
            delay_ms = delay.as_millis() as u64,
            "SSE reconnect scheduled"
        );
        if let Some(on_reconnect) = &self.on_reconnect {
            on_reconnect(delay);
        }
        self.clock.sleep(delay).await;
    }
}

impl EventReader {
    async fn read_response(body: Body, queue: Arc<Queue>) -> Result<(), EventStreamError> {
        Self::default()
            .read(body, &queue, None)
            .await
            .inspect_err(|error| {
                // LoggedBody already reports read failures in http-request.
                if !matches!(
                    error,
                    EventStreamError::Timeout | EventStreamError::Transport
                ) {
                    error.report();
                }
            })
    }

    async fn read(
        &mut self,
        mut body: Body,
        queue: &Queue,
        idle: Option<(&dyn WebSocketClock, Duration)>,
    ) -> Result<(), EventStreamError> {
        let mut parser = Parser::new(self.checkpoint.clone(), queue.max_event_bytes);
        let mut buffer = [0; 8 * 1024];
        loop {
            // Idle time measures a body read. A full queue pauses body reads and their timer.
            queue.wait_for_room().await;
            let count = timed(idle, async {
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
                queue.wait_for_room().await;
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
}

async fn timed<T, E: From<EventStreamError>>(
    timeout: Option<(&dyn WebSocketClock, Duration)>,
    work: impl Future<Output = Result<T, E>>,
) -> Result<T, E> {
    if let Some((clock, timeout)) = timeout {
        match select(clock.sleep(timeout), std::pin::pin!(work)).await {
            Either::Left(_) => Err(EventStreamError::Timeout.into()),
            Either::Right((result, _)) => result,
        }
    } else {
        work.await
    }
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
