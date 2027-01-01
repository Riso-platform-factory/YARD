use super::{
    HttpClient, OpenDeadline, Url, WebSocketError, WebSocketOptions,
    lifetime::{StreamLifetime, run_open},
};
use futures::{
    Sink, Stream,
    channel::oneshot,
    future::{BoxFuture, Either, FutureExt, Shared, select},
    task::AtomicWaker,
};
use std::{
    collections::{VecDeque, hash_map::RandomState},
    fmt,
    future::{Future, poll_fn},
    hash::BuildHasher as _,
    mem,
    pin::Pin,
    sync::{Arc, Mutex, Weak},
    task::{Context, Poll},
    time::{Duration, Instant},
};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{
        Bytes, Error as FrameError, Message,
        error::ProtocolError,
        protocol::{CloseFrame, Role, WebSocketConfig, frame::coding::CloseCode},
    },
};
use tracing::{Instrument as _, Span, instrument::WithSubscriber as _};

mod wire;
use wire::SocketActivity;

const MAX_QUEUE_MESSAGES: usize = 16;
const STALL_TIMEOUT: Duration = Duration::from_secs(10);
const IDLE_TIMEOUT: Duration = Duration::from_secs(30);
const PONG_TIMEOUT: Duration = Duration::from_secs(10);
const CLOSE_TIMEOUT: Duration = Duration::from_secs(2);

#[doc(hidden)]
pub trait WebSocketClock: Send + Sync {
    fn now(&self) -> Instant {
        Instant::now()
    }

    /// Starts a timer when called, even if the returned future has yet to be polled.
    fn sleep(&self, duration: Duration) -> Pin<Box<dyn Future<Output = ()> + Send>>;
}

pub(super) struct RuntimeClock;

impl WebSocketClock for RuntimeClock {
    fn now(&self) -> Instant {
        let _runtime = reqwest_client::runtime().enter();
        tokio::time::Instant::now().into_std()
    }

    fn sleep(&self, duration: Duration) -> BoxFuture<'static, ()> {
        let _runtime = reqwest_client::runtime().enter();
        Box::pin(tokio::time::sleep(duration))
    }
}

#[derive(PartialEq, Eq)]
pub enum WebSocketMessage {
    Text(String),
    Binary(Vec<u8>),
    Closed { code: Option<u16>, reason: String },
}

impl fmt::Debug for WebSocketMessage {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = match self {
            Self::Text(_) => "Text",
            Self::Binary(_) => "Binary",
            Self::Closed { .. } => "Closed",
        };
        formatter
            .debug_struct(kind)
            .field("size", &self.len())
            .finish()
    }
}

impl WebSocketMessage {
    fn len(&self) -> usize {
        match self {
            Self::Text(text) => text.len(),
            Self::Binary(bytes) => bytes.len(),
            Self::Closed { reason, .. } => reason.len(),
        }
    }
}

/// Owns a WebSocket. Dropping it cancels the driver, even if other futures are still alive.
pub struct WebSocketConnection {
    subprotocol: Option<String>,
    receiver: Option<WebSocketReceiver>,
    shared: Arc<ConnectionState>,
    clock: Arc<dyn WebSocketClock>,
    completion: Shared<oneshot::Receiver<Result<(), WebSocketError>>>,
}

impl WebSocketConnection {
    pub fn subprotocol(&self) -> Option<&str> {
        self.subprotocol.as_deref()
    }

    /// Returns the sole receiver on the first call.
    pub fn take_receiver(&mut self) -> Option<WebSocketReceiver> {
        self.receiver.take()
    }

    /// Enqueues a text message when polled and waits for the socket write to complete.
    pub fn send_text(
        &self,
        text: impl Into<String>,
    ) -> impl Future<Output = Result<(), WebSocketError>> + Send + 'static {
        self.send(Message::Text(text.into().into()))
    }

    /// Enqueues a binary message when polled and waits for the socket write to complete.
    pub fn send_binary(
        &self,
        bytes: impl Into<Vec<u8>>,
    ) -> impl Future<Output = Result<(), WebSocketError>> + Send + 'static {
        self.send(Message::Binary(bytes.into().into()))
    }

    fn send(
        &self,
        message: Message,
    ) -> impl Future<Output = Result<(), WebSocketError>> + Send + 'static {
        let shared = self.shared.clone();
        async move {
            let size = message.len();
            let result = {
                let mut state = shared.state.lock().unwrap();
                if state.finished || state.closing || state.cancelled {
                    Err(WebSocketError::Closed)
                } else if size > shared.max_message_bytes {
                    Err(WebSocketError::MessageTooLarge)
                } else if state.sending == MAX_QUEUE_MESSAGES
                    || state.send_bytes + size > shared.max_queue_bytes()
                {
                    Err(WebSocketError::QueueFull)
                } else {
                    let (done, wait) = oneshot::channel();
                    state.sending += 1;
                    state.send_bytes += size;
                    state.outbound.push_back(Outbound {
                        message,
                        completion: SendCompletion { size, done },
                    });
                    Ok(wait)
                }
            };
            let wait = match result {
                Ok(wait) => wait,
                Err(error) => return Err(shared.refuse(error)),
            };
            shared.driver.wake();
            wait.await.unwrap_or(Err(WebSocketError::Closed))
        }
    }

    /// Starts the close deadline now. Polling requests the handshake and waits for it to end.
    pub fn close(
        &self,
        code: u16,
        reason: impl Into<String>,
    ) -> impl Future<Output = Result<(), WebSocketError>> + Send + 'static {
        let deadline = self.clock.sleep(CLOSE_TIMEOUT);
        let shared = self.shared.clone();
        let completion = self.completion.clone();
        let reason = reason.into();
        let code = CloseCode::from(code);
        let request = if !code.is_allowed() {
            Err(WebSocketError::InvalidCloseCode)
        } else if reason.len() > 123 {
            Err(WebSocketError::CloseReasonTooLong)
        } else {
            Ok(CloseRequest {
                frame: CloseFrame {
                    code,
                    reason: reason.into(),
                },
                deadline,
            })
        };
        async move {
            let request = request.map_err(|error| shared.refuse(error))?;

            {
                let mut state = shared.state.lock().unwrap();
                if !state.closing && !state.finished && !state.cancelled {
                    state.closing = true;
                    state.close = Some(request);
                }
            }
            shared.driver.wake();
            completion.await.unwrap_or(Err(WebSocketError::Closed))
        }
    }
}

impl Drop for WebSocketConnection {
    fn drop(&mut self) {
        self.shared.state.lock().unwrap().cancelled = true;
        self.shared.driver.wake();
    }
}

/// Delivers queued messages in order, followed by a peer close or a terminal error when present.
pub struct WebSocketReceiver {
    shared: Arc<ConnectionState>,
}

impl WebSocketReceiver {
    pub async fn recv(&mut self) -> Option<Result<WebSocketMessage, WebSocketError>> {
        poll_fn(|cx| {
            self.shared.reader.register(cx.waker());
            let mut state = self.shared.state.lock().unwrap();
            if let Some(message) = state.inbound.pop_front() {
                state.recv_bytes -= message.len();
                state.read_count = state.read_count.wrapping_add(1);
                drop(state);
                self.shared.driver.wake();
                Poll::Ready(Some(Ok(message)))
            } else if state.finished {
                Poll::Ready(state.terminal.take())
            } else {
                Poll::Pending
            }
        })
        .await
    }
}

#[derive(Default)]
struct Queues {
    outbound: VecDeque<Outbound>,
    // Counts include the message being flushed.
    sending: usize,
    send_bytes: usize,
    inbound: VecDeque<WebSocketMessage>,
    recv_bytes: usize,
    read_count: u64,
    closing: bool,
    close: Option<CloseRequest>,
    cancelled: bool,
    finished: bool,
    terminal: Option<Result<WebSocketMessage, WebSocketError>>,
}

struct CloseRequest {
    frame: CloseFrame,
    deadline: Timer,
}

struct Outbound {
    message: Message,
    completion: SendCompletion,
}

#[derive(Default)]
struct ConnectionState {
    max_message_bytes: usize,
    state: Mutex<Queues>,
    driver: AtomicWaker,
    reader: AtomicWaker,
    // A weak reference keeps completed spans out of the owner's handles.
    span: Weak<Span>,
}

impl ConnectionState {
    fn max_queue_bytes(&self) -> usize {
        2 * self.max_message_bytes
    }

    fn refuse(&self, error: WebSocketError) -> WebSocketError {
        if let Some(span) = self.span.upgrade() {
            span.in_scope(|| {
                tracing::info!(reason = error.reason(), "WebSocket operation refused")
            });
        }
        error
    }
}

pub(super) struct ConnectionSpan(Option<Span>);

impl ConnectionSpan {
    pub(super) fn new(client: &HttpClient, url: &Result<Url, WebSocketError>) -> Self {
        Self(Some(tracing::info_span!(
            "websocket-connection",
            caller = %client.caller(),
            host = url.as_ref().ok().and_then(Url::host_str).unwrap_or(""),
        )))
    }

    pub(super) fn as_span(&self) -> &Span {
        self.0.as_ref().unwrap()
    }

    pub(super) fn finish_open_error(&mut self, error: WebSocketError) {
        let span = self.take();
        span.in_scope(|| {
            let result = if error.is_transport_failure() {
                log::warn!("{}", error.reason());
                "failed"
            } else if error == WebSocketError::Unavailable {
                log::warn!("{}", error.reason());
                "refused"
            } else {
                tracing::info!(reason = error.reason(), "WebSocket open refused");
                "refused"
            };
            tracing::debug!(result, "WebSocket connection ended");
        });
    }

    pub(super) fn take(&mut self) -> Span {
        self.0.take().unwrap()
    }
}

impl Drop for ConnectionSpan {
    fn drop(&mut self) {
        if let Some(span) = self.0.take() {
            span.in_scope(|| tracing::debug!(result = "cancelled", "WebSocket connection ended"));
        }
    }
}

impl HttpClient {
    /// Opens one WebSocket over the shared HTTP client's validated upgrade.
    pub async fn connect_websocket(
        &self,
        options: WebSocketOptions,
    ) -> Result<WebSocketConnection, WebSocketError> {
        let deadline = OpenDeadline::new(&options);
        let url = options.parse_url();
        let lifetime = self.stream_lifetime();
        let span = ConnectionSpan::new(self, &url);
        let lifetime = lifetime.map_err(|()| WebSocketError::Cancelled)?;
        let scoped = lifetime.is_scoped();
        let client = self.clone();
        run_open(scoped, async move {
            let mut span = span;
            let max_message_bytes = options.max_message_bytes;
            let upgrade = match select(
                std::pin::pin!(lifetime.cancelled()),
                std::pin::pin!(client.open_websocket(options, url, &deadline, &mut span)),
            )
            .await
            {
                Either::Left(_) => return Err(WebSocketError::Cancelled),
                Either::Right((result, _)) => result?,
            };
            Ok(start_driver(
                upgrade.stream,
                upgrade.subprotocol,
                max_message_bytes,
                deadline.clock,
                span.take(),
                lifetime,
            ))
        })
        .await
    }

    /// Starts the production framing driver with a pre-upgraded transport.
    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub async fn connect_websocket_with_stream_for_test(
        &self,
        options: WebSocketOptions,
        stream: impl AsyncRead + AsyncWrite + Unpin + Send + 'static,
        subprotocol: Option<String>,
        clock: Arc<dyn WebSocketClock>,
    ) -> Result<WebSocketConnection, WebSocketError> {
        let url = options.parse_url();
        let lifetime = self.stream_lifetime();
        let mut span = ConnectionSpan::new(self, &url);
        let lifetime = lifetime.map_err(|()| WebSocketError::Cancelled)?;
        if self.stream_context().is_none() {
            span.finish_open_error(WebSocketError::Unavailable);
            return Err(WebSocketError::Unavailable);
        }
        if let Err(error) = url.and_then(|url| options.validate_upgrade(url)) {
            span.finish_open_error(error);
            return Err(error);
        }
        Ok(start_driver(
            stream,
            subprotocol,
            options.max_message_bytes,
            clock,
            span.take(),
            lifetime,
        ))
    }
}

fn start_driver(
    transport: impl AsyncRead + AsyncWrite + Unpin + Send + 'static,
    subprotocol: Option<String>,
    max_message_bytes: usize,
    clock: Arc<dyn WebSocketClock>,
    span: Span,
    lifetime: StreamLifetime,
) -> WebSocketConnection {
    let span = Arc::new(span);
    let shared = Arc::new(ConnectionState {
        max_message_bytes,
        span: Arc::downgrade(&span),
        ..ConnectionState::default()
    });
    let (done, completion) = oneshot::channel();
    let connection = WebSocketConnection {
        subprotocol,
        receiver: Some(WebSocketReceiver {
            shared: shared.clone(),
        }),
        shared: shared.clone(),
        clock: clock.clone(),
        completion: completion.shared(),
    };

    let driver_span = span.as_ref().clone();
    reqwest_client::runtime().spawn(
        async move {
            async {
                let config = WebSocketConfig::default()
                    .max_message_size(Some(max_message_bytes))
                    .max_frame_size(Some(max_message_bytes))
                    .write_buffer_size(0)
                    // Even a one-byte limit must fit a masked frame and control replies.
                    .max_write_buffer_size(shared.max_queue_bytes().max(2 * (125 + 6)));
                let socket = WebSocketStream::from_raw_socket(
                    SocketActivity::new(transport, max_message_bytes),
                    Role::Client,
                    Some(config),
                )
                .await;
                let mut driver = Driver {
                    socket,
                    shared,
                    idle: clock.sleep(IDLE_TIMEOUT),
                    clock,
                    ping: None,
                    write: None,
                    reader_timeout: None,
                    read_count: 0,
                    close: None,
                };
                let end = match select(
                    std::pin::pin!(lifetime.cancelled()),
                    poll_fn(|cx| driver.poll(cx)),
                )
                .await
                {
                    Either::Left(_) => End::Cancelled,
                    Either::Right((end, _)) => end,
                };
                driver.finish(end, done);
                drop(span);
            }
            .instrument(driver_span)
            .await;
            drop(lifetime);
        }
        .with_current_subscriber(),
    );
    connection
}

type Timer = BoxFuture<'static, ()>;

struct Driver<S> {
    socket: WebSocketStream<SocketActivity<S>>,
    shared: Arc<ConnectionState>,
    clock: Arc<dyn WebSocketClock>,
    idle: Timer,
    ping: Option<Ping>,
    write: Option<Write>,
    reader_timeout: Option<Timer>,
    read_count: u64,
    close: Option<Closing>,
}

struct Ping {
    payload: Bytes,
    deadline: Option<Timer>,
}

struct Write {
    send: Option<SendCompletion>,
    deadline: Timer,
}

struct SendCompletion {
    size: usize,
    done: oneshot::Sender<Result<(), WebSocketError>>,
}

struct Closing {
    owner_code: Option<u16>,
    to_send: Option<CloseFrame>,
    peer: Option<WebSocketMessage>,
    deadline: Timer,
}

enum End {
    Closed,
    PeerClosed,
    Failed(WebSocketError),
    Cancelled,
}

fn frame_error(error: FrameError) -> WebSocketError {
    match error {
        FrameError::Capacity(_) => WebSocketError::MessageTooLarge,
        FrameError::Protocol(ProtocolError::ResetWithoutClosingHandshake) => {
            WebSocketError::Transport
        }
        FrameError::Protocol(_) | FrameError::Utf8(_) => WebSocketError::Protocol,
        FrameError::Io(error) => error
            .get_ref()
            .and_then(|source| source.downcast_ref::<WebSocketError>())
            .copied()
            .unwrap_or(WebSocketError::Transport),
        _ => WebSocketError::Transport,
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> Driver<S> {
    fn poll(&mut self, cx: &mut Context<'_>) -> Poll<End> {
        self.shared.driver.register(cx.waker());

        // Yield regularly even when the peer and both queues are continuously ready.
        for _ in 0..32 {
            match self.step(cx) {
                Ok(Poll::Ready(Some(end))) => return Poll::Ready(end),
                Ok(Poll::Ready(None)) => {}
                Ok(Poll::Pending) => return Poll::Pending,
                Err(error) => return Poll::Ready(End::Failed(error)),
            }
        }
        cx.waker().wake_by_ref();
        Poll::Pending
    }

    // Ready without an end means work progressed. Pending means every active I/O and timer
    // registered its waker, and the queues registered the driver's waker in poll().
    fn step(&mut self, cx: &mut Context<'_>) -> Result<Poll<Option<End>>, WebSocketError> {
        let (cancelled, close) = {
            let mut state = self.shared.state.lock().unwrap();
            (state.cancelled, state.close.take())
        };
        if cancelled {
            return Ok(Poll::Ready(Some(End::Cancelled)));
        }
        if let Some(CloseRequest { frame, deadline }) = close {
            self.close = Some(Closing {
                owner_code: Some(frame.code.into()),
                to_send: Some(frame),
                peer: None,
                deadline,
            });
            self.ping = None;
        }

        if let Some(close) = &mut self.close {
            if close.deadline.as_mut().poll(cx).is_ready() {
                return Ok(Poll::Ready(Some(if close.owner_code.is_some() {
                    End::Closed
                } else {
                    End::Failed(WebSocketError::Timeout)
                })));
            }
        } else if self
            .ping
            .as_mut()
            .and_then(|ping| ping.deadline.as_mut())
            .is_some_and(|deadline| deadline.as_mut().poll(cx).is_ready())
        {
            return Err(WebSocketError::Timeout);
        }

        let mut progressed = self.poll_write(cx)?;
        if let Some(close) = &mut self.close
            && self.write.is_none()
        {
            if close.peer.is_some() {
                return Ok(Poll::Ready(Some(if close.owner_code.is_some() {
                    End::Closed
                } else {
                    End::PeerClosed
                })));
            }
            if let Some(frame) = close.to_send.take() {
                self.start_write(Message::Close(Some(frame)), None)?;
                progressed = true;
            }
        }

        let got_peer_close = self
            .close
            .as_ref()
            .is_some_and(|close| close.peer.is_some());
        self.refresh_receive_capacity();
        if !got_peer_close && !self.socket.get_ref().read_blocked() {
            let incoming = Pin::new(&mut self.socket).poll_next(cx);
            let transport = self.socket.get_mut();
            progressed |= mem::take(&mut transport.frame_received);
            if self.close.is_none() && mem::take(&mut transport.read_progress) {
                self.idle = self.clock.sleep(IDLE_TIMEOUT);
            }
            if let Poll::Ready(incoming) = incoming {
                let message = incoming
                    .ok_or(WebSocketError::Transport)?
                    .map_err(frame_error)?;
                self.receive(message);
                progressed = true;
            }
        }
        self.poll_reader_timeout(cx)?;

        if self.close.is_none() {
            let ping_due = self.ping.is_none() && self.idle.as_mut().poll(cx).is_ready();
            if self.write.is_none() {
                if ping_due {
                    let token = RandomState::new().hash_one(self.clock.now()).to_be_bytes();
                    // The matching pong must also fit the incoming frame limit.
                    let payload = Bytes::copy_from_slice(
                        &token[..token.len().min(self.shared.max_message_bytes)],
                    );
                    self.ping = Some(Ping {
                        payload: payload.clone(),
                        deadline: None,
                    });
                    self.start_write(Message::Ping(payload), None)?;
                    progressed = true;
                } else if let Some(send) = self.next_send() {
                    self.start_write(send.message, Some(send.completion))?;
                    progressed = true;
                }
            }
        }

        Ok(if progressed {
            Poll::Ready(None)
        } else {
            Poll::Pending
        })
    }

    fn next_send(&self) -> Option<Outbound> {
        let mut state = self.shared.state.lock().unwrap();
        if state.closing || state.cancelled {
            None
        } else {
            state.outbound.pop_front()
        }
    }

    fn start_write(
        &mut self,
        message: Message,
        send: Option<SendCompletion>,
    ) -> Result<(), WebSocketError> {
        self.write = Some(Write {
            send,
            deadline: self.clock.sleep(STALL_TIMEOUT),
        });
        // A previous write always finished flushing before the driver starts another.
        Pin::new(&mut self.socket)
            .start_send(message)
            .map_err(frame_error)?;
        Ok(())
    }

    fn flush_reply(&mut self) {
        // Tungstenite queues a matching Pong or Close as part of reading the request.
        if self.write.is_none() {
            self.write = Some(Write {
                send: None,
                deadline: self.clock.sleep(STALL_TIMEOUT),
            });
        }
    }

    fn poll_write(&mut self, cx: &mut Context<'_>) -> Result<bool, WebSocketError> {
        let Some(write) = &mut self.write else {
            return Ok(false);
        };
        let transport = self.socket.get_mut();
        if mem::take(&mut transport.write_progress) {
            write.deadline = self.clock.sleep(STALL_TIMEOUT);
        }
        if self.close.is_none() && write.deadline.as_mut().poll(cx).is_ready() {
            return Err(WebSocketError::Timeout);
        }
        let result = Pin::new(&mut self.socket).poll_flush(cx);
        let ping_written = mem::take(&mut self.socket.get_mut().ping_written);
        if ping_written && let Some(ping) = &mut self.ping {
            ping.deadline = Some(self.clock.sleep(PONG_TIMEOUT));
        }
        match result {
            Poll::Ready(result) => result.map_err(frame_error)?,
            Poll::Pending => {
                if mem::take(&mut self.socket.get_mut().write_progress) {
                    write.deadline = self.clock.sleep(STALL_TIMEOUT);
                    let _deadline_ready = write.deadline.as_mut().poll(cx);
                }
                return Ok(ping_written);
            }
        }

        let write = self.write.take().unwrap();
        if let Some(SendCompletion { size, done }) = write.send {
            let mut state = self.shared.state.lock().unwrap();
            state.sending -= 1;
            state.send_bytes -= size;
            drop(state);
            // Fails only when the caller stopped waiting for send completion.
            done.send(Ok(())).ok();
        }
        Ok(true)
    }

    fn refresh_receive_capacity(&mut self) -> u64 {
        let state = self.shared.state.lock().unwrap();
        let capacity = (state.inbound.len() < MAX_QUEUE_MESSAGES)
            .then_some(self.shared.max_queue_bytes() - state.recv_bytes);
        self.socket.get_mut().receive_capacity = capacity;
        state.read_count
    }

    fn poll_reader_timeout(&mut self, cx: &mut Context<'_>) -> Result<(), WebSocketError> {
        let read_count = self.refresh_receive_capacity();
        if self.read_count != read_count {
            self.read_count = read_count;
            self.reader_timeout = None;
        }
        if self.socket.get_ref().read_blocked() && self.close.is_none() {
            let timeout = self
                .reader_timeout
                .get_or_insert_with(|| self.clock.sleep(STALL_TIMEOUT));
            if timeout.as_mut().poll(cx).is_ready() {
                return Err(WebSocketError::Timeout);
            }
        } else {
            self.reader_timeout = None;
        }
        Ok(())
    }

    fn enqueue_received(&self, message: WebSocketMessage) {
        let mut state = self.shared.state.lock().unwrap();
        state.recv_bytes += message.len();
        state.inbound.push_back(message);
        drop(state);
        self.shared.reader.wake();
    }

    fn receive(&mut self, message: Message) {
        match message {
            Message::Text(text) if self.close.is_none() => {
                self.enqueue_received(WebSocketMessage::Text(text.to_string()));
            }
            Message::Binary(bytes) if self.close.is_none() => {
                self.enqueue_received(WebSocketMessage::Binary(bytes.into()));
            }
            Message::Ping(_)
                if self
                    .close
                    .as_ref()
                    .is_none_or(|close| close.to_send.is_some()) =>
            {
                self.flush_reply();
            }
            Message::Pong(bytes)
                if self
                    .ping
                    .as_ref()
                    .is_some_and(|ping| ping.deadline.is_some() && bytes == ping.payload) =>
            {
                self.ping = None;
                self.idle = self.clock.sleep(IDLE_TIMEOUT);
            }
            Message::Close(frame) => self.receive_close(frame),
            _ => {}
        }
    }

    fn receive_close(&mut self, frame: Option<CloseFrame>) {
        let (code, reason) = frame.map_or((None, String::new()), |frame| {
            (Some(frame.code.into()), frame.reason.to_string())
        });
        let peer = Some(WebSocketMessage::Closed { code, reason });
        let owner_close = {
            let mut state = self.shared.state.lock().unwrap();
            state.closing = true;
            state.close.take()
        };
        if let Some(close) = &mut self.close {
            close.peer = peer;
            if close.to_send.take().is_some() {
                self.flush_reply();
            }
        } else {
            let (owner_code, deadline) = owner_close.map_or_else(
                || (None, self.clock.sleep(CLOSE_TIMEOUT)),
                |request| (Some(request.frame.code.into()), request.deadline),
            );
            self.close = Some(Closing {
                owner_code,
                to_send: None,
                peer,
                deadline,
            });
            self.flush_reply();
        }
    }

    fn finish(self, end: End, done: oneshot::Sender<Result<(), WebSocketError>>) {
        let Self {
            socket,
            shared,
            close,
            write,
            ..
        } = self;
        drop(socket);

        let (peer, close_code) = close
            .map(|close| {
                let peer_code = match &close.peer {
                    Some(WebSocketMessage::Closed { code, .. }) => *code,
                    _ => None,
                };
                (close.peer, peer_code.or(close.owner_code))
            })
            .unwrap_or_default();
        let (result, completion, terminal) = match end {
            End::Closed => ("closed", Ok(()), None),
            End::PeerClosed => ("peer-closed", Ok(()), None),
            End::Failed(error) => {
                log::warn!("{}", error.reason());
                ("failed", Err(error), Some(Err(error)))
            }
            End::Cancelled => ("cancelled", Err(WebSocketError::Cancelled), None),
        };
        if let Some(code) = close_code {
            tracing::debug!(result, close_code = code, "WebSocket connection ended");
        } else {
            tracing::debug!(result, "WebSocket connection ended");
        }

        let outbound = {
            let mut state = shared.state.lock().unwrap();
            state.finished = true;
            state.terminal = peer.map(Ok).or(terminal);
            mem::take(&mut state.outbound)
        };
        let send_error = Err(completion.err().unwrap_or(WebSocketError::Closed));
        if let Some(SendCompletion { done, .. }) = write.and_then(|write| write.send) {
            // Fails only when the caller stopped waiting for send completion.
            done.send(send_error).ok();
        }
        for send in outbound {
            // Fails only when the caller stopped waiting for send completion.
            send.completion.done.send(send_error).ok();
        }
        shared.reader.wake();
        // Fails only when the caller stopped waiting for driver exit.
        done.send(completion).ok();
    }
}
