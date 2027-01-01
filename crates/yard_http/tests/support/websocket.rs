//! Shared loopback fixtures and RFC 6455 helpers for `yard_http` WebSocket upgrade tests.

use std::{
    future::Future,
    io::{self, Read, Write},
    net::{
        IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs,
    },
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    task::{Context, Poll, Wake, Waker},
    thread::{self, JoinHandle},
    time::Duration,
};

pub fn block_on<F: Future>(future: F) -> F::Output {
    struct ThreadWaker(thread::Thread);

    impl Wake for ThreadWaker {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }

        fn wake_by_ref(self: &Arc<Self>) {
            self.0.unpark();
        }
    }

    let waker = Waker::from(Arc::new(ThreadWaker(thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    loop {
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(output) => return output,
            Poll::Pending => thread::park(),
        }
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

/// Encodes an unmasked server-to-client WebSocket text frame (payload length < 126).
pub fn encode_server_text_frame(payload: &[u8]) -> Vec<u8> {
    assert!(
        payload.len() < 126,
        "test helper supports short frames (< 126 bytes)"
    );
    let mut frame = Vec::with_capacity(2 + payload.len());
    frame.push(0x81); // FIN | text opcode
    frame.push(payload.len() as u8); // unmasked
    frame.extend_from_slice(payload);
    frame
}

#[derive(Clone, Debug)]
pub struct ParsedRequest {
    pub request_line: String,
    pub method: String,
    pub target: String,
    pub version: String,
    pub headers: Vec<(String, String)>,
}

impl ParsedRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub fn headers_named(&self, name: &str) -> Vec<&str> {
        self.headers
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
            .collect()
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
    let request_line = lines.next()?.to_owned();
    let mut parts = request_line.split_whitespace();
    let method = parts.next()?.to_owned();
    let target = parts.next()?.to_owned();
    let version = parts.next()?.to_owned();
    let mut headers = Vec::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.push((k.trim().to_owned(), v.trim().to_owned()));
        }
    }
    Some(ParsedRequest {
        request_line,
        method,
        target,
        version,
        headers,
    })
}

/// Reads an HTTP/1.1 request including its `Content-Length` body, if present.
pub fn read_http_request_with_body<R: Read>(stream: &mut R) -> Option<(ParsedRequest, Vec<u8>)> {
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
    let request_line = lines.next()?.to_owned();
    let mut parts = request_line.split_whitespace();
    let method = parts.next()?.to_owned();
    let target = parts.next()?.to_owned();
    let version = parts.next()?.to_owned();
    let mut headers = Vec::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.push((k.trim().to_owned(), v.trim().to_owned()));
        }
    }
    let req = ParsedRequest {
        request_line,
        method,
        target,
        version,
        headers,
    };
    let content_length = req
        .header("content-length")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = buf[header_end..].to_vec();
    while body.len() < content_length {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => body.extend_from_slice(&chunk[..n]),
            Err(_) => return None,
        }
    }
    body.truncate(content_length);
    Some((req, body))
}

/// Writes an HTTP/1.1 101 Switching Protocols response and `first_frame` in a single write.
pub fn write_101_response<W: Write>(
    stream: &mut W,
    key: &str,
    extra_headers: &[(&str, &str)],
    first_frame: &[u8],
) {
    let accept = ws_accept_key(key);
    let mut payload = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n"
    )
    .into_bytes();
    for (k, v) in extra_headers {
        payload.extend_from_slice(format!("{k}: {v}\r\n").as_bytes());
    }
    payload.extend_from_slice(b"\r\n");
    payload.extend_from_slice(first_frame);
    let _ = stream.write_all(&payload);
    let _ = stream.flush();
}

pub fn write_http_response<W: Write>(
    stream: &mut W,
    status: &str,
    extra_headers: &[(&str, &str)],
    body: &[u8],
) {
    let mut payload = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    )
    .into_bytes();
    for (k, v) in extra_headers {
        payload.extend_from_slice(format!("{k}: {v}\r\n").as_bytes());
    }
    payload.extend_from_slice(b"\r\n");
    payload.extend_from_slice(body);
    let _ = stream.write_all(&payload);
    let _ = stream.flush();
}

/// Reads exact byte count from an upgraded WebSocket stream.
pub async fn read_exact_upgraded(
    upgrade: &mut yard_http::WebSocketUpgrade,
    len: usize,
) -> io::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(len);
    let mut buf = [0u8; 256];
    while out.len() < len {
        let remaining = (len - out.len()).min(buf.len());
        let n = upgrade.read(&mut buf[..remaining]).await?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "upgraded stream ended before expected bytes arrived",
            ));
        }
        out.extend_from_slice(&buf[..n]);
    }
    Ok(out)
}

pub struct WsServer {
    pub addr: SocketAddr,
    pub hits: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl WsServer {
    pub fn start(handler: impl Fn(ParsedRequest, &mut TcpStream) + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_thread = Arc::clone(&hits);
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
                let handler = Arc::clone(&handler);
                let hits_conn = Arc::clone(&hits_thread);
                thread::spawn(move || {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                    if let Some(req) = read_http_request(&mut stream) {
                        hits_conn.fetch_add(1, Ordering::SeqCst);
                        handler(req, &mut stream);
                    }
                });
            }
        });
        Self {
            addr,
            hits,
            stop,
            handle: Some(handle),
        }
    }

    pub fn ws_url(&self, path: &str) -> String {
        format!("ws://{}{path}", self.addr)
    }

    pub fn http_url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }
}

impl Drop for WsServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// Loopback HTTP `CONNECT` proxy (either tunneling or refusing with a status).
pub struct ConnectProxy {
    pub addr: SocketAddr,
    pub tcp_accepts: Arc<AtomicUsize>,
    pub connect_hits: Arc<AtomicUsize>,
    pub seen_targets: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl ConnectProxy {
    pub fn start_tunnel() -> Self {
        Self::start(None)
    }

    pub fn start_refusing(status: &'static str) -> Self {
        Self::start(Some(status))
    }

    fn start(refuse_status: Option<&'static str>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let tcp_accepts = Arc::new(AtomicUsize::new(0));
        let tcp_accepts_thread = Arc::clone(&tcp_accepts);
        let connect_hits = Arc::new(AtomicUsize::new(0));
        let connect_hits_thread = Arc::clone(&connect_hits);
        let seen_targets = Arc::new(Mutex::new(Vec::new()));
        let seen_targets_thread = Arc::clone(&seen_targets);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop);
        let handle = thread::spawn(move || {
            for incoming in listener.incoming() {
                if stop_thread.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(stream) = incoming else {
                    break;
                };
                if stop_thread.load(Ordering::Relaxed) {
                    break;
                }
                tcp_accepts_thread.fetch_add(1, Ordering::SeqCst);
                let connect_hits_conn = Arc::clone(&connect_hits_thread);
                let seen_targets_conn = Arc::clone(&seen_targets_thread);
                thread::spawn(move || {
                    let _ =
                        handle_connect(stream, refuse_status, connect_hits_conn, seen_targets_conn);
                });
            }
        });
        Self {
            addr,
            tcp_accepts,
            connect_hits,
            seen_targets,
            stop,
            handle: Some(handle),
        }
    }
}

impl Drop for ConnectProxy {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn handle_connect(
    mut client: TcpStream,
    refuse_status: Option<&'static str>,
    connect_hits: Arc<AtomicUsize>,
    seen_targets: Arc<Mutex<Vec<String>>>,
) -> io::Result<()> {
    let _ = client.set_read_timeout(Some(Duration::from_secs(5)));
    let Some(req) = read_http_request(&mut client) else {
        return Ok(());
    };
    connect_hits.fetch_add(1, Ordering::SeqCst);
    seen_targets.lock().unwrap().push(req.request_line.clone());

    if let Some(status) = refuse_status {
        write_http_response(&mut client, status, &[], b"");
        return Ok(());
    }
    if req.method != "CONNECT" {
        write_http_response(&mut client, "405 Method Not Allowed", &[], b"");
        return Ok(());
    }
    let Ok(upstream) = TcpStream::connect(&req.target) else {
        write_http_response(&mut client, "502 Bad Gateway", &[], b"");
        return Ok(());
    };
    let _ = client.set_read_timeout(None);
    let _ = upstream.set_read_timeout(None);
    client.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")?;
    client.flush()?;

    relay_bidirectional(client, upstream)
}

/// Loopback TCP listener that counts every accepted connection immediately and drops it.
pub struct CountingListener {
    pub addr: SocketAddr,
    pub tcp_accepts: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl CountingListener {
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let tcp_accepts = Arc::new(AtomicUsize::new(0));
        let tcp_accepts_thread = Arc::clone(&tcp_accepts);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop);
        let handle = thread::spawn(move || {
            for incoming in listener.incoming() {
                if stop_thread.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(stream) = incoming else {
                    break;
                };
                if stop_thread.load(Ordering::Relaxed) {
                    break;
                }
                tcp_accepts_thread.fetch_add(1, Ordering::SeqCst);
                drop(stream);
            }
        });
        Self {
            addr,
            tcp_accepts,
            stop,
            handle: Some(handle),
        }
    }
}

impl Drop for CountingListener {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// Loopback SOCKS5 proxy (no auth, CONNECT only; either tunneling or refusing).
pub struct Socks5Proxy {
    pub addr: SocketAddr,
    pub tcp_accepts: Arc<AtomicUsize>,
    pub connect_hits: Arc<AtomicUsize>,
    addrs: Vec<SocketAddr>,
    stop: Arc<AtomicBool>,
    handles: Vec<JoinHandle<()>>,
}

impl Socks5Proxy {
    pub fn start_tunnel() -> Self {
        Self::start(false)
    }

    pub fn start_refusing() -> Self {
        Self::start(true)
    }

    /// Starts a tunneling SOCKS5 proxy bound to one shared port across every resolved `localhost` IP.
    pub fn start_localhost_tunnel() -> Self {
        Self::start_localhost(false)
    }

    /// Starts a refusing SOCKS5 proxy bound to one shared port across every resolved `localhost` IP.
    pub fn start_localhost_refusing() -> Self {
        Self::start_localhost(true)
    }

    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    fn start(refuse: bool) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        Self::from_listeners(vec![listener], refuse)
    }

    fn start_localhost(refuse: bool) -> Self {
        let mut ips: Vec<IpAddr> = Vec::new();
        for addr in ("localhost", 0)
            .to_socket_addrs()
            .expect("localhost must resolve")
        {
            if !ips.contains(&addr.ip()) {
                ips.push(addr.ip());
            }
        }
        assert!(!ips.is_empty(), "localhost resolved to no addresses");

        for _ in 0..16 {
            let first = TcpListener::bind(SocketAddr::new(ips[0], 0)).unwrap();
            let port = first.local_addr().unwrap().port();
            let mut listeners = vec![first];
            let mut all_bound = true;
            for &ip in &ips[1..] {
                match TcpListener::bind(SocketAddr::new(ip, port)) {
                    Ok(listener) => listeners.push(listener),
                    Err(_) => {
                        all_bound = false;
                        break;
                    }
                }
            }
            if all_bound {
                return Self::from_listeners(listeners, refuse);
            }
        }
        panic!("could not bind a shared port across all resolved localhost addresses");
    }

    fn from_listeners(listeners: Vec<TcpListener>, refuse: bool) -> Self {
        let addrs: Vec<SocketAddr> = listeners.iter().map(|l| l.local_addr().unwrap()).collect();
        let addr = addrs[0];
        let tcp_accepts = Arc::new(AtomicUsize::new(0));
        let connect_hits = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let mut handles = Vec::with_capacity(listeners.len());
        for listener in listeners {
            let tcp_accepts_thread = Arc::clone(&tcp_accepts);
            let connect_hits_thread = Arc::clone(&connect_hits);
            let stop_thread = Arc::clone(&stop);
            handles.push(thread::spawn(move || {
                for incoming in listener.incoming() {
                    if stop_thread.load(Ordering::Relaxed) {
                        break;
                    }
                    let Ok(stream) = incoming else {
                        break;
                    };
                    if stop_thread.load(Ordering::Relaxed) {
                        break;
                    }
                    tcp_accepts_thread.fetch_add(1, Ordering::SeqCst);
                    let connect_hits_conn = Arc::clone(&connect_hits_thread);
                    thread::spawn(move || {
                        let _ = handle_socks5(stream, refuse, connect_hits_conn);
                    });
                }
            }));
        }
        Self {
            addr,
            tcp_accepts,
            connect_hits,
            addrs,
            stop,
            handles,
        }
    }
}

impl Drop for Socks5Proxy {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        for &addr in &self.addrs {
            let _ = TcpStream::connect(addr);
        }
        for handle in self.handles.drain(..) {
            let _ = handle.join();
        }
    }
}

fn handle_socks5(
    mut client: TcpStream,
    refuse: bool,
    connect_hits: Arc<AtomicUsize>,
) -> io::Result<()> {
    let _ = client.set_read_timeout(Some(Duration::from_secs(5)));
    let mut header = [0u8; 2];
    client.read_exact(&mut header)?;
    if header[0] != 0x05 {
        return Ok(());
    }
    let mut methods = vec![0u8; usize::from(header[1])];
    client.read_exact(&mut methods)?;
    client.write_all(&[0x05, 0x00])?;
    client.flush()?;

    let mut req = [0u8; 4];
    client.read_exact(&mut req)?;
    if req[0] != 0x05 || req[1] != 0x01 {
        let _ = client.write_all(&[0x05, 0x07, 0x00, 0x01, 0, 0, 0, 0, 0, 0]);
        return Ok(());
    }

    let target = match req[3] {
        0x01 => {
            let mut addr = [0u8; 4];
            let mut port = [0u8; 2];
            client.read_exact(&mut addr)?;
            client.read_exact(&mut port)?;
            SocksTarget::Ip(SocketAddr::from((
                Ipv4Addr::from(addr),
                u16::from_be_bytes(port),
            )))
        }
        0x03 => {
            let mut len = [0u8; 1];
            client.read_exact(&mut len)?;
            let mut host = vec![0u8; usize::from(len[0])];
            let mut port = [0u8; 2];
            client.read_exact(&mut host)?;
            client.read_exact(&mut port)?;
            SocksTarget::Domain(
                String::from_utf8_lossy(&host).into_owned(),
                u16::from_be_bytes(port),
            )
        }
        0x04 => {
            let mut addr = [0u8; 16];
            let mut port = [0u8; 2];
            client.read_exact(&mut addr)?;
            client.read_exact(&mut port)?;
            SocksTarget::Ip(SocketAddr::from((
                Ipv6Addr::from(addr),
                u16::from_be_bytes(port),
            )))
        }
        _ => {
            let _ = client.write_all(&[0x05, 0x08, 0x00, 0x01, 0, 0, 0, 0, 0, 0]);
            return Ok(());
        }
    };

    connect_hits.fetch_add(1, Ordering::SeqCst);
    if refuse {
        let _ = client.write_all(&[0x05, 0x05, 0x00, 0x01, 0, 0, 0, 0, 0, 0]);
        let _ = client.flush();
        return Ok(());
    }

    let upstream = match target {
        SocksTarget::Ip(addr) => TcpStream::connect(addr),
        SocksTarget::Domain(host, port) => TcpStream::connect((host.as_str(), port)),
    };
    let upstream = match upstream {
        Ok(stream) => stream,
        Err(_) => {
            let _ = client.write_all(&[0x05, 0x05, 0x00, 0x01, 0, 0, 0, 0, 0, 0]);
            return Ok(());
        }
    };

    let _ = client.set_read_timeout(None);
    let _ = upstream.set_read_timeout(None);
    client.write_all(&[0x05, 0x00, 0x00, 0x01, 0, 0, 0, 0, 0, 0])?;
    client.flush()?;

    relay_bidirectional(client, upstream)
}

enum SocksTarget {
    Ip(SocketAddr),
    Domain(String, u16),
}

fn relay_bidirectional(mut client: TcpStream, upstream: TcpStream) -> io::Result<()> {
    let mut client_read = client.try_clone()?;
    let mut upstream_write = upstream.try_clone()?;
    let relay = thread::spawn(move || {
        let _ = io::copy(&mut client_read, &mut upstream_write);
        let _ = upstream_write.shutdown(Shutdown::Write);
    });
    let mut upstream_read = upstream;
    let _ = io::copy(&mut upstream_read, &mut client);
    let _ = client.shutdown(Shutdown::Write);
    let _ = relay.join();
    Ok(())
}
