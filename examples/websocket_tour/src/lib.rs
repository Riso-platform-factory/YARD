//! Live loopback cases for the shared HTTP client's WebSocket and SSE streams.
#![cfg(feature = "dev")]

use futures::{FutureExt as _, SinkExt as _, StreamExt as _, channel::mpsc, future::Either};
use gpui::{
    App, AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, Styled as _, Task, Window, div,
};
use std::{io, net::SocketAddr, time::Duration};
use tokio::{
    io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader},
    net::{TcpListener, TcpStream},
    task::{JoinHandle, JoinSet},
};
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{Message, handshake::derive_accept_key, protocol::Role},
};
use tracing::Instrument as _;
use yard_shell::{
    Extension,
    yard_http::{
        EventStreamOptions, HttpClient, LoopbackCapability, NetworkSettings, WebSocketConnection,
        WebSocketMessage, WebSocketOptions,
        http_client::{AsyncBody, HttpClient as _, HttpRequestExt as _, RedirectPolicy, Request},
    },
};
use yard_ui::{
    ActionRow, Button, Card, CardScroll, Headline, HeadlineSize, Label, SectionHeader, Space,
    StatusLine, v_flex,
};

const VARIABLE: &str = "WEBSOCKET_TOUR";
const QUESTION: &str = "How do events arrive?";
const DEFAULT_EVENT_BYTES: usize = 256 * 1024;

pub fn init(cx: &mut App, extension: &Extension) {
    let owner = extension.clone();
    crate::tour_page::register_with(
        cx,
        extension,
        "websocket_tour",
        "WebSocket",
        "WEBSOCKET_TOUR",
        &["echo", "events", "post", "limits", "disconnect"],
        move |_selected_case, _window, cx| {
            let extension = &owner;

            let value = std::ffi::OsString::from(_selected_case);
            let _span = tracing::info_span!("websocket-tour-init").entered();
            let case = match value.to_str() {
                Some("echo") => Case::Echo,
                Some("events") => Case::Events,
                Some("post") => Case::Post,
                Some("limits") => Case::Limits,
                Some("disconnect") => Case::Disconnect,
                _ => {
                    log::warn!("Unknown {VARIABLE} case");
                    return None;
                }
            };

            let owner = extension.clone();
            let (view, card): (gpui::AnyView, _) = {
                let card = cx.new(|_| Tour::new(owner.clone(), case));
                let view = cx
                    .new(|_| CardScroll::new(card.clone()).with_title(|_| "WebSocket".into()))
                    .into();
                (view, card)
            };

            tracing::debug!("placed the WebSocket tour card");
            Some(crate::tour_page::Content::holding_window(
                view,
                card,
                |tour, _| tour.stop(),
                |tour, window, cx| tour.resume(window, cx),
            ))
        },
    );
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Case {
    Echo,
    Events,
    Post,
    Limits,
    Disconnect,
}

#[derive(Clone, Copy)]
enum Action {
    Connect,
    SendText,
    SendBinary,
    Close,
    Subscribe,
    Ask,
    OversizedFrame,
    OversizedLine,
    ConnectBoth,
    StopServer,
    CloseCard,
}

impl Action {
    fn button(self) -> (&'static str, &'static str) {
        match self {
            Self::Connect => ("websocket-tour-connect", "Connect"),
            Self::SendText => ("websocket-tour-send-text", "Send text"),
            Self::SendBinary => ("websocket-tour-send-binary", "Send binary"),
            Self::Close => ("websocket-tour-close", "Close"),
            Self::Subscribe => ("websocket-tour-subscribe", "Subscribe"),
            Self::Ask => ("websocket-tour-ask", "Ask"),
            Self::OversizedFrame => ("websocket-tour-oversized-frame", "Send an oversized frame"),
            Self::OversizedLine => ("websocket-tour-oversized-line", "Send an oversized line"),
            Self::ConnectBoth => ("websocket-tour-connect-both", "Connect both"),
            Self::StopServer => ("websocket-tour-stop-server", "Stop the server"),
            Self::CloseCard => ("websocket-tour-close-card", "Close the card"),
        }
    }
}

struct Tour {
    owner: Extension,
    case: Case,
    server: Option<Server>,
    closed: bool,
    websocket: Option<WebSocketConnection>,
    websocket_task: Option<Task<()>>,
    events_task: Option<Task<()>>,
    action_task: Option<Task<()>>,
    events_open: bool,
    status: String,
    details: Vec<String>,
    resume_server: bool,
    websocket_path: Option<String>,
    events_path: Option<String>,
}

impl Tour {
    fn new(owner: Extension, case: Case) -> Self {
        let (server, status) = match Server::start() {
            Ok(server) => (Some(server), "Ready"),
            Err(_) => {
                log::warn!("Could not start the WebSocket tour loopback server");
                (None, "Could not start the loopback server")
            }
        };
        Self {
            owner,
            case,
            server,
            status: status.into(),
            closed: false,
            websocket: None,
            websocket_task: None,
            events_task: None,
            action_task: None,
            events_open: false,
            details: Vec::new(),
            resume_server: false,
            websocket_path: None,
            events_path: None,
        }
    }

    fn stop(&mut self) {
        self.resume_server = self.server.is_some();
        if self.websocket_task.is_none() {
            self.websocket_path = None;
        }
        if self.events_task.is_none() {
            self.events_path = None;
        } else if self.case == Case::Post {
            self.status = "Cancelled".into();
        }
        self.events_task = None;
        self.websocket_task = None;
        self.websocket = None;
        self.action_task = None;
        self.events_open = false;
        self.server = None;
    }

    fn resume(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.closed || !self.resume_server {
            return;
        }
        match Server::start() {
            Ok(server) => self.server = Some(server),
            Err(error) => {
                log::warn!("Could not restart the WebSocket tour server: {error}");
                return;
            }
        }
        if let Some(path) = self.websocket_path.clone() {
            self.connect_websocket(&path, window, cx);
        }
        if let Some(path) = self.events_path.clone() {
            self.subscribe(&path, window, cx);
        }
    }

    fn activate(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(reason) = self.unavailable_reason(action) {
            self.status = reason.into();
            cx.notify();
            return;
        }
        match action {
            Action::Connect => {
                self.details.clear();
                self.connect_websocket("/echo", window, cx);
            }
            Action::OversizedFrame => self.connect_websocket("/frame", window, cx),
            Action::Subscribe => {
                self.details.clear();
                self.subscribe("/events", window, cx);
            }
            Action::Ask => self.ask(window, cx),
            Action::OversizedLine => self.subscribe("/line", window, cx),
            Action::ConnectBoth => {
                self.connect_websocket("/echo", window, cx);
                self.subscribe("/disconnect", window, cx);
            }
            Action::StopServer => {
                self.server.take();
                self.status = "Server stopped".into();
            }
            Action::CloseCard => {
                self.events_task.take();
                self.websocket_task.take();
                self.websocket.take();
                self.action_task.take();
                self.server.take();
                self.closed = true;
            }
            Action::SendText | Action::SendBinary | Action::Close => {
                let Some(websocket) = &self.websocket else {
                    return;
                };
                let send = match action {
                    Action::SendText => websocket.send_text("A hello from the tour").boxed(),
                    Action::SendBinary => websocket.send_binary(vec![1, 2, 3, 4]).boxed(),
                    Action::Close => websocket.close(1000, "").boxed(),
                    _ => unreachable!(),
                };
                self.action_task = Some(cx.spawn(async move |view, cx| {
                    let result = send.await;
                    let _ = view.update(cx, |tour, cx| {
                        tour.action_task.take();
                        if let Err(error) = result {
                            tour.status = error.to_string();
                        }
                        cx.notify();
                    });
                }));
            }
        }
        cx.notify();
    }

    fn connect_websocket(&mut self, path: &str, window: &Window, cx: &mut Context<Self>) {
        self.websocket_path = Some(path.to_owned());
        let Some(server) = &self.server else { return };
        let options = WebSocketOptions::new(format!("ws://{}{path}", server.addr))
            .loopback(server.capability());
        let http = self.owner.http_client_for_window(window, cx);
        self.websocket_task = Some(cx.spawn(async move |view, cx| {
            match http.connect_websocket(options).await {
                Ok(mut websocket) => {
                    let mut receiver = websocket.take_receiver().expect("first receiver");
                    if view
                        .update(cx, |tour, cx| {
                            tour.websocket = Some(websocket);
                            tour.update_connected();
                            cx.notify();
                        })
                        .is_err()
                    {
                        return;
                    }
                    while let Some(message) = receiver.recv().await {
                        let terminal = match message {
                            Ok(WebSocketMessage::Text(text)) => view.update(cx, |tour, cx| {
                                tour.show_detail(text);
                                cx.notify();
                            }),
                            Ok(WebSocketMessage::Binary(bytes)) => view.update(cx, |tour, cx| {
                                tour.show_detail(format!("Binary reply: {} bytes", bytes.len()));
                                cx.notify();
                            }),
                            Ok(WebSocketMessage::Closed { code, .. }) => {
                                let _ = view.update(cx, |tour, cx| {
                                    tour.status = code.map_or_else(
                                        || "Closed".into(),
                                        |code| format!("Closed with code {code}"),
                                    );
                                    cx.notify();
                                });
                                break;
                            }
                            Err(error) => {
                                let _ = view.update(cx, |tour, cx| {
                                    tour.show_detail(error.to_string());
                                    cx.notify();
                                });
                                break;
                            }
                        };
                        if terminal.is_err() {
                            return;
                        }
                    }
                }
                Err(error) => {
                    let _ = view.update(cx, |tour, _| tour.show_detail(error.to_string()));
                }
            }
            let _ = view.update(cx, |tour, cx| {
                tour.websocket.take();
                tour.websocket_task.take();
                cx.notify();
            });
        }));
    }

    fn subscribe(&mut self, path: &str, window: &Window, cx: &mut Context<Self>) {
        self.events_path = Some(path.to_owned());
        let Some(server) = &self.server else { return };
        let mut options = EventStreamOptions::new(format!("http://{}{path}", server.addr))
            .loopback(server.capability());
        let (send_retry, retries) = mpsc::unbounded();
        let disconnect = self.case == Case::Disconnect;
        if disconnect {
            options = options
                .reconnect(true)
                .reconnect_limit(5)
                .on_reconnect(move |delay| {
                    // Fails only after the tour task drops the receiver.
                    send_retry.unbounded_send(delay).ok();
                });
        } else {
            options = options.reconnect(self.case == Case::Events);
        }
        let http = self.owner.http_client_for_window(window, cx);
        self.events_task = Some(cx.spawn(async move |view, cx| {
            let result = match http.open_event_stream(options).await {
                Ok(stream) => {
                    if view
                        .update(cx, |tour, cx| {
                            tour.events_open = true;
                            tour.update_connected();
                            cx.notify();
                        })
                        .is_err()
                    {
                        return;
                    }
                    let events = futures::stream::unfold(stream, |mut stream| async {
                        stream
                            .next()
                            .await
                            .map(|event| (Either::Left(event), stream))
                    });
                    let updates = futures::stream::select(events, retries.map(Either::Right));
                    let mut updates = std::pin::pin!(updates);
                    let mut result = Ok(());
                    while let Some(update) = updates.next().await {
                        let update = match update {
                            Either::Left(Ok(event)) => view.update(cx, |tour, cx| {
                                for line in event.data.lines() {
                                    tour.show_detail(line.to_owned());
                                }
                                cx.notify();
                            }),
                            Either::Left(Err(error)) => {
                                result = Err(error);
                                break;
                            }
                            Either::Right(delay) => view.update(cx, |tour, cx| {
                                tour.show_detail(format!("Retry in {} ms", delay.as_millis()));
                                cx.notify();
                            }),
                        };
                        if update.is_err() {
                            break;
                        }
                    }
                    result
                }
                Err(error) => Err(error),
            };
            let _ = view.update(cx, |tour, cx| {
                tour.events_open = false;
                tour.events_task.take();
                match result {
                    Ok(()) => tour.status = "Ended".into(),
                    Err(error) => tour.show_detail(error.to_string()),
                }
                cx.notify();
            });
        }));
    }

    fn ask(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(server) = &self.server else { return };
        let addr = server.capability().addr();
        let http = self.owner.http_client_for_window(window, cx);
        self.status = "Asking…".into();
        self.events_task = Some(cx.spawn(async move |view, cx| {
            let result: gpui::Result<String> = async {
                // An ordinary POST has no stream capability. Keep it on the bound loopback endpoint.
                let local = HttpClient::new(
                    "WebSocketTour/1",
                    &NetworkSettings {
                        no_proxy: Some(addr.ip().to_string()),
                        ..Default::default()
                    },
                )?
                .for_caller("websocket_tour");
                let request = Request::post(format!("http://{addr}/post"))
                    .follow_redirects(RedirectPolicy::NoFollow)
                    .header("content-type", "text/plain")
                    .body(AsyncBody::from(QUESTION))?;
                let response = local.send(request).await?;
                let mut stream = http.read_event_stream(response, DEFAULT_EVENT_BYTES)?;
                let mut answer = String::new();
                while let Some(event) = stream.next().await {
                    answer.push_str(&event?.data);
                    view.update(cx, |tour, cx| {
                        tour.status.clone_from(&answer);
                        cx.notify();
                    })?;
                }
                Ok(format!("{answer} Stream ended."))
            }
            .await;
            // Closing the card can release the view before the request finishes.
            view.update(cx, |tour, cx| {
                tour.events_task.take();
                tour.status = result.unwrap_or_else(|error| error.to_string());
                cx.notify();
            })
            .ok();
        }));
    }

    fn update_connected(&mut self) {
        if self.case != Case::Disconnect || self.events_open && self.websocket.is_some() {
            self.status = "Connected".into();
        }
    }

    fn show_detail(&mut self, detail: String) {
        const MAX_LINES: usize = 12;
        if self.details.len() == MAX_LINES {
            self.details.remove(0);
        }
        self.details.push(detail);
    }

    fn unavailable_reason(&self, action: Action) -> Option<&'static str> {
        match action {
            Action::CloseCard => None,
            _ if self.server.is_none() => Some("The loopback server is stopped"),
            Action::Connect | Action::OversizedFrame if self.websocket_task.is_some() => {
                Some("A WebSocket is already in use")
            }
            Action::SendText | Action::SendBinary | Action::Close if self.websocket.is_none() => {
                Some("Connect the WebSocket first")
            }
            Action::SendText | Action::SendBinary | Action::Close if self.action_task.is_some() => {
                Some("Wait for the current WebSocket action")
            }
            Action::Subscribe | Action::Ask | Action::OversizedLine
                if self.events_task.is_some() =>
            {
                Some("An event stream is already in use")
            }
            Action::ConnectBoth if self.websocket_task.is_some() || self.events_task.is_some() => {
                Some("Wait for both streams to connect")
            }
            Action::StopServer if !self.events_open || self.websocket.is_none() => {
                Some("Connect both streams first")
            }
            _ => None,
        }
    }
}

impl Render for Tour {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use Action::*;
        if self.closed {
            return div().into_any_element();
        }
        let (heading, actions): (&str, &[_]) = match self.case {
            Case::Echo => ("Echo", &[Connect, SendText, SendBinary, Close]),
            Case::Events => ("Server-sent events", &[Subscribe]),
            Case::Post => ("Events from a POST", &[Ask]),
            Case::Limits => ("Stream limits", &[OversizedFrame, OversizedLine]),
            Case::Disconnect => (
                "Disconnect and retry",
                &[ConnectBoth, StopServer, CloseCard],
            ),
        };
        let controls = actions.iter().map(|&action| {
            let (id, label) = action.button();
            let tour = cx.weak_entity();
            CardScroll::focus_target(
                div().debug_selector(move || id.into()).child(
                    Button::new(id, label)
                        .disabled(self.unavailable_reason(action).is_some())
                        .on_click(move |window, cx| {
                            let _ = tour.update(cx, |tour, cx| tour.activate(action, window, cx));
                        }),
                ),
            )
        });
        Card::new()
            .id("websocket-tour-card")
            .debug_selector(|| "websocket-tour-card".into())
            .flex_none()
            .child(
                div()
                    .debug_selector(|| "websocket-tour-title".into())
                    .child(Headline::new("WebSocket").size(HeadlineSize::Small)),
            )
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "websocket-tour-group-0".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new(heading)
                            .debug_selector("websocket-tour-group-0-heading"),
                    )
                    .child(ActionRow::new().children(controls))
                    .child(
                        div()
                            .debug_selector(|| "websocket-tour-group-0-status".into())
                            .child(StatusLine::new(self.status.clone())),
                    )
                    .children(self.details.iter().cloned().map(Label::new)),
            ))
            .into_any_element()
    }
}

struct Server {
    addr: SocketAddr,
    task: JoinHandle<()>,
}

impl Server {
    fn start() -> io::Result<Self> {
        let socket = std::net::TcpListener::bind(("127.0.0.1", 0))?;
        let addr = socket.local_addr()?;
        socket.set_nonblocking(true)?;
        let runtime = reqwest_client::runtime();
        let _runtime = runtime.enter();
        let listener = TcpListener::from_std(socket)?;
        let task = runtime.spawn(
            async move {
                let mut peers = JoinSet::new();
                loop {
                    let accepted = if peers.is_empty() {
                        listener.accept().await
                    } else {
                        let accept = std::pin::pin!(listener.accept());
                        let finished = std::pin::pin!(peers.join_next());
                        match futures::future::select(accept, finished).await {
                            Either::Left((accepted, _)) => accepted,
                            Either::Right(_) => continue,
                        }
                    };
                    match accepted {
                        Ok((peer, _)) => {
                            peers.spawn(serve(peer));
                        }
                        Err(_) => {
                            log::warn!("The WebSocket tour loopback listener stopped");
                            break;
                        }
                    }
                }
            }
            .instrument(tracing::info_span!("websocket-tour-server")),
        );
        Ok(Self { addr, task })
    }

    fn capability(&self) -> LoopbackCapability {
        LoopbackCapability::new(self.addr).expect("the server listens on a loopback port")
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn serve(mut peer: TcpStream) -> io::Result<()> {
    let mut request = String::new();
    let mut reader = BufReader::new(&mut peer).take(16 * 1024);
    loop {
        let start = request.len();
        if reader.read_line(&mut request).await? == 0 {
            return Ok(());
        }
        if &request[start..] == "\r\n" {
            break;
        }
    }
    let mut lines = request.lines();
    let target = lines.next().and_then(|line| line.split_whitespace().nth(1));
    let headers = lines
        .filter_map(|line| line.split_once(':'))
        .collect::<Vec<_>>();
    let header = |name: &str| {
        headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.trim())
    };
    match target {
        Some("/echo" | "/frame") => {
            if let Some(key) = header("Sec-WebSocket-Key") {
                let accept = derive_accept_key(key.as_bytes());
                peer.write_all(format!(
                    "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
                ).as_bytes()).await?;
                let mut socket = WebSocketStream::from_raw_socket(peer, Role::Server, None).await;
                if target == Some("/frame") {
                    let _ = socket
                        .send(Message::Binary(vec![0; 1024 * 1024 + 1].into()))
                        .await;
                } else {
                    while let Some(Ok(message)) = socket.next().await {
                        let echo = match message {
                            Message::Close(_) => {
                                let _ = socket.flush().await;
                                break;
                            }
                            Message::Text(_) | Message::Binary(_) => socket.send(message).await,
                            _ => continue,
                        };
                        if echo.is_err() {
                            break;
                        }
                    }
                }
            }
        }
        Some("/events") if header("Last-Event-ID") == Some("tour-second") => {
            peer.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")
                .await?;
        }
        Some("/events") => {
            sse_headers(&mut peer).await?;
            peer.write_all(
                b": A comment\nretry: 250\nid: tour-first\ndata: First event, line one\ndata: First event, line two\n\nid: tour-second\ndata: Second event\n\n",
            ).await?;
        }
        Some("/post") if request.starts_with("POST ") => {
            let mut body = [0; QUESTION.len()];
            reader.read_exact(&mut body).await?;
            if body != QUESTION.as_bytes() {
                return Ok(());
            }
            sse_headers(&mut peer).await?;
            for (index, part) in ["Events arrive", " one at", " a time."].iter().enumerate() {
                if index > 0 {
                    tokio::time::sleep(Duration::from_millis(300)).await;
                }
                peer.write_all(format!("data: {part}\n\n").as_bytes())
                    .await?;
            }
        }
        Some("/line") => {
            sse_headers(&mut peer).await?;
            peer.write_all(&vec![b'a'; DEFAULT_EVENT_BYTES + 16 + 1])
                .await?;
        }
        Some("/disconnect") => {
            sse_headers(&mut peer).await?;
            peer.write_all(b"retry: 400\n: Connected to the loopback server\n\n")
                .await?;
            let _ = peer.read(&mut [0]).await;
        }
        _ => {
            peer.write_all(
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            )
            .await?;
        }
    }
    Ok(())
}

async fn sse_headers(peer: &mut TcpStream) -> io::Result<()> {
    peer.write_all(
        b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
    )
    .await
}

#[path = "../../tour_page.rs"]
mod tour_page;
