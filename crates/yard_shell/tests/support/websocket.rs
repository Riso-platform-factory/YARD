//! Pure-`std` loopback WebSocket, SSE, and HTTP proxy fixtures for `yard_shell` stream lifetime tests.

use futures::{
    channel::oneshot,
    future::{Either, select},
};
use std::{
    future::Future,
    io::{self, Read, Write},
    net::{Shutdown, SocketAddr, TcpListener, TcpStream},
    pin::Pin,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    task::{Context, Poll},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use yard_shell::yard_http::{LoopbackCapability, WebSocketClock};

pub const WAIT: Duration = Duration::from_secs(5);

/// Awaits `future` with a wall-clock deadline so a stalled future fails cleanly instead of hanging.
pub async fn with_timeout<F: Future>(
    future: F,
    timeout: Duration,
) -> Result<F::Output, &'static str> {
    let (tx, rx) = oneshot::channel();
    thread::spawn(move || {
        thread::sleep(timeout);
        let _ = tx.send(());
    });
    match select(std::pin::pin!(future), rx).await {
        Either::Left((output, _)) => Ok(output),
        Either::Right(_) => Err("timed out"),
    }
}

/// Computes RFC 6455 §4.2.2 `Sec-WebSocket-Accept` from a client `Sec-WebSocket-Key`.
pub fn ws_accept_key(key: &str) -> String {
    const GUID: &[u8] = b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
    let mut input = Vec::with_capacity(key.len() + GUID.len());
    input.extend_from_slice(key.as_bytes());
    input.extend_from_slice(GUID);
    base64_encode(&sha1(&input))
}

fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h0: u32 = 0x6745_2301;
    let mut h1: u32 = 0xefcd_ab89;
    let mut h2: u32 = 0x98ba_dcfe;
    let mut h3: u32 = 0x1032_5476;
    let mut h4: u32 = 0xc3d2_e1f0;

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = data.to_vec();
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for (word, bytes) in w.iter_mut().zip(chunk.as_chunks::<4>().0) {
            *word = u32::from_be_bytes(*bytes);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }

        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, &word) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5a82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ed9_eba1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8f1b_bcdcu32),
                _ => (b ^ c ^ d, 0xca62_c1d6u32),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }

        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }

    let mut out = [0u8; 20];
    out[0..4].copy_from_slice(&h0.to_be_bytes());
    out[4..8].copy_from_slice(&h1.to_be_bytes());
    out[8..12].copy_from_slice(&h2.to_be_bytes());
    out[12..16].copy_from_slice(&h3.to_be_bytes());
    out[16..20].copy_from_slice(&h4.to_be_bytes());
    out
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = chunk.get(1).copied().map(u32::from).unwrap_or(0);
        let b2 = chunk.get(2).copied().map(u32::from).unwrap_or(0);
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

#[derive(Clone, Debug)]
pub struct ParsedRequest {
    pub target: String,
    pub headers: Vec<(String, String)>,
}

impl ParsedRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

pub fn read_http_request<R: Read>(stream: &mut R) -> Option<ParsedRequest> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    let header_end = loop {
        match stream.read(&mut chunk) {
            Ok(0) => return None,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    break pos + 4;
                }
                if buf.len() > 64 * 1024 {
                    return None;
                }
            }
            Err(_) => return None,
        }
    };
    let head = String::from_utf8_lossy(&buf[..header_end - 4]);
    let mut lines = head.split("\r\n");
    let request_line = lines.next()?;
    let mut parts = request_line.split_whitespace();
    let _method = parts.next()?;
    let target = parts.next()?.to_owned();
    let mut headers = Vec::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.push((name.trim().to_owned(), value.trim().to_owned()));
        }
    }
    Some(ParsedRequest { target, headers })
}

fn write_101_response(stream: &mut TcpStream, key: &str) -> io::Result<()> {
    let accept = ws_accept_key(key);
    let response = format!(
        "HTTP/1.1 101 Switching Protocols\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Accept: {accept}\r\n\
         \r\n"
    );
    stream.write_all(response.as_bytes())?;
    stream.flush()
}

fn read_client_frame(stream: &mut TcpStream) -> io::Result<Option<(u8, Vec<u8>)>> {
    let mut head = [0u8; 2];
    match stream.read_exact(&mut head) {
        Ok(()) => {}
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::UnexpectedEof
                    | io::ErrorKind::ConnectionReset
                    | io::ErrorKind::BrokenPipe
            ) =>
        {
            return Ok(None);
        }
        Err(error) => return Err(error),
    }
    let opcode = head[0] & 0x0f;
    let masked = (head[1] & 0x80) != 0;
    let len_code = head[1] & 0x7f;
    let payload_len = match len_code {
        0..=125 => usize::from(len_code),
        126 => {
            let mut ext = [0u8; 2];
            stream.read_exact(&mut ext)?;
            usize::from(u16::from_be_bytes(ext))
        }
        127 => {
            let mut ext = [0u8; 8];
            stream.read_exact(&mut ext)?;
            u64::from_be_bytes(ext) as usize
        }
        _ => unreachable!(),
    };
    let mask = if masked {
        let mut mask = [0u8; 4];
        stream.read_exact(&mut mask)?;
        Some(mask)
    } else {
        None
    };
    let mut payload = vec![0u8; payload_len];
    stream.read_exact(&mut payload)?;
    if let Some(mask) = mask {
        for (index, byte) in payload.iter_mut().enumerate() {
            *byte ^= mask[index % 4];
        }
    }
    Ok(Some((opcode, payload)))
}

fn write_server_frame(stream: &mut TcpStream, opcode: u8, payload: &[u8]) -> io::Result<()> {
    let mut frame = Vec::with_capacity(10 + payload.len());
    frame.push(0x80 | (opcode & 0x0f));
    if payload.len() < 126 {
        frame.push(payload.len() as u8);
    } else if payload.len() <= u16::MAX as usize {
        frame.push(126);
        frame.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    } else {
        frame.push(127);
        frame.extend_from_slice(&(payload.len() as u64).to_be_bytes());
    }
    frame.extend_from_slice(payload);
    stream.write_all(&frame)?;
    stream.flush()
}

struct ServerCounts {
    accepted: usize,
    active: usize,
    closed: usize,
}

/// Loopback RFC 6455 echo server that tracks active and closed connections.
pub struct WsEchoServer {
    pub addr: SocketAddr,
    stop: Arc<AtomicBool>,
    counts: Arc<(Mutex<ServerCounts>, Condvar)>,
    handle: Option<JoinHandle<()>>,
}

impl WsEchoServer {
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let counts = Arc::new((
            Mutex::new(ServerCounts {
                accepted: 0,
                active: 0,
                closed: 0,
            }),
            Condvar::new(),
        ));
        let stop_thread = Arc::clone(&stop);
        let counts_thread = Arc::clone(&counts);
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
                let counts_conn = Arc::clone(&counts_thread);
                let stop_conn = Arc::clone(&stop_thread);
                thread::spawn(move || {
                    let _ = stream.set_read_timeout(Some(Duration::from_millis(50)));
                    let Some(request) = read_http_request(&mut stream) else {
                        return;
                    };
                    let Some(key) = request.header("sec-websocket-key") else {
                        return;
                    };
                    if write_101_response(&mut stream, key).is_err() {
                        return;
                    }
                    {
                        let mut guard = counts_conn.0.lock().unwrap();
                        guard.accepted += 1;
                        guard.active += 1;
                        counts_conn.1.notify_all();
                    }
                    struct ActiveGuard(Arc<(Mutex<ServerCounts>, Condvar)>);
                    impl Drop for ActiveGuard {
                        fn drop(&mut self) {
                            let mut guard = self.0.0.lock().unwrap();
                            guard.active = guard.active.saturating_sub(1);
                            guard.closed += 1;
                            self.0.1.notify_all();
                        }
                    }
                    let _guard = ActiveGuard(counts_conn);
                    loop {
                        if stop_conn.load(Ordering::Relaxed) {
                            break;
                        }
                        match read_client_frame(&mut stream) {
                            Ok(Some((opcode @ (0x1 | 0x2), payload))) => {
                                // Text or binary echo.
                                if write_server_frame(&mut stream, opcode, &payload).is_err() {
                                    break;
                                }
                            }
                            Ok(Some((0x9, payload))) => {
                                if write_server_frame(&mut stream, 0xA, &payload).is_err() {
                                    break;
                                }
                            }
                            Ok(Some((0x8, payload))) => {
                                let _ = write_server_frame(&mut stream, 0x8, &payload);
                                break;
                            }
                            Ok(Some(_)) => {}
                            Ok(None) => break,
                            Err(error)
                                if matches!(
                                    error.kind(),
                                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                                ) =>
                            {
                                continue;
                            }
                            Err(_) => break,
                        }
                    }
                });
            }
        });
        Self {
            addr,
            stop,
            counts,
            handle: Some(handle),
        }
    }

    pub fn ws_url(&self, path: &str) -> String {
        format!("ws://{}{path}", self.addr)
    }

    pub fn wss_url(&self, path: &str) -> String {
        format!("wss://{}{path}", self.addr)
    }

    pub fn cap(&self) -> LoopbackCapability {
        LoopbackCapability::new(self.addr).expect("loopback address")
    }

    pub fn accepted(&self) -> usize {
        self.counts.0.lock().unwrap().accepted
    }

    pub fn active(&self) -> usize {
        self.counts.0.lock().unwrap().active
    }

    pub fn closed(&self) -> usize {
        self.counts.0.lock().unwrap().closed
    }

    pub fn wait_active(&self, expected: usize, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut guard = self.counts.0.lock().unwrap();
        while guard.active != expected {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return false;
            }
            let (next, result) = self.counts.1.wait_timeout(guard, remaining).unwrap();
            guard = next;
            if result.timed_out() && guard.active != expected {
                return false;
            }
        }
        true
    }

    pub fn wait_closed(&self, expected: usize, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut guard = self.counts.0.lock().unwrap();
        while guard.closed < expected {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return false;
            }
            let (next, result) = self.counts.1.wait_timeout(guard, remaining).unwrap();
            guard = next;
            if result.timed_out() && guard.closed < expected {
                return false;
            }
        }
        true
    }
}

impl Drop for WsEchoServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// Loopback SSE server that keeps streams open until pushed chunks end or the client disconnects.
pub struct SsePushServer {
    pub addr: SocketAddr,
    stop: Arc<AtomicBool>,
    counts: Arc<(Mutex<ServerCounts>, Condvar)>,
    senders: Arc<Mutex<Vec<mpsc::Sender<Vec<u8>>>>>,
    handle: Option<JoinHandle<()>>,
}

impl SsePushServer {
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let counts = Arc::new((
            Mutex::new(ServerCounts {
                accepted: 0,
                active: 0,
                closed: 0,
            }),
            Condvar::new(),
        ));
        let senders: Arc<Mutex<Vec<mpsc::Sender<Vec<u8>>>>> = Arc::new(Mutex::new(Vec::new()));
        let stop_thread = Arc::clone(&stop);
        let counts_thread = Arc::clone(&counts);
        let senders_thread = Arc::clone(&senders);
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
                let counts_conn = Arc::clone(&counts_thread);
                let stop_conn = Arc::clone(&stop_thread);
                let senders_conn = Arc::clone(&senders_thread);
                thread::spawn(move || {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                    let Some(_request) = read_http_request(&mut stream) else {
                        return;
                    };
                    let head = "HTTP/1.1 200 OK\r\n\
                        Content-Type: text/event-stream\r\n\
                        Cache-Control: no-cache\r\n\
                        Connection: close\r\n\
                        \r\n";
                    if stream.write_all(head.as_bytes()).is_err() || stream.flush().is_err() {
                        return;
                    }
                    let _ = stream.set_nonblocking(true);
                    let (tx, rx) = mpsc::channel::<Vec<u8>>();
                    senders_conn.lock().unwrap().push(tx);
                    {
                        let mut guard = counts_conn.0.lock().unwrap();
                        guard.accepted += 1;
                        guard.active += 1;
                        counts_conn.1.notify_all();
                    }
                    struct ActiveGuard(Arc<(Mutex<ServerCounts>, Condvar)>);
                    impl Drop for ActiveGuard {
                        fn drop(&mut self) {
                            let mut guard = self.0.0.lock().unwrap();
                            guard.active = guard.active.saturating_sub(1);
                            guard.closed += 1;
                            self.0.1.notify_all();
                        }
                    }
                    let _guard = ActiveGuard(counts_conn);
                    let mut probe = [0u8; 16];
                    loop {
                        if stop_conn.load(Ordering::Relaxed) {
                            break;
                        }
                        match stream.read(&mut probe) {
                            Ok(0) => break,
                            Ok(_) => {}
                            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                            Err(_) => break,
                        }
                        match rx.recv_timeout(Duration::from_millis(10)) {
                            Ok(chunk) => {
                                let _ = stream.set_nonblocking(false);
                                let write_ok =
                                    stream.write_all(&chunk).is_ok() && stream.flush().is_ok();
                                let _ = stream.set_nonblocking(true);
                                if !write_ok {
                                    break;
                                }
                            }
                            Err(mpsc::RecvTimeoutError::Timeout) => {}
                            Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        }
                    }
                    let _ = stream.shutdown(Shutdown::Both);
                });
            }
        });
        Self {
            addr,
            stop,
            counts,
            senders,
            handle: Some(handle),
        }
    }

    pub fn http_url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }

    pub fn https_url(&self, path: &str) -> String {
        format!("https://{}{path}", self.addr)
    }

    pub fn cap(&self) -> LoopbackCapability {
        LoopbackCapability::new(self.addr).expect("loopback address")
    }

    pub fn accepted(&self) -> usize {
        self.counts.0.lock().unwrap().accepted
    }

    pub fn active(&self) -> usize {
        self.counts.0.lock().unwrap().active
    }

    pub fn closed(&self) -> usize {
        self.counts.0.lock().unwrap().closed
    }

    /// Pushes a raw SSE payload to every currently live connection.
    pub fn broadcast(&self, payload: &[u8]) {
        let mut senders = self.senders.lock().unwrap();
        senders.retain(|tx| tx.send(payload.to_vec()).is_ok());
    }

    pub fn wait_active(&self, expected: usize, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut guard = self.counts.0.lock().unwrap();
        while guard.active != expected {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return false;
            }
            let (next, result) = self.counts.1.wait_timeout(guard, remaining).unwrap();
            guard = next;
            if result.timed_out() && guard.active != expected {
                return false;
            }
        }
        true
    }

    pub fn wait_closed(&self, expected: usize, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut guard = self.counts.0.lock().unwrap();
        while guard.closed < expected {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return false;
            }
            let (next, result) = self.counts.1.wait_timeout(guard, remaining).unwrap();
            guard = next;
            if result.timed_out() && guard.closed < expected {
                return false;
            }
        }
        true
    }
}

impl Drop for SsePushServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// Loopback SSE server that sends one event with a 60 s retry delay and immediately ends the
/// response, leaving reconnecting clients parked in their reconnect wait.
pub struct SseReconnectWaitServer {
    pub addr: SocketAddr,
    stop: Arc<AtomicBool>,
    hits: Arc<AtomicUsize>,
    handle: Option<JoinHandle<()>>,
}

impl SseReconnectWaitServer {
    pub fn start(event_id: &'static str, data: &'static str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let hits = Arc::new(AtomicUsize::new(0));
        let stop_thread = Arc::clone(&stop);
        let hits_thread = Arc::clone(&hits);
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
                let hits_conn = Arc::clone(&hits_thread);
                thread::spawn(move || {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                    if read_http_request(&mut stream).is_none() {
                        return;
                    }
                    hits_conn.fetch_add(1, Ordering::SeqCst);
                    let body = format!("retry: 60000\nid: {event_id}\ndata: {data}\n\n");
                    let response = format!(
                        "HTTP/1.1 200 OK\r\n\
                         Content-Type: text/event-stream\r\n\
                         Content-Length: {}\r\n\
                         Connection: close\r\n\
                         \r\n\
                         {body}",
                        body.len()
                    );
                    let _ = stream.write_all(response.as_bytes());
                    let _ = stream.flush();
                    let _ = stream.shutdown(Shutdown::Both);
                });
            }
        });
        Self {
            addr,
            stop,
            hits,
            handle: Some(handle),
        }
    }

    pub fn http_url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }

    pub fn cap(&self) -> LoopbackCapability {
        LoopbackCapability::new(self.addr).expect("loopback address")
    }

    pub fn hits(&self) -> usize {
        self.hits.load(Ordering::SeqCst)
    }
}

impl Drop for SseReconnectWaitServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// Loopback HTTP proxy that counts incoming CONNECT/GET proxy requests and refuses with 502.
pub struct CountingRefusingProxy {
    pub addr: SocketAddr,
    stop: Arc<AtomicBool>,
    hits: Arc<AtomicUsize>,
    handle: Option<JoinHandle<()>>,
}

impl CountingRefusingProxy {
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let hits = Arc::new(AtomicUsize::new(0));
        let stop_thread = Arc::clone(&stop);
        let hits_thread = Arc::clone(&hits);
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
                let hits_conn = Arc::clone(&hits_thread);
                thread::spawn(move || {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                    if read_http_request(&mut stream).is_none() {
                        return;
                    }
                    hits_conn.fetch_add(1, Ordering::SeqCst);
                    let _ = stream.write_all(
                        b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                    let _ = stream.flush();
                });
            }
        });
        Self {
            addr,
            stop,
            hits,
            handle: Some(handle),
        }
    }

    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    pub fn url_with_credentials(&self, user: &str, pass: &str) -> String {
        format!("http://{user}:{pass}@{}", self.addr)
    }

    pub fn hits(&self) -> usize {
        self.hits.load(Ordering::SeqCst)
    }
}

impl Drop for CountingRefusingProxy {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// Loopback TCP server that reads the HTTP request headers and then holds the socket silently
/// until the client closes it (used to verify cancellation of pending opens).
pub struct SilentAcceptServer {
    pub addr: SocketAddr,
    stop: Arc<AtomicBool>,
    counts: Arc<(Mutex<ServerCounts>, Condvar)>,
    handle: Option<JoinHandle<()>>,
}

impl SilentAcceptServer {
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let counts = Arc::new((
            Mutex::new(ServerCounts {
                accepted: 0,
                active: 0,
                closed: 0,
            }),
            Condvar::new(),
        ));
        let stop_thread = Arc::clone(&stop);
        let counts_thread = Arc::clone(&counts);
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
                let counts_conn = Arc::clone(&counts_thread);
                let stop_conn = Arc::clone(&stop_thread);
                thread::spawn(move || {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                    if read_http_request(&mut stream).is_none() {
                        return;
                    }
                    {
                        let mut guard = counts_conn.0.lock().unwrap();
                        guard.accepted += 1;
                        guard.active += 1;
                        counts_conn.1.notify_all();
                    }
                    struct ActiveGuard(Arc<(Mutex<ServerCounts>, Condvar)>);
                    impl Drop for ActiveGuard {
                        fn drop(&mut self) {
                            let mut guard = self.0.0.lock().unwrap();
                            guard.active = guard.active.saturating_sub(1);
                            guard.closed += 1;
                            self.0.1.notify_all();
                        }
                    }
                    let _guard = ActiveGuard(counts_conn);
                    let _ = stream.set_read_timeout(Some(Duration::from_millis(20)));
                    let mut buf = [0u8; 16];
                    loop {
                        if stop_conn.load(Ordering::Relaxed) {
                            break;
                        }
                        match stream.read(&mut buf) {
                            Ok(0) => break,
                            Ok(_) => {}
                            Err(error)
                                if matches!(
                                    error.kind(),
                                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                                ) =>
                            {
                                continue;
                            }
                            Err(_) => break,
                        }
                    }
                });
            }
        });
        Self {
            addr,
            stop,
            counts,
            handle: Some(handle),
        }
    }

    pub fn ws_url(&self, path: &str) -> String {
        format!("ws://{}{path}", self.addr)
    }

    pub fn http_url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }

    pub fn cap(&self) -> LoopbackCapability {
        LoopbackCapability::new(self.addr).expect("loopback address")
    }

    pub fn wait_accepted(&self, expected: usize, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut guard = self.counts.0.lock().unwrap();
        while guard.accepted < expected {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return false;
            }
            let (next, result) = self.counts.1.wait_timeout(guard, remaining).unwrap();
            guard = next;
            if result.timed_out() && guard.accepted < expected {
                return false;
            }
        }
        true
    }

    pub fn wait_closed(&self, expected: usize, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut guard = self.counts.0.lock().unwrap();
        while guard.closed < expected {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return false;
            }
            let (next, result) = self.counts.1.wait_timeout(guard, remaining).unwrap();
            guard = next;
            if result.timed_out() && guard.closed < expected {
                return false;
            }
        }
        true
    }
}

impl Drop for SilentAcceptServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

struct ClockState {
    armed: usize,
    dropped: usize,
    last_dropped_at: Option<Instant>,
}

/// Real-time `WebSocketClock` that signals when timers at or above `min_tracked` are armed and
/// records when those timer futures are dropped.
#[derive(Clone)]
pub struct RecordingClock {
    min_tracked: Duration,
    state: Arc<(Mutex<ClockState>, Condvar)>,
}

impl RecordingClock {
    pub fn tracking_at_least(min_tracked: Duration) -> Self {
        Self {
            min_tracked,
            state: Arc::new((
                Mutex::new(ClockState {
                    armed: 0,
                    dropped: 0,
                    last_dropped_at: None,
                }),
                Condvar::new(),
            )),
        }
    }

    pub fn wait_armed(&self, expected: usize, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut guard = self.state.0.lock().unwrap();
        while guard.armed < expected {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return false;
            }
            let (next, result) = self.state.1.wait_timeout(guard, remaining).unwrap();
            guard = next;
            if result.timed_out() && guard.armed < expected {
                return false;
            }
        }
        true
    }

    pub fn dropped_count(&self) -> usize {
        self.state.0.lock().unwrap().dropped
    }

    pub fn last_dropped_at(&self) -> Option<Instant> {
        self.state.0.lock().unwrap().last_dropped_at
    }
}

struct TrackedSleep {
    rx: oneshot::Receiver<()>,
    cancel: Option<mpsc::Sender<()>>,
    tracked: Option<Arc<(Mutex<ClockState>, Condvar)>>,
}

impl Future for TrackedSleep {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        match Pin::new(&mut self.rx).poll(cx) {
            Poll::Ready(_) => Poll::Ready(()),
            Poll::Pending => Poll::Pending,
        }
    }
}

impl Drop for TrackedSleep {
    fn drop(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            let _ = cancel.send(());
        }
        if let Some(state) = &self.tracked {
            let mut guard = state.0.lock().unwrap();
            guard.dropped += 1;
            guard.last_dropped_at = Some(Instant::now());
            state.1.notify_all();
        }
    }
}

impl WebSocketClock for RecordingClock {
    fn sleep(&self, duration: Duration) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        let tracked = if duration >= self.min_tracked {
            let mut guard = self.state.0.lock().unwrap();
            guard.armed += 1;
            self.state.1.notify_all();
            Some(Arc::clone(&self.state))
        } else {
            None
        };
        let (done_tx, rx) = oneshot::channel();
        let (cancel_tx, cancel_rx) = mpsc::channel();
        thread::spawn(move || {
            if matches!(
                cancel_rx.recv_timeout(duration),
                Err(mpsc::RecvTimeoutError::Timeout)
            ) {
                let _ = done_tx.send(());
            }
        });
        Box::pin(TrackedSleep {
            rx,
            cancel: Some(cancel_tx),
            tracked,
        })
    }
}
