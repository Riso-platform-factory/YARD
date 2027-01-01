//! Shared scripted transport, chunked/scripted `AsyncRead` bodies, exact manual clock,
//! deterministic jitter, and loopback HTTP/1.1 SSE server helpers for `yard_http` part C tests.

use super::support::{ParsedRequest, read_http_request, read_http_request_with_body};
use std::{
    collections::VecDeque,
    future::Future,
    io::{self, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    pin::Pin,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    task::{Context, Poll, Waker},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use tokio::io::{AsyncRead, ReadBuf};
use yard_http::{
    EventStreamConnector, EventStreamError, EventStreamFailure, EventStreamJitter,
    EventStreamRequest, EventStreamResponse, WebSocketClock,
    http_client::{
        AsyncBody, Response, StatusCode,
        http::{HeaderMap, HeaderName, HeaderValue, header},
    },
};

pub fn sse_headers() -> HeaderMap {
    headers_with(&[("content-type", "text/event-stream")])
}

pub fn headers_with(pairs: &[(&str, &str)]) -> HeaderMap {
    let mut map = HeaderMap::new();
    for (name, value) in pairs {
        map.append(
            HeaderName::from_bytes(name.as_bytes()).expect("valid test header name"),
            HeaderValue::from_str(value).expect("valid test header value"),
        );
    }
    map
}

/// An `AsyncRead` body that yields pre-scripted chunks in exact order, then EOF.
pub struct ChunkedBody {
    chunks: VecDeque<Vec<u8>>,
    trailing_err: Option<io::ErrorKind>,
}

impl ChunkedBody {
    pub fn from_chunks<I, B>(chunks: I) -> Self
    where
        I: IntoIterator<Item = B>,
        B: Into<Vec<u8>>,
    {
        Self {
            chunks: chunks.into_iter().map(Into::into).collect(),
            trailing_err: None,
        }
    }

    /// Delivers `bytes` strictly one byte per `poll_read`.
    pub fn single_bytes(bytes: &[u8]) -> Self {
        Self::from_chunks(bytes.iter().map(|&b| vec![b]))
    }

    pub fn from_bytes(bytes: impl Into<Vec<u8>>) -> Self {
        let data = bytes.into();
        let mut chunks = VecDeque::new();
        if !data.is_empty() {
            chunks.push_back(data);
        }
        Self {
            chunks,
            trailing_err: None,
        }
    }

    pub fn with_trailing_error(mut self, kind: io::ErrorKind) -> Self {
        self.trailing_err = Some(kind);
        self
    }
}

impl AsyncRead for ChunkedBody {
    fn poll_read(
        mut self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        while let Some(front) = self.chunks.front_mut() {
            if front.is_empty() {
                self.chunks.pop_front();
                continue;
            }
            let take = buf.remaining().min(front.len());
            buf.put_slice(&front[..take]);
            front.drain(..take);
            if front.is_empty() {
                self.chunks.pop_front();
            }
            return Poll::Ready(Ok(()));
        }
        if let Some(kind) = self.trailing_err.take() {
            return Poll::Ready(Err(io::Error::new(kind, "chunked body error")));
        }
        Poll::Ready(Ok(()))
    }
}

struct BodyState {
    bytes: VecDeque<u8>,
    eof: bool,
    err: Option<io::ErrorKind>,
    dropped: bool,
    read_calls: usize,
    bytes_read: usize,
    waker: Option<Waker>,
}

impl BodyState {
    fn new() -> Self {
        Self {
            bytes: VecDeque::new(),
            eof: false,
            err: None,
            dropped: false,
            read_calls: 0,
            bytes_read: 0,
            waker: None,
        }
    }
}

/// Interactive `AsyncRead` body controlled by [`ScriptedBodySender`].
pub struct ScriptedBody {
    shared: Arc<(Mutex<BodyState>, Condvar)>,
}

/// Controller for pushing bytes, injecting EOF/errors, and observing backpressure or drop.
#[derive(Clone)]
pub struct ScriptedBodySender {
    shared: Arc<(Mutex<BodyState>, Condvar)>,
}

pub fn scripted_body() -> (ScriptedBody, ScriptedBodySender) {
    let shared = Arc::new((Mutex::new(BodyState::new()), Condvar::new()));
    (
        ScriptedBody {
            shared: Arc::clone(&shared),
        },
        ScriptedBodySender { shared },
    )
}

impl AsyncRead for ScriptedBody {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let (lock, cvar) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        state.read_calls += 1;
        if !state.bytes.is_empty() {
            let take = buf.remaining().min(state.bytes.len());
            let mut tmp = vec![0u8; take];
            for slot in &mut tmp {
                *slot = state.bytes.pop_front().unwrap();
            }
            buf.put_slice(&tmp);
            state.bytes_read += take;
            if state.bytes.is_empty() {
                cvar.notify_all();
            }
            return Poll::Ready(Ok(()));
        }
        if let Some(kind) = state.err.take() {
            cvar.notify_all();
            return Poll::Ready(Err(io::Error::new(kind, "scripted SSE body read error")));
        }
        if state.eof {
            cvar.notify_all();
            return Poll::Ready(Ok(()));
        }
        state.waker = Some(cx.waker().clone());
        cvar.notify_all();
        Poll::Pending
    }
}

impl Drop for ScriptedBody {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        state.dropped = true;
        cvar.notify_all();
    }
}

impl ScriptedBodySender {
    pub fn push(&self, data: &[u8]) {
        let (lock, _) = &*self.shared;
        let waker = {
            let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
            state.bytes.extend(data.iter().copied());
            state.waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    pub fn close_eof(&self) {
        let (lock, _) = &*self.shared;
        let waker = {
            let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
            state.eof = true;
            state.waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    pub fn fail(&self, kind: io::ErrorKind) {
        let (lock, _) = &*self.shared;
        let waker = {
            let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
            state.err = Some(kind);
            state.waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    pub fn unread_bytes(&self) -> usize {
        let (lock, _) = &*self.shared;
        let state = lock.lock().unwrap_or_else(|e| e.into_inner());
        state.bytes.len()
    }

    pub fn bytes_read(&self) -> usize {
        let (lock, _) = &*self.shared;
        let state = lock.lock().unwrap_or_else(|e| e.into_inner());
        state.bytes_read
    }

    pub fn is_dropped(&self) -> bool {
        let (lock, _) = &*self.shared;
        let state = lock.lock().unwrap_or_else(|e| e.into_inner());
        state.dropped
    }

    pub fn wait_bytes_drained(&self, timeout: Duration) -> bool {
        let (lock, cvar) = &*self.shared;
        let deadline = Instant::now() + timeout;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        while !state.bytes.is_empty() {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return false;
            };
            let (guard, result) = cvar
                .wait_timeout(state, remaining)
                .unwrap_or_else(|e| e.into_inner());
            state = guard;
            if result.timed_out() && !state.bytes.is_empty() {
                return false;
            }
        }
        true
    }

    pub fn wait_polling(&self, timeout: Duration) -> bool {
        let (lock, cvar) = &*self.shared;
        let deadline = Instant::now() + timeout;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        while state.waker.is_none() && !state.dropped {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return false;
            };
            let (guard, result) = cvar
                .wait_timeout(state, remaining)
                .unwrap_or_else(|e| e.into_inner());
            state = guard;
            if result.timed_out() && state.waker.is_none() && !state.dropped {
                return false;
            }
        }
        state.waker.is_some()
    }

    pub fn wait_dropped(&self, timeout: Duration) -> bool {
        let (lock, cvar) = &*self.shared;
        let deadline = Instant::now() + timeout;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        while !state.dropped {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return false;
            };
            let (guard, result) = cvar
                .wait_timeout(state, remaining)
                .unwrap_or_else(|e| e.into_inner());
            state = guard;
            if result.timed_out() && !state.dropped {
                return false;
            }
        }
        true
    }
}

struct PendingState {
    started: bool,
    dropped: bool,
}

/// Handle observing a connect attempt that stays pending until dropped (cancelled or timed out).
#[derive(Clone)]
pub struct PendingConnectHandle {
    shared: Arc<(Mutex<PendingState>, Condvar)>,
}

impl Default for PendingConnectHandle {
    fn default() -> Self {
        Self::new()
    }
}

impl PendingConnectHandle {
    pub fn new() -> Self {
        Self {
            shared: Arc::new((
                Mutex::new(PendingState {
                    started: false,
                    dropped: false,
                }),
                Condvar::new(),
            )),
        }
    }

    pub fn wait_started(&self, timeout: Duration) -> bool {
        let (lock, cvar) = &*self.shared;
        let deadline = Instant::now() + timeout;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        while !state.started {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return false;
            };
            let (guard, result) = cvar
                .wait_timeout(state, remaining)
                .unwrap_or_else(|e| e.into_inner());
            state = guard;
            if result.timed_out() && !state.started {
                return false;
            }
        }
        true
    }

    pub fn wait_dropped(&self, timeout: Duration) -> bool {
        let (lock, cvar) = &*self.shared;
        let deadline = Instant::now() + timeout;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        while !state.dropped {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return false;
            };
            let (guard, result) = cvar
                .wait_timeout(state, remaining)
                .unwrap_or_else(|e| e.into_inner());
            state = guard;
            if result.timed_out() && !state.dropped {
                return false;
            }
        }
        true
    }

    fn into_future(self) -> PendingConnectFuture {
        {
            let (lock, cvar) = &*self.shared;
            let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
            state.started = true;
            cvar.notify_all();
        }
        PendingConnectFuture {
            shared: self.shared,
        }
    }
}

struct PendingConnectFuture {
    shared: Arc<(Mutex<PendingState>, Condvar)>,
}

impl Future for PendingConnectFuture {
    type Output = Result<EventStreamResponse, EventStreamFailure>;

    fn poll(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Self::Output> {
        Poll::Pending
    }
}

impl Drop for PendingConnectFuture {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        state.dropped = true;
        cvar.notify_all();
    }
}

/// Snapshot of a request passed to [`ScriptedSseConnector`].
#[derive(Clone, Debug)]
pub struct RecordedRequest {
    pub url: String,
    pub headers: HeaderMap,
    pub attempt: u32,
}

impl RecordedRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|v| v.to_str().ok())
    }

    pub fn last_event_id(&self) -> Option<&str> {
        self.header("last-event-id")
    }
}

pub enum ScriptedOutcome {
    Response(EventStreamResponse),
    Error(EventStreamFailure),
    Pending(PendingConnectHandle),
}

struct ConnectorState {
    outcomes: VecDeque<ScriptedOutcome>,
    requests: Vec<RecordedRequest>,
}

/// Deterministic scripted connector implementing [`yard_http::EventStreamConnector`].
#[derive(Clone)]
pub struct ScriptedSseConnector {
    shared: Arc<(Mutex<ConnectorState>, Condvar)>,
}

impl Default for ScriptedSseConnector {
    fn default() -> Self {
        Self::new()
    }
}

impl ScriptedSseConnector {
    pub fn new() -> Self {
        Self {
            shared: Arc::new((
                Mutex::new(ConnectorState {
                    outcomes: VecDeque::new(),
                    requests: Vec::new(),
                }),
                Condvar::new(),
            )),
        }
    }

    pub fn push_ok_body(&self, body: impl AsyncRead + Send + 'static) {
        self.push_response(StatusCode::OK, sse_headers(), body);
    }

    pub fn push_ok_bytes(&self, bytes: impl Into<Vec<u8>>) {
        self.push_ok_body(ChunkedBody::from_bytes(bytes));
    }

    pub fn push_ok_single_bytes(&self, bytes: &[u8]) {
        self.push_ok_body(ChunkedBody::single_bytes(bytes));
    }

    pub fn push_ok_scripted(&self) -> ScriptedBodySender {
        let (body, sender) = scripted_body();
        self.push_ok_body(body);
        sender
    }

    pub fn push_response(
        &self,
        status: StatusCode,
        headers: HeaderMap,
        body: impl AsyncRead + Send + 'static,
    ) {
        self.push_outcome(ScriptedOutcome::Response(EventStreamResponse {
            status,
            headers,
            body: Box::pin(body),
        }));
    }

    pub fn push_status(&self, status: StatusCode) {
        self.push_response(
            status,
            HeaderMap::new(),
            ChunkedBody::from_bytes(Vec::new()),
        );
    }

    pub fn push_status_with_headers(&self, status: StatusCode, headers: HeaderMap) {
        self.push_response(status, headers, ChunkedBody::from_bytes(Vec::new()));
    }

    pub fn push_error(&self, error: EventStreamError) {
        self.push_outcome(ScriptedOutcome::Error(EventStreamFailure::from(error)));
    }

    pub fn push_failure(&self, error: EventStreamError, temporary: bool) {
        self.push_outcome(ScriptedOutcome::Error(EventStreamFailure {
            error,
            temporary,
        }));
    }

    pub fn push_pending(&self) -> PendingConnectHandle {
        let handle = PendingConnectHandle::new();
        self.push_outcome(ScriptedOutcome::Pending(handle.clone()));
        handle
    }

    pub fn push_outcome(&self, outcome: ScriptedOutcome) {
        let (lock, _) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        state.outcomes.push_back(outcome);
    }

    pub fn request_count(&self) -> usize {
        let (lock, _) = &*self.shared;
        let state = lock.lock().unwrap_or_else(|e| e.into_inner());
        state.requests.len()
    }

    pub fn recorded_requests(&self) -> Vec<RecordedRequest> {
        let (lock, _) = &*self.shared;
        let state = lock.lock().unwrap_or_else(|e| e.into_inner());
        state.requests.clone()
    }

    pub fn wait_for_requests(&self, count: usize, timeout: Duration) -> bool {
        let (lock, cvar) = &*self.shared;
        let deadline = Instant::now() + timeout;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        while state.requests.len() < count {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return false;
            };
            let (guard, result) = cvar
                .wait_timeout(state, remaining)
                .unwrap_or_else(|e| e.into_inner());
            state = guard;
            if result.timed_out() && state.requests.len() < count {
                return false;
            }
        }
        true
    }
}

impl EventStreamConnector for ScriptedSseConnector {
    fn connect(
        &self,
        request: EventStreamRequest,
    ) -> Pin<Box<dyn Future<Output = Result<EventStreamResponse, EventStreamFailure>> + Send>> {
        let (lock, cvar) = &*self.shared;
        let outcome = {
            let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
            state.requests.push(RecordedRequest {
                url: request.url,
                headers: request.headers,
                attempt: request.attempt,
            });
            cvar.notify_all();
            state.outcomes.pop_front()
        };
        match outcome {
            Some(ScriptedOutcome::Response(response)) => Box::pin(async move { Ok(response) }),
            Some(ScriptedOutcome::Error(failure)) => Box::pin(async move { Err(failure) }),
            Some(ScriptedOutcome::Pending(handle)) => Box::pin(handle.into_future()),
            None => Box::pin(async { Err(EventStreamFailure::from(EventStreamError::Transport)) }),
        }
    }
}

struct SleepEntry {
    id: u64,
    duration: Duration,
    deadline: Duration,
    fired: bool,
    waker: Option<Waker>,
}

struct ClockState {
    epoch: Instant,
    now: Duration,
    next_id: u64,
    waiters: Vec<SleepEntry>,
    recorded: Vec<Duration>,
}

/// Deterministic driven clock implementing [`yard_http::WebSocketClock`] with exact duration checks.
#[derive(Clone)]
pub struct SseManualClock {
    shared: Arc<(Mutex<ClockState>, Condvar)>,
}

impl Default for SseManualClock {
    fn default() -> Self {
        Self::new()
    }
}

impl SseManualClock {
    pub fn new() -> Self {
        Self {
            shared: Arc::new((
                Mutex::new(ClockState {
                    epoch: Instant::now(),
                    now: Duration::ZERO,
                    next_id: 1,
                    waiters: Vec::new(),
                    recorded: Vec::new(),
                }),
                Condvar::new(),
            )),
        }
    }

    pub fn advance(&self, delta: Duration) {
        let (lock, cvar) = &*self.shared;
        let wakers = {
            let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
            state.now += delta;
            let now = state.now;
            let mut wakers = Vec::new();
            for waiter in &mut state.waiters {
                if !waiter.fired && waiter.deadline <= now {
                    waiter.fired = true;
                    if let Some(waker) = waiter.waker.take() {
                        wakers.push(waker);
                    }
                }
            }
            cvar.notify_all();
            wakers
        };
        for waker in wakers {
            waker.wake();
        }
    }

    pub fn wait_for_exact_sleep(&self, expected: Duration, timeout: Duration) -> bool {
        let (lock, cvar) = &*self.shared;
        let deadline = Instant::now() + timeout;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        let matches = |state: &ClockState| {
            state
                .waiters
                .iter()
                .any(|w| !w.fired && w.waker.is_some() && w.duration == expected)
        };
        while !matches(&state) {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return false;
            };
            let (guard, result) = cvar
                .wait_timeout(state, remaining)
                .unwrap_or_else(|e| e.into_inner());
            state = guard;
            if result.timed_out() && !matches(&state) {
                return false;
            }
        }
        true
    }

    pub fn wait_for_fresh_exact_sleep(&self, expected: Duration, timeout: Duration) -> bool {
        let (lock, cvar) = &*self.shared;
        let deadline = Instant::now() + timeout;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        let matches = |state: &ClockState| {
            let target = state.now + expected;
            state.waiters.iter().any(|w| {
                !w.fired && w.waker.is_some() && w.duration == expected && w.deadline == target
            })
        };
        while !matches(&state) {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return false;
            };
            let (guard, result) = cvar
                .wait_timeout(state, remaining)
                .unwrap_or_else(|e| e.into_inner());
            state = guard;
            if result.timed_out() && !matches(&state) {
                return false;
            }
        }
        true
    }

    pub fn active_sleeps(&self) -> Vec<Duration> {
        let (lock, _) = &*self.shared;
        let state = lock.lock().unwrap_or_else(|e| e.into_inner());
        state
            .waiters
            .iter()
            .filter(|w| !w.fired)
            .map(|w| w.duration)
            .collect()
    }

    pub fn recorded_sleeps(&self) -> Vec<Duration> {
        let (lock, _) = &*self.shared;
        let state = lock.lock().unwrap_or_else(|e| e.into_inner());
        state.recorded.clone()
    }
}

struct SseManualSleep {
    shared: Arc<(Mutex<ClockState>, Condvar)>,
    id: u64,
    done: bool,
}

impl Future for SseManualSleep {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        if self.done {
            return Poll::Ready(());
        }
        let (lock, cvar) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(pos) = state.waiters.iter().position(|w| w.id == self.id) {
            if state.waiters[pos].fired {
                state.waiters.swap_remove(pos);
                drop(state);
                self.done = true;
                return Poll::Ready(());
            }
            state.waiters[pos].waker = Some(cx.waker().clone());
            cvar.notify_all();
            Poll::Pending
        } else {
            drop(state);
            self.done = true;
            Poll::Ready(())
        }
    }
}

impl Drop for SseManualSleep {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        state.waiters.retain(|w| w.id != self.id);
        cvar.notify_all();
    }
}

impl WebSocketClock for SseManualClock {
    fn now(&self) -> Instant {
        let (lock, _) = &*self.shared;
        let state = lock.lock().unwrap_or_else(|e| e.into_inner());
        state.epoch + state.now
    }

    fn sleep(&self, duration: Duration) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        let (lock, cvar) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        let id = state.next_id;
        state.next_id += 1;
        state.recorded.push(duration);
        let fired = duration.is_zero();
        let deadline = state.now + duration;
        if !fired {
            state.waiters.push(SleepEntry {
                id,
                duration,
                deadline,
                fired: false,
                waker: None,
            });
            cvar.notify_all();
        }
        Box::pin(SseManualSleep {
            shared: Arc::clone(&self.shared),
            id,
            done: fired,
        })
    }
}

/// Deterministic jitter seam: records every unjittered backoff delay and adds a fixed offset.
#[derive(Clone)]
pub struct DeterministicJitter {
    offset: Duration,
    seen: Arc<Mutex<Vec<Duration>>>,
}

impl DeterministicJitter {
    pub fn passthrough() -> Self {
        Self::adding(Duration::ZERO)
    }

    pub fn adding(offset: Duration) -> Self {
        Self {
            offset,
            seen: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub fn seen_delays(&self) -> Vec<Duration> {
        self.seen.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl EventStreamJitter for DeterministicJitter {
    fn jitter(&self, delay: Duration) -> Duration {
        self.seen
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(delay);
        delay.saturating_add(self.offset)
    }
}

/// Writes an HTTP/1.1 200 OK SSE header block with `Connection: close` so closing the TCP
/// stream cleanly ends the HTTP body at EOF.
pub fn write_sse_head<W: Write>(
    stream: &mut W,
    content_type: &str,
    extra_headers: &[(&str, &str)],
) {
    let mut head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nCache-Control: no-cache\r\nConnection: close\r\n"
    )
    .into_bytes();
    for (name, value) in extra_headers {
        head.extend_from_slice(format!("{name}: {value}\r\n").as_bytes());
    }
    head.extend_from_slice(b"\r\n");
    let _ = stream.write_all(&head);
    let _ = stream.flush();
}

pub fn write_204<W: Write>(stream: &mut W) {
    let _ = stream.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n");
    let _ = stream.flush();
}

/// Adapts a `tokio::io::AsyncRead` fixture into a `futures::io::AsyncRead` for `AsyncBody`.
pub struct TokioToFuturesReader<R>(pub R);

impl<R: AsyncRead + Unpin> futures::io::AsyncRead for TokioToFuturesReader<R> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut [u8],
    ) -> Poll<io::Result<usize>> {
        let mut read_buf = ReadBuf::new(buf);
        std::task::ready!(Pin::new(&mut self.0).poll_read(cx, &mut read_buf))?;
        Poll::Ready(Ok(read_buf.filled().len()))
    }
}

pub fn async_body_from_tokio<R: AsyncRead + Unpin + Send + Sync + 'static>(reader: R) -> AsyncBody {
    AsyncBody::from_reader(TokioToFuturesReader(reader))
}

pub fn sse_response(
    status: StatusCode,
    headers: &[(&str, &str)],
    body: AsyncBody,
) -> Response<AsyncBody> {
    let mut builder = Response::builder().status(status);
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    builder.body(body).expect("valid test response")
}

/// Loopback HTTP/1.1 server for real end-to-end SSE tests.
pub struct SseServer {
    pub addr: SocketAddr,
    pub accepted: Arc<AtomicUsize>,
    pub hits: Arc<AtomicUsize>,
    pub requests: Arc<Mutex<Vec<ParsedRequest>>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl SseServer {
    pub fn start(
        handler: impl Fn(usize, ParsedRequest, &mut TcpStream) + Send + Sync + 'static,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let accepted = Arc::new(AtomicUsize::new(0));
        let accepted_thread = Arc::clone(&accepted);
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_thread = Arc::clone(&hits);
        let requests = Arc::new(Mutex::new(Vec::new()));
        let requests_thread = Arc::clone(&requests);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop);
        let handler = Arc::new(handler);
        let handle = thread::spawn(move || {
            for incoming in listener.incoming() {
                if stop_thread.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(mut stream) = incoming else {
                    break;
                };
                if stop_thread.load(Ordering::Relaxed) {
                    break;
                }
                accepted_thread.fetch_add(1, Ordering::SeqCst);
                let handler = Arc::clone(&handler);
                let hits_conn = Arc::clone(&hits_thread);
                let requests_conn = Arc::clone(&requests_thread);
                thread::spawn(move || {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                    if let Some(req) = read_http_request(&mut stream) {
                        let attempt = hits_conn.fetch_add(1, Ordering::SeqCst) + 1;
                        requests_conn.lock().unwrap().push(req.clone());
                        handler(attempt, req, &mut stream);
                    }
                });
            }
        });
        Self {
            addr,
            accepted,
            hits,
            requests,
            stop,
            handle: Some(handle),
        }
    }

    pub fn start_with_body(
        handler: impl Fn(usize, ParsedRequest, Vec<u8>, &mut TcpStream) + Send + Sync + 'static,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let accepted = Arc::new(AtomicUsize::new(0));
        let accepted_thread = Arc::clone(&accepted);
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_thread = Arc::clone(&hits);
        let requests = Arc::new(Mutex::new(Vec::new()));
        let requests_thread = Arc::clone(&requests);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop);
        let handler = Arc::new(handler);
        let handle = thread::spawn(move || {
            for incoming in listener.incoming() {
                if stop_thread.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(mut stream) = incoming else {
                    break;
                };
                if stop_thread.load(Ordering::Relaxed) {
                    break;
                }
                accepted_thread.fetch_add(1, Ordering::SeqCst);
                let handler = Arc::clone(&handler);
                let hits_conn = Arc::clone(&hits_thread);
                let requests_conn = Arc::clone(&requests_thread);
                thread::spawn(move || {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                    if let Some((req, body)) = read_http_request_with_body(&mut stream) {
                        let attempt = hits_conn.fetch_add(1, Ordering::SeqCst) + 1;
                        requests_conn.lock().unwrap().push(req.clone());
                        handler(attempt, req, body, &mut stream);
                    }
                });
            }
        });
        Self {
            addr,
            accepted,
            hits,
            requests,
            stop,
            handle: Some(handle),
        }
    }

    pub fn http_url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }

    pub fn https_url(&self, path: &str) -> String {
        format!("https://{}{path}", self.addr)
    }
}

impl Drop for SseServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

pub fn content_type_header(value: &str) -> HeaderMap {
    let mut map = HeaderMap::new();
    map.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(value).expect("valid content-type"),
    );
    map
}

/// Polls `fut` until `condition` becomes true or `fut` resolves first.
pub fn poll_until_condition_or_ready<F: Future + ?Sized>(
    mut fut: Pin<&mut F>,
    mut condition: impl FnMut() -> bool,
    timeout: Duration,
    label: &str,
) -> Result<(), F::Output> {
    struct ThreadWaker(thread::Thread);

    impl std::task::Wake for ThreadWaker {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }

        fn wake_by_ref(self: &Arc<Self>) {
            self.0.unpark();
        }
    }

    let waker = Waker::from(Arc::new(ThreadWaker(thread::current())));
    let mut cx = Context::from_waker(&waker);
    let deadline = Instant::now() + timeout;
    loop {
        if let Poll::Ready(output) = fut.as_mut().poll(&mut cx) {
            return Err(output);
        }
        if condition() {
            return Ok(());
        }
        assert!(
            Instant::now() < deadline,
            "{label}: timed out waiting for condition"
        );
        thread::park_timeout(Duration::from_millis(10));
    }
}

/// Polls `fut` until `expected_sleep` is active on `clock`, or returns `Err(output)` if
/// `fut` resolves first.
pub fn poll_for_sleep_or_ready<F: Future + ?Sized>(
    fut: Pin<&mut F>,
    clock: &SseManualClock,
    expected_sleep: Duration,
    timeout: Duration,
) -> Result<(), F::Output> {
    let label = format!("sleep {expected_sleep:?}");
    poll_until_condition_or_ready(
        fut,
        || clock.active_sleeps().contains(&expected_sleep),
        timeout,
        &label,
    )
}
