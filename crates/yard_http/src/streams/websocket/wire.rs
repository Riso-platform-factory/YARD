use super::{WebSocketError, frame_error};
use std::{
    io::{self, Cursor},
    pin::Pin,
    task::{Context, Poll, ready},
};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio_tungstenite::tungstenite::protocol::frame::{
    FrameHeader,
    coding::{CloseCode, Control, Data, OpCode},
};

#[derive(Default)]
struct Header {
    bytes: [u8; 14],
    len: usize,
}

impl Header {
    fn remaining(&self) -> usize {
        if self.len < 2 {
            return 2 - self.len;
        }
        let extended = match self.bytes[1] & 0x7f {
            126 => 2,
            127 => 8,
            _ => 0,
        };
        let mask = if self.bytes[1] & 0x80 != 0 { 4 } else { 0 };
        2 + extended + mask - self.len
    }

    fn parse(&self) -> Result<(FrameHeader, u64), WebSocketError> {
        FrameHeader::parse(&mut Cursor::new(&self.bytes[..self.len]))
            .map(|header| header.expect("complete frame header"))
            .map_err(frame_error)
    }
}

fn trace_frame(direction: &str, opcode: OpCode) {
    let kind = match opcode {
        OpCode::Data(Data::Text) => "text",
        OpCode::Data(Data::Binary) => "binary",
        OpCode::Data(Data::Continue) => "continuation",
        OpCode::Control(Control::Close) => "close",
        OpCode::Control(Control::Ping) => "ping",
        OpCode::Control(Control::Pong) => "pong",
        OpCode::Data(Data::Reserved(_)) | OpCode::Control(Control::Reserved(_)) => unreachable!(),
    };
    tracing::trace!(direction, kind);
}

struct IncomingFrame {
    header: FrameHeader,
    length: usize,
    remaining: usize,
    header_sent: usize,
    code: [u8; 2],
}

// Present only one frame at a time to Tungstenite. This keeps its read buffer from
// reading ahead of queue admission, and lets us inspect close codes before normalization.
pub(super) struct SocketActivity<S> {
    stream: S,
    max_message_bytes: usize,
    input_header: Header,
    incoming: Option<IncomingFrame>,
    fragmented_bytes: Option<usize>,
    pub(super) receive_capacity: Option<usize>,
    pub(super) frame_received: bool,
    pub(super) read_progress: bool,
    output_header: Header,
    outgoing: Option<(OpCode, u64)>,
    pub(super) ping_written: bool,
    pub(super) write_progress: bool,
}

impl<S> SocketActivity<S> {
    pub(super) fn new(stream: S, max_message_bytes: usize) -> Self {
        Self {
            stream,
            max_message_bytes,
            input_header: Header::default(),
            incoming: None,
            fragmented_bytes: None,
            receive_capacity: None,
            frame_received: false,
            read_progress: false,
            output_header: Header::default(),
            outgoing: None,
            ping_written: false,
            write_progress: false,
        }
    }

    pub(super) fn read_blocked(&self) -> bool {
        let Some(capacity) = self.receive_capacity else {
            return true;
        };
        let assembled = self.fragmented_bytes.unwrap_or(0);
        let Some(frame) = &self.incoming else {
            return assembled >= capacity;
        };
        let size = match frame.header.opcode {
            OpCode::Data(Data::Text | Data::Binary) if self.fragmented_bytes.is_none() => {
                frame.length
            }
            OpCode::Data(Data::Continue) if self.fragmented_bytes.is_some() => {
                assembled + frame.length
            }
            _ => return false,
        };
        size > capacity
    }

    fn finish_frame(&mut self) {
        let frame = self.incoming.take().unwrap();
        match frame.header.opcode {
            OpCode::Data(_) if frame.header.is_final => self.fragmented_bytes = None,
            OpCode::Data(_) => {
                self.fragmented_bytes = Some(self.fragmented_bytes.unwrap_or(0) + frame.length);
            }
            OpCode::Control(_) => {}
        }
        self.input_header.len = 0;
        self.frame_received = true;
        trace_frame("recv", frame.header.opcode);
    }

    fn record_written(&mut self, mut bytes: &[u8]) {
        while !bytes.is_empty() {
            if self.outgoing.is_none() {
                let count = bytes.len().min(self.output_header.remaining());
                let header = &mut self.output_header;
                header.bytes[header.len..header.len + count].copy_from_slice(&bytes[..count]);
                header.len += count;
                bytes = &bytes[count..];
                if header.remaining() != 0 {
                    continue;
                }
                let (frame, length) = header.parse().expect("Tungstenite writes valid headers");
                self.outgoing = Some((frame.opcode, length));
                header.len = 0;
            }
            let (opcode, remaining) = self.outgoing.unwrap();
            let count = (bytes.len() as u64).min(remaining) as usize;
            bytes = &bytes[count..];
            if remaining == count as u64 {
                self.outgoing = None;
                self.ping_written |= opcode == OpCode::Control(Control::Ping);
                trace_frame("send", opcode);
            } else {
                self.outgoing = Some((opcode, remaining - count as u64));
            }
        }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for SocketActivity<S> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if buffer.remaining() == 0 {
            return Poll::Ready(Ok(()));
        }
        let this = self.get_mut();
        if this.frame_received || this.read_blocked() {
            return Poll::Pending;
        }
        if this.incoming.is_none() {
            let header = &mut this.input_header;
            while header.remaining() > 0 {
                let end = header.len + header.remaining();
                let mut input = ReadBuf::new(&mut header.bytes[header.len..end]);
                ready!(Pin::new(&mut this.stream).poll_read(cx, &mut input))?;
                let count = input.filled().len();
                if count == 0 {
                    return Poll::Ready(Ok(()));
                }
                header.len += count;
                this.read_progress = true;
            }
            let (header, length) = header.parse().map_err(protocol_io_error)?;
            let assembled = match header.opcode {
                OpCode::Data(Data::Continue) => this.fragmented_bytes.unwrap_or(0),
                _ => 0,
            };
            // Reject before passing the header to Tungstenite, which reserves the body.
            if length > (this.max_message_bytes - assembled) as u64 {
                return Poll::Ready(Err(protocol_io_error(WebSocketError::MessageTooLarge)));
            }
            this.incoming = Some(IncomingFrame {
                header,
                length: length as usize,
                remaining: length as usize,
                header_sent: 0,
                code: [0; 2],
            });
            if this.read_blocked() {
                return Poll::Pending;
            }
        }
        let frame = this.incoming.as_mut().unwrap();
        if frame.header_sent < this.input_header.len {
            let count = buffer
                .remaining()
                .min(this.input_header.len - frame.header_sent);
            buffer
                .put_slice(&this.input_header.bytes[frame.header_sent..frame.header_sent + count]);
            frame.header_sent += count;
        } else {
            let mut input = ReadBuf::new(
                buffer.initialize_unfilled_to(buffer.remaining().min(frame.remaining)),
            );
            ready!(Pin::new(&mut this.stream).poll_read(cx, &mut input))?;
            let count = input.filled().len();
            let offset = frame.length - frame.remaining;
            if frame.header.opcode == OpCode::Control(Control::Close)
                && frame.header.mask.is_none()
                && frame.length >= 2
                && offset < 2
            {
                let copied = count.min(2 - offset);
                frame.code[offset..offset + copied].copy_from_slice(&input.filled()[..copied]);
                if offset + copied == 2
                    && !CloseCode::from(u16::from_be_bytes(frame.code)).is_allowed()
                {
                    return Poll::Ready(Err(protocol_io_error(WebSocketError::Protocol)));
                }
            }
            frame.remaining -= count;
            this.read_progress |= count > 0;
            buffer.advance(count);
        }
        if frame.remaining == 0 && frame.header_sent == this.input_header.len {
            this.finish_frame();
        }
        Poll::Ready(Ok(()))
    }
}

fn protocol_io_error(error: WebSocketError) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error)
}

impl<S: AsyncWrite + Unpin> AsyncWrite for SocketActivity<S> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        let count = ready!(Pin::new(&mut this.stream).poll_write(cx, bytes))?;
        this.write_progress |= count > 0;
        this.record_written(&bytes[..count]);
        Poll::Ready(Ok(count))
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}
