use super::LANDSCAPE;
use gpui::App;
use std::{
    cell::Cell,
    io::{self, Read, Write},
    net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream},
    sync::{Arc, Mutex, Weak},
    thread,
    time::{Duration, Instant},
};
use tracing::Instrument;
use yard_shell::{
    Extension,
    yard_http::{
        HttpClient, NetworkSettings,
        http_client::{AsyncBody, HttpClient as _, HttpRequestExt, RedirectPolicy, Request},
    },
};
use yard_ui::image::test_support::{RemoteTransport, ensure_remote_images_for_test};

const IO_TIMEOUT: Duration = Duration::from_secs(2);
const STARTUP_DELAY: Duration = Duration::from_millis(50);
const SLOW_DELAY: Duration = Duration::from_millis(750);
const OVERSIZED: u64 = 8 * 1024 * 1024 + 1;
const MAX_HEADER_BYTES: usize = 8 * 1024;
const ACCEPT_INTERVAL: Duration = Duration::from_millis(5);

pub(super) struct Server {
    address: SocketAddr,
    listener: Arc<Mutex<Option<Listener>>>,
    worker: Cell<Option<thread::JoinHandle<()>>>,
    transport: RemoteTransport,
}

struct Listener {
    socket: TcpListener,
    active: Vec<Weak<TcpStream>>,
}

impl Server {
    pub(super) fn start(cx: &mut App, extension: &Extension) -> gpui::Result<Self> {
        let socket = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let address = socket.local_addr()?;
        socket.set_nonblocking(true)?;
        let client = HttpClient::new(
            "YardImagesTour/1",
            &NetworkSettings {
                proxy: Some(format!("http://{address}")),
                ..Default::default()
            },
        )?;
        let cache_root = extension
            .cache_dir(cx)?
            .parent()
            .map(std::path::Path::to_path_buf);
        ensure_remote_images_for_test(cx, extension.http_client(cx), cache_root);
        let listener = Arc::new(Mutex::new(Some(Listener {
            socket,
            active: Vec::new(),
        })));
        let worker = thread::Builder::new().name("images-tour".into()).spawn({
            let listener = listener.clone();
            move || run(&listener, address)
        })?;
        tracing::debug!(%address, "images-tour-server-listening");

        let executor = cx.background_executor().clone();
        // Let the card draw before any loopback response triggers a redraw.
        let ready_at = executor.now() + STARTUP_DELAY;
        let authority = address.to_string();
        let transport: RemoteTransport = Arc::new({
            let listener = listener.clone();
            move |request| {
                let client = client.clone();
                let executor = executor.clone();
                let listener = listener.clone();
                let authority = authority.clone();
                Box::pin(async move {
                    let uri = request.uri();
                    let path = uri.path();
                    if uri.scheme_str() != Some("https")
                        || uri.authority().map(|a| a.as_str()) != Some(&authority)
                    {
                        return Err(io::Error::other("images tour destination refused").into());
                    }
                    if path == "/slow" {
                        executor.timer(SLOW_DELAY).await;
                    } else {
                        executor
                            .timer(ready_at.saturating_duration_since(executor.now()))
                            .await;
                    }
                    if listener.lock().unwrap().is_none() {
                        return Err(io::Error::other("images tour server is offline").into());
                    }
                    // Forward only to the bound address and let the image loader inspect redirects.
                    let request = Request::get(format!("http://{address}{path}"))
                        .follow_redirects(RedirectPolicy::NoFollow)
                        .timeout(IO_TIMEOUT)
                        .body(AsyncBody::empty())?;
                    async {
                        tracing::debug!(%address, "images-tour-transport-request");
                        let response = client.send(request).await?;
                        tracing::debug!(
                            %address,
                            status = response.status().as_u16(),
                            "images-tour-server-served"
                        );
                        Ok(response)
                    }
                    .instrument(tracing::info_span!(parent: None, "images-tour-transport"))
                    .await
                })
            }
        });
        Ok(Self {
            address,
            listener,
            worker: Cell::new(Some(worker)),
            transport,
        })
    }

    pub(super) fn address(&self) -> SocketAddr {
        self.address
    }

    pub(super) fn is_stopped(&self) -> bool {
        self.listener.lock().unwrap().is_none()
    }

    pub(super) fn transport(&self) -> RemoteTransport {
        self.transport.clone()
    }

    pub(super) fn stop(&self) {
        let Some(worker) = self.worker.take() else {
            return;
        };
        // The worker only takes this lock for nonblocking accept and socket bookkeeping.
        let listener = self.listener.lock().unwrap().take();
        if let Some(Listener { socket, active }) = listener {
            drop(socket);
            for stream in active.iter().filter_map(Weak::upgrade) {
                // A client can finish while the listener is shutting down.
                stream.shutdown(Shutdown::Both).ok();
            }
        }
        worker.thread().unpark();
        if worker.join().is_err() {
            log::error!("Images tour server thread panicked");
        }
        tracing::debug!(address = %self.address, "images-tour-server-stopped");
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
    }
}

fn run(state: &Mutex<Option<Listener>>, address: SocketAddr) {
    loop {
        let accepted = {
            let mut state = state.lock().unwrap();
            let Some(listener) = state.as_mut() else {
                return;
            };
            listener.socket.accept().map(|(socket, _)| {
                let socket = Arc::new(socket);
                listener.active.retain(|stream| stream.strong_count() > 0);
                listener.active.push(Arc::downgrade(&socket));
                socket
            })
        };
        match accepted {
            Ok(socket) => {
                // A pending Winsock read can outlive shutdown. The UI joins only
                // the accept loop; each request owns its socket and I/O deadline.
                if let Err(error) = thread::Builder::new()
                    .name("images-tour-request".into())
                    .spawn(move || serve_request(&socket, address))
                {
                    log::warn!("Images tour could not start a request thread: {error}");
                }
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                thread::park_timeout(ACCEPT_INTERVAL);
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => {
                log::warn!("Images tour could not accept a connection: {error}");
                state.lock().unwrap().take();
                return;
            }
        }
    }
}

fn serve_request(socket: &TcpStream, address: SocketAddr) {
    if let Err(error) = serve(socket, address)
        && !matches!(
            error.kind(),
            io::ErrorKind::BrokenPipe
                | io::ErrorKind::ConnectionAborted
                | io::ErrorKind::ConnectionReset
                | io::ErrorKind::NotConnected
                | io::ErrorKind::TimedOut
                | io::ErrorKind::WouldBlock
        )
    {
        log::warn!("Images tour could not serve a fixture: {error}");
    }
}

fn remaining(deadline: Instant) -> io::Result<Duration> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(io::ErrorKind::TimedOut.into());
    }
    Ok(remaining)
}

fn timeout_error(error: io::Error) -> io::Error {
    // Darwin can reject a valid socket timeout with EINVAL after the peer disconnects.
    if cfg!(target_vendor = "apple") && error.kind() == io::ErrorKind::InvalidInput {
        return io::ErrorKind::NotConnected.into();
    }
    error
}

fn serve(mut socket: &TcpStream, address: SocketAddr) -> io::Result<()> {
    socket.set_nonblocking(false)?;
    let deadline = Instant::now() + IO_TIMEOUT;
    let mut header = [0; MAX_HEADER_BYTES];
    let mut length = 0;
    while length < header.len() {
        socket
            .set_read_timeout(Some(remaining(deadline)?))
            .map_err(timeout_error)?;
        let count = socket.read(&mut header[length..])?;
        if count == 0 {
            return Ok(());
        }
        let search_start = length.saturating_sub(3);
        length += count;
        if header[search_start..length]
            .windows(4)
            .any(|bytes| bytes == b"\r\n\r\n")
        {
            let request = header[..length]
                .split(|&byte| byte == b'\r')
                .next()
                .unwrap_or_default();
            if let Ok(request) = std::str::from_utf8(request) {
                return respond(Reply { socket, deadline }, address, request);
            }
            return Ok(());
        }
        log::trace!("images-tour-awaiting-headers");
    }
    // Close the connection once the header limit has been reached.
    Ok(())
}

struct Reply<'a> {
    socket: &'a TcpStream,
    deadline: Instant,
}

impl Write for Reply<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.socket
            .set_write_timeout(Some(remaining(self.deadline)?))
            .map_err(timeout_error)?;
        self.socket.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.socket.flush()
    }
}

fn respond(mut socket: Reply<'_>, address: SocketAddr, request: &str) -> io::Result<()> {
    let mut fields = request.split_ascii_whitespace();
    if fields.next() != Some("GET") {
        return Ok(());
    }
    let target = fields.next().unwrap_or_default();
    // The loopback proxy client sends the absolute request target.
    let origin = format!("http://{address}");
    let path = target.strip_prefix(&origin).unwrap_or(target);

    match path {
        "/slow" | "/good" => {
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: image/png\r\nContent-Length: {}\r\n\r\n",
                LANDSCAPE.len()
            )?;
            socket.write_all(LANDSCAPE)
        }
        "/wrong-type" => socket.write_all(
            b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: text/plain\r\nContent-Length: 4\r\n\r\nriso",
        ),
        "/too-large" => {
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: image/png\r\nContent-Length: {OVERSIZED}\r\n\r\n"
            )?;
            socket.write_all(LANDSCAPE)?;
            io::copy(
                &mut io::repeat(0).take(OVERSIZED - LANDSCAPE.len() as u64),
                &mut socket,
            )?;
            Ok(())
        }
        "/redirect" => write!(
            socket,
            "HTTP/1.1 302 Found\r\nConnection: close\r\nContent-Length: 0\r\nLocation: http://{address}/good\r\n\r\n"
        ),
        _ => socket.write_all(
            b"HTTP/1.1 404 Not Found\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
        ),
    }
}
