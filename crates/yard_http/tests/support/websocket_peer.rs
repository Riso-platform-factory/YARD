//! Scripted RFC 6455 peer, controllable in-memory duplex, driven clock, and loopback
//! echo helpers for `yard_http` WebSocket client (part B) tests.

use std::{
    collections::VecDeque,
    future::Future,
    io::{self, Read, Write},
    net::TcpStream,
    pin::Pin,
    sync::{Arc, Condvar, Mutex},
    task::{Context, Poll, Wake, Waker},
    thread,
    time::{Duration, Instant},
};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

pub const OPCODE_CONTINUATION: u8 = 0x0;
pub const OPCODE_TEXT: u8 = 0x1;
pub const OPCODE_BINARY: u8 = 0x2;
pub const OPCODE_CLOSE: u8 = 0x8;
pub const OPCODE_PING: u8 = 0x9;
pub const OPCODE_PONG: u8 = 0xA;

/// Encodes an unmasked server-to-client RFC 6455 frame header declaring `payload_len`
/// bytes without appending any payload bytes.
pub fn encode_server_frame_header(fin: bool, opcode: u8, payload_len: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(10);
    let first = (if fin { 0x80 } else { 0x00 }) | (opcode & 0x0f);
    out.push(first);
    if payload_len <= 125 {
        out.push(payload_len as u8);
    } else if payload_len <= u64::from(u16::MAX) {
        out.push(126);
        out.extend_from_slice(&(payload_len as u16).to_be_bytes());
    } else {
        out.push(127);
        out.extend_from_slice(&payload_len.to_be_bytes());
    }
    out
}

/// Encodes an unmasked server-to-client RFC 6455 frame of arbitrary length.
pub fn encode_server_frame(fin: bool, opcode: u8, payload: &[u8]) -> Vec<u8> {
    encode_server_frame_with_rsv(fin, 0, opcode, payload)
}

/// Encodes an unmasked server-to-client RFC 6455 frame with explicit RSV bits (0..=7).
pub fn encode_server_frame_with_rsv(fin: bool, rsv: u8, opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(10 + payload.len());
    let first = (if fin { 0x80 } else { 0x00 }) | ((rsv & 0x07) << 4) | (opcode & 0x0f);
    out.push(first);
    let len = payload.len();
    if len <= 125 {
        out.push(len as u8);
    } else if len <= usize::from(u16::MAX) {
        out.push(126);
        out.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        out.push(127);
        out.extend_from_slice(&(len as u64).to_be_bytes());
    }
    out.extend_from_slice(payload);
    out
}

pub fn encode_server_text(text: &str) -> Vec<u8> {
    encode_server_frame(true, OPCODE_TEXT, text.as_bytes())
}

pub fn encode_server_binary(data: &[u8]) -> Vec<u8> {
    encode_server_frame(true, OPCODE_BINARY, data)
}

pub fn encode_server_ping(payload: &[u8]) -> Vec<u8> {
    encode_server_frame(true, OPCODE_PING, payload)
}

pub fn encode_server_pong(payload: &[u8]) -> Vec<u8> {
    encode_server_frame(true, OPCODE_PONG, payload)
}

pub fn encode_server_close(code: Option<u16>, reason: &str) -> Vec<u8> {
    let mut payload = Vec::with_capacity(2 + reason.len());
    if let Some(code) = code {
        payload.extend_from_slice(&code.to_be_bytes());
        payload.extend_from_slice(reason.as_bytes());
    }
    encode_server_frame(true, OPCODE_CLOSE, &payload)
}

/// Encodes a multi-frame fragmented server-to-client message (first frame `opcode`,
/// subsequent frames `OPCODE_CONTINUATION`, only final frame `FIN = true`).
pub fn encode_server_fragmented(opcode: u8, chunks: &[&[u8]]) -> Vec<u8> {
    assert!(!chunks.is_empty(), "fragmented message needs >= 1 chunk");
    let mut out = Vec::new();
    let last = chunks.len() - 1;
    for (i, chunk) in chunks.iter().enumerate() {
        let fin = i == last;
        let op = if i == 0 { opcode } else { OPCODE_CONTINUATION };
        out.extend_from_slice(&encode_server_frame(fin, op, chunk));
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientFrame {
    pub fin: bool,
    pub rsv: u8,
    pub opcode: u8,
    pub masked: bool,
    pub payload: Vec<u8>,
}

impl ClientFrame {
    pub fn as_text(&self) -> &str {
        assert_eq!(self.opcode, OPCODE_TEXT);
        std::str::from_utf8(&self.payload).expect("client text frame must be valid UTF-8")
    }

    pub fn close_parts(&self) -> (Option<u16>, String) {
        assert_eq!(self.opcode, OPCODE_CLOSE);
        if self.payload.is_empty() {
            return (None, String::new());
        }
        assert!(
            self.payload.len() >= 2,
            "close frame payload of length 1 is invalid per RFC 6455"
        );
        let code = u16::from_be_bytes([self.payload[0], self.payload[1]]);
        let reason = String::from_utf8(self.payload[2..].to_vec())
            .expect("client close reason must be valid UTF-8");
        (Some(code), reason)
    }
}

/// Decodes one client-to-server RFC 6455 frame from `buf` if complete, draining it.
pub fn try_decode_client_frame(buf: &mut Vec<u8>) -> Option<ClientFrame> {
    if buf.len() < 2 {
        return None;
    }
    let fin = (buf[0] & 0x80) != 0;
    let rsv = (buf[0] >> 4) & 0x07;
    let opcode = buf[0] & 0x0f;
    let masked = (buf[1] & 0x80) != 0;
    let len_byte = buf[1] & 0x7f;

    let (payload_len, header_end) = match len_byte {
        0..=125 => (usize::from(len_byte), 2usize),
        126 => {
            if buf.len() < 4 {
                return None;
            }
            (usize::from(u16::from_be_bytes([buf[2], buf[3]])), 4)
        }
        127 => {
            if buf.len() < 10 {
                return None;
            }
            let len = u64::from_be_bytes(buf[2..10].try_into().unwrap());
            (usize::try_from(len).expect("frame length fits usize"), 10)
        }
        _ => unreachable!(),
    };

    let mask_len = if masked { 4 } else { 0 };
    let total = header_end.checked_add(mask_len)?.checked_add(payload_len)?;
    if buf.len() < total {
        return None;
    }

    let mut payload = buf[header_end + mask_len..total].to_vec();
    if masked {
        let mask = [
            buf[header_end],
            buf[header_end + 1],
            buf[header_end + 2],
            buf[header_end + 3],
        ];
        for (i, byte) in payload.iter_mut().enumerate() {
            *byte ^= mask[i % 4];
        }
    }
    buf.drain(..total);

    Some(ClientFrame {
        fin,
        rsv,
        opcode,
        masked,
        payload,
    })
}

/// Runs a simple RFC 6455 echo loop over a real upgraded TCP stream.
/// Echoes text and binary messages, replies to Ping with Pong, and on Close
/// returns the received close `(code, reason)` after replying with `close_reply`.
pub fn run_tcp_echo_peer(
    stream: &mut TcpStream,
    close_reply: Option<(u16, &str)>,
) -> Option<(Option<u16>, String)> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        while let Some(frame) = try_decode_client_frame(&mut buf) {
            assert!(frame.masked, "client frames on wire must be masked");
            match frame.opcode {
                OPCODE_TEXT => {
                    let reply = encode_server_frame(true, OPCODE_TEXT, &frame.payload);
                    if stream.write_all(&reply).is_err() || stream.flush().is_err() {
                        return None;
                    }
                }
                OPCODE_BINARY => {
                    let reply = encode_server_binary(&frame.payload);
                    if stream.write_all(&reply).is_err() || stream.flush().is_err() {
                        return None;
                    }
                }
                OPCODE_PING => {
                    let reply = encode_server_pong(&frame.payload);
                    if stream.write_all(&reply).is_err() || stream.flush().is_err() {
                        return None;
                    }
                }
                OPCODE_PONG => {}
                OPCODE_CLOSE => {
                    let parts = frame.close_parts();
                    if let Some((code, reason)) = close_reply {
                        let reply = encode_server_close(Some(code), reason);
                        let _ = stream.write_all(&reply);
                        let _ = stream.flush();
                    }
                    return Some(parts);
                }
                _ => return None,
            }
        }
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return None,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
}

struct DuplexState {
    s2c: VecDeque<u8>,
    s2c_eof: bool,
    s2c_err: Option<io::ErrorKind>,
    client_read_waker: Option<Waker>,
    read_gate_armed: bool,
    read_gate_entered: bool,
    read_gate_released: bool,

    c2s: Vec<u8>,
    writes_paused: bool,
    write_stalls: usize,
    stalled_write: Vec<u8>,
    c2s_err: Option<io::ErrorKind>,
    client_shutdown: bool,
    client_dropped: bool,
    client_write_waker: Option<Waker>,
}

impl DuplexState {
    fn new() -> Self {
        Self {
            s2c: VecDeque::new(),
            s2c_eof: false,
            s2c_err: None,
            client_read_waker: None,
            read_gate_armed: false,
            read_gate_entered: false,
            read_gate_released: false,
            c2s: Vec::new(),
            writes_paused: false,
            write_stalls: 0,
            stalled_write: Vec::new(),
            c2s_err: None,
            client_shutdown: false,
            client_dropped: false,
            client_write_waker: None,
        }
    }
}

/// Client-side in-memory `AsyncRead + AsyncWrite` stream handed to `yard_http` via the test seam.
pub struct TestDuplex {
    shared: Arc<(Mutex<DuplexState>, Condvar)>,
}

/// Peer-side controller for [`TestDuplex`], letting tests script raw RFC 6455 frames,
/// stall client writes, inject EOF/errors, and inspect client frames deterministically.
#[derive(Clone)]
pub struct ScriptedPeer {
    shared: Arc<(Mutex<DuplexState>, Condvar)>,
}

pub fn test_duplex() -> (TestDuplex, ScriptedPeer) {
    let shared = Arc::new((Mutex::new(DuplexState::new()), Condvar::new()));
    (
        TestDuplex {
            shared: Arc::clone(&shared),
        },
        ScriptedPeer { shared },
    )
}

impl AsyncRead for TestDuplex {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let (lock, cvar) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        if state.read_gate_armed {
            state.read_gate_armed = false;
            state.read_gate_entered = true;
            cvar.notify_all();
            while !state.read_gate_released {
                state = cvar.wait(state).unwrap_or_else(|e| e.into_inner());
            }
        }
        if !state.s2c.is_empty() {
            let max = buf.remaining().min(state.s2c.len());
            let mut tmp = vec![0u8; max];
            for byte in &mut tmp {
                *byte = state.s2c.pop_front().unwrap();
            }
            buf.put_slice(&tmp);
            if state.s2c.is_empty() {
                self.shared.1.notify_all();
            }
            return Poll::Ready(Ok(()));
        }
        if let Some(kind) = state.s2c_err {
            return Poll::Ready(Err(io::Error::new(kind, "scripted peer read error")));
        }
        if state.s2c_eof {
            return Poll::Ready(Ok(()));
        }
        state.client_read_waker = Some(cx.waker().clone());
        Poll::Pending
    }
}

impl AsyncWrite for TestDuplex {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        let (lock, cvar) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(kind) = state.c2s_err {
            return Poll::Ready(Err(io::Error::new(kind, "scripted peer write error")));
        }
        if state.writes_paused {
            state.write_stalls += 1;
            state.stalled_write.clear();
            state.stalled_write.extend_from_slice(data);
            state.client_write_waker = Some(cx.waker().clone());
            cvar.notify_all();
            return Poll::Pending;
        }
        state.c2s.extend_from_slice(data);
        cvar.notify_all();
        Poll::Ready(Ok(data.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let (lock, cvar) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(kind) = state.c2s_err {
            return Poll::Ready(Err(io::Error::new(kind, "scripted peer flush error")));
        }
        if state.writes_paused {
            state.write_stalls += 1;
            state.client_write_waker = Some(cx.waker().clone());
            cvar.notify_all();
            return Poll::Pending;
        }
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let (lock, cvar) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        state.client_shutdown = true;
        cvar.notify_all();
        Poll::Ready(Ok(()))
    }
}

impl Drop for TestDuplex {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        state.client_dropped = true;
        cvar.notify_all();
    }
}

impl ScriptedPeer {
    pub fn send_raw(&self, bytes: &[u8]) {
        let (lock, _) = &*self.shared;
        let waker = {
            let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
            state.s2c.extend(bytes.iter().copied());
            state.client_read_waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    pub fn send_text(&self, text: &str) {
        self.send_raw(&encode_server_text(text));
    }

    pub fn send_binary(&self, data: &[u8]) {
        self.send_raw(&encode_server_binary(data));
    }

    pub fn send_ping(&self, payload: &[u8]) {
        self.send_raw(&encode_server_ping(payload));
    }

    pub fn send_pong(&self, payload: &[u8]) {
        self.send_raw(&encode_server_pong(payload));
    }

    pub fn send_close(&self, code: Option<u16>, reason: &str) {
        self.send_raw(&encode_server_close(code, reason));
    }

    pub fn send_fragmented(&self, opcode: u8, chunks: &[&[u8]]) {
        self.send_raw(&encode_server_fragmented(opcode, chunks));
    }

    pub fn unread_server_bytes(&self) -> usize {
        let (lock, _) = &*self.shared;
        let state = lock.lock().unwrap_or_else(|e| e.into_inner());
        state.s2c.len()
    }

    /// Arms a one-shot gate that pauses the next `poll_read` call on the driver task
    /// until the returned guard is dropped (releasing the driver).
    pub fn arm_read_gate(&self) -> ReadGateGuard {
        let (lock, _) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        state.read_gate_armed = true;
        state.read_gate_entered = false;
        state.read_gate_released = false;
        ReadGateGuard {
            shared: Arc::clone(&self.shared),
        }
    }

    pub fn wait_read_gate_entered(&self, timeout: Duration) -> bool {
        let (lock, cvar) = &*self.shared;
        let deadline = Instant::now() + timeout;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        while !state.read_gate_entered {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return false;
            };
            let (guard, result) = cvar
                .wait_timeout(state, remaining)
                .unwrap_or_else(|e| e.into_inner());
            state = guard;
            if result.timed_out() && !state.read_gate_entered {
                return false;
            }
        }
        true
    }

    pub fn wait_server_bytes_drained(&self, timeout: Duration) -> bool {
        let (lock, cvar) = &*self.shared;
        let deadline = Instant::now() + timeout;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        while !state.s2c.is_empty() {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return false;
            };
            let (guard, result) = cvar
                .wait_timeout(state, remaining)
                .unwrap_or_else(|e| e.into_inner());
            state = guard;
            if result.timed_out() && !state.s2c.is_empty() {
                return false;
            }
        }
        true
    }

    pub fn close_write(&self) {
        let (lock, _) = &*self.shared;
        let waker = {
            let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
            state.s2c_eof = true;
            state.client_read_waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    pub fn fail_reads(&self, kind: io::ErrorKind) {
        let (lock, _) = &*self.shared;
        let waker = {
            let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
            state.s2c_err = Some(kind);
            state.client_read_waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    pub fn fail_writes(&self, kind: io::ErrorKind) {
        let (lock, _) = &*self.shared;
        let waker = {
            let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
            state.c2s_err = Some(kind);
            state.client_write_waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    pub fn pause_writes(&self) {
        let (lock, _) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        state.writes_paused = true;
        state.write_stalls = 0;
        state.stalled_write.clear();
    }

    pub fn resume_writes(&self) {
        let (lock, _) = &*self.shared;
        let waker = {
            let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
            state.writes_paused = false;
            state.stalled_write.clear();
            state.client_write_waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    /// Waits until a paused `poll_write` presents a complete client frame, returning a decoded
    /// preview without unpausing writes or accepting any bytes onto the wire.
    pub fn wait_stalled_frame(&self, timeout: Duration) -> ClientFrame {
        let (lock, cvar) = &*self.shared;
        let deadline = Instant::now() + timeout;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if !state.stalled_write.is_empty() {
                let mut preview = state.stalled_write.clone();
                if let Some(frame) = try_decode_client_frame(&mut preview) {
                    return frame;
                }
            }
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                panic!("timed out waiting for stalled client WebSocket frame");
            };
            let (guard, result) = cvar
                .wait_timeout(state, remaining)
                .unwrap_or_else(|e| e.into_inner());
            state = guard;
            if result.timed_out() {
                let mut preview = state.stalled_write.clone();
                if let Some(frame) = try_decode_client_frame(&mut preview) {
                    return frame;
                }
                panic!("timed out waiting for stalled client WebSocket frame");
            }
        }
    }

    pub fn wait_write_stalled(&self, timeout: Duration) -> bool {
        let (lock, cvar) = &*self.shared;
        let deadline = Instant::now() + timeout;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        while state.write_stalls == 0 {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return false;
            };
            let (guard, result) = cvar
                .wait_timeout(state, remaining)
                .unwrap_or_else(|e| e.into_inner());
            state = guard;
            if result.timed_out() && state.write_stalls == 0 {
                return false;
            }
        }
        true
    }

    pub fn try_recv_frame(&self) -> Option<ClientFrame> {
        let (lock, _) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        try_decode_client_frame(&mut state.c2s)
    }

    pub fn recv_frame(&self, timeout: Duration) -> ClientFrame {
        self.recv_frame_opt(timeout)
            .expect("timed out waiting for client WebSocket frame")
    }

    pub fn recv_frame_opt(&self, timeout: Duration) -> Option<ClientFrame> {
        let (lock, cvar) = &*self.shared;
        let deadline = Instant::now() + timeout;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(frame) = try_decode_client_frame(&mut state.c2s) {
                return Some(frame);
            }
            let remaining = deadline.checked_duration_since(Instant::now())?;
            let (guard, result) = cvar
                .wait_timeout(state, remaining)
                .unwrap_or_else(|e| e.into_inner());
            state = guard;
            if result.timed_out() {
                return try_decode_client_frame(&mut state.c2s);
            }
        }
    }

    pub fn is_client_closed(&self) -> bool {
        let (lock, _) = &*self.shared;
        let state = lock.lock().unwrap_or_else(|e| e.into_inner());
        state.client_shutdown || state.client_dropped
    }

    pub fn wait_client_closed(&self, timeout: Duration) -> bool {
        let (lock, cvar) = &*self.shared;
        let deadline = Instant::now() + timeout;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        while !(state.client_shutdown || state.client_dropped) {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return false;
            };
            let (guard, result) = cvar
                .wait_timeout(state, remaining)
                .unwrap_or_else(|e| e.into_inner());
            state = guard;
            if result.timed_out() && !(state.client_shutdown || state.client_dropped) {
                return false;
            }
        }
        true
    }
}

pub struct ReadGateGuard {
    shared: Arc<(Mutex<DuplexState>, Condvar)>,
}

impl Drop for ReadGateGuard {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        state.read_gate_armed = false;
        state.read_gate_released = true;
        cvar.notify_all();
    }
}

struct SleepWaiter {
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
    waiters: Vec<SleepWaiter>,
}

/// Deterministic driven clock implementing [`yard_http::WebSocketClock`].
#[derive(Clone)]
pub struct ManualClock {
    shared: Arc<(Mutex<ClockState>, Condvar)>,
}

impl ManualClock {
    pub fn new() -> Self {
        Self {
            shared: Arc::new((
                Mutex::new(ClockState {
                    epoch: Instant::now(),
                    now: Duration::ZERO,
                    next_id: 1,
                    waiters: Vec::new(),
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

    /// Waits until an active, polled timer of approximately `expected` duration is registered.
    pub fn wait_for_sleep(&self, expected: Duration, timeout: Duration) -> bool {
        let min = expected.saturating_sub(Duration::from_millis(500));
        let (lock, cvar) = &*self.shared;
        let deadline = Instant::now() + timeout;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        let matches = |state: &ClockState| {
            state.waiters.iter().any(|w| {
                !w.fired && w.waker.is_some() && w.duration >= min && w.duration <= expected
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

    /// Waits until an active, polled timer of approximately `expected` duration has a fresh
    /// deadline at least `now + expected - 500 ms` (proving a timer reset actually occurred).
    pub fn wait_for_fresh_sleep(&self, expected: Duration, timeout: Duration) -> bool {
        let min = expected.saturating_sub(Duration::from_millis(500));
        let (lock, cvar) = &*self.shared;
        let deadline = Instant::now() + timeout;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        let matches = |state: &ClockState| {
            let min_deadline = state.now + min;
            state.waiters.iter().any(|w| {
                !w.fired
                    && w.waker.is_some()
                    && w.duration >= min
                    && w.duration <= expected
                    && w.deadline >= min_deadline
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

    /// Waits until an active, polled timer has a remaining deadline within `max_remaining`
    /// of the current virtual clock time.
    pub fn wait_for_polled_sleep_within(&self, max_remaining: Duration, timeout: Duration) -> bool {
        let (lock, cvar) = &*self.shared;
        let deadline = Instant::now() + timeout;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        let matches = |state: &ClockState| {
            let max_deadline = state.now + max_remaining;
            state.waiters.iter().any(|w| {
                !w.fired
                    && w.waker.is_some()
                    && w.deadline > state.now
                    && w.deadline <= max_deadline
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
}

struct ManualSleep {
    shared: Arc<(Mutex<ClockState>, Condvar)>,
    id: u64,
    done: bool,
}

impl Future for ManualSleep {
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

impl Drop for ManualSleep {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        state.waiters.retain(|w| w.id != self.id);
        cvar.notify_all();
    }
}

impl yard_http::WebSocketClock for ManualClock {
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
        let fired = duration.is_zero();
        let deadline = state.now + duration;
        if !fired {
            state.waiters.push(SleepWaiter {
                id,
                duration,
                deadline,
                fired: false,
                waker: None,
            });
            cvar.notify_all();
        }
        Box::pin(ManualSleep {
            shared: Arc::clone(&self.shared),
            id,
            done: fired,
        })
    }
}

struct ThreadWaker(thread::Thread);

impl Wake for ThreadWaker {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.0.unpark();
    }
}

/// Polls a future until completion or `timeout`.
pub fn block_on_timeout<F: Future>(
    future: F,
    timeout: Duration,
) -> Result<F::Output, &'static str> {
    let waker = Waker::from(Arc::new(ThreadWaker(thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    let deadline = Instant::now() + timeout;
    loop {
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(output) => return Ok(output),
            Poll::Pending => {
                let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                    return Err("timed out waiting for future");
                };
                thread::park_timeout(remaining);
            }
        }
    }
}

/// Polls an already-pinned future for up to `timeout`, returning `Some(output)` if it resolves.
pub fn poll_pinned_timeout<F: Future + ?Sized>(
    mut future: Pin<&mut F>,
    timeout: Duration,
) -> Option<F::Output> {
    let waker = Waker::from(Arc::new(ThreadWaker(thread::current())));
    let mut cx = Context::from_waker(&waker);
    let deadline = Instant::now() + timeout;
    loop {
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(output) => return Some(output),
            Poll::Pending => {
                let remaining = deadline.checked_duration_since(Instant::now())?;
                thread::park_timeout(remaining);
            }
        }
    }
}
