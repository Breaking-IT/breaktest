//! A lean HTTP/2 connection: one request at a time, driven by the user's own task.
//!
//! Like the lean HTTP/1.1 connection, there is no separate connection task: the request is
//! framed and written in one go, and the reply is read and parsed by the task that asked for
//! it, through the worker thread's shared read buffers. Control frames the server sends
//! (SETTINGS, PING, WINDOW_UPDATE, GOAWAY) are handled as they arrive with a reply. Used
//! when a user never has two requests in flight; plans that can (parallel steps, a
//! connection limit) keep the multiplexing client.

use crate::hpack;
use crate::http::BodyMode;
use crate::lean::{Buffers, Failure, LeanConn, Received, Reply};
use http::HeaderMap;

const PREFACE: &[u8] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";
/// The receive window this side offers per stream and per connection.
const STREAM_WINDOW: u32 = 2 << 20;
const CONN_WINDOW: u32 = 5 << 20;
/// The largest frame this side accepts (the protocol default; not raised).
const FRAME_LIMIT: usize = 16_384;
const LAST_STREAM: u32 = (1 << 31) - 1;

const DATA: u8 = 0x0;
const HEADERS: u8 = 0x1;
const RST_STREAM: u8 = 0x3;
const SETTINGS: u8 = 0x4;
const PUSH_PROMISE: u8 = 0x5;
const PING: u8 = 0x6;
const GOAWAY: u8 = 0x7;
const WINDOW_UPDATE: u8 = 0x8;
const CONTINUATION: u8 = 0x9;

const END_STREAM: u8 = 0x1;
const ACK: u8 = 0x1;
const END_HEADERS: u8 = 0x4;
const PADDED: u8 = 0x8;
const PRIORITY: u8 = 0x20;

const REFUSED_STREAM: u32 = 0x7;
const CANCEL: u32 = 0x8;

fn frame_head(out: &mut Vec<u8>, length: usize, kind: u8, flags: u8, stream: u32) {
    out.extend_from_slice(&(length as u32).to_be_bytes()[1..]);
    out.push(kind);
    out.push(flags);
    out.extend_from_slice(&stream.to_be_bytes());
}

fn window_update(out: &mut Vec<u8>, stream: u32, increment: u32) {
    frame_head(out, 4, WINDOW_UPDATE, 0, stream);
    out.extend_from_slice(&increment.to_be_bytes());
}

fn u32_at(data: &[u8]) -> u32 {
    u32::from_be_bytes([data[0], data[1], data[2], data[3]])
}

pub struct LeanH2 {
    io: LeanConn,
    state: State,
    pub closed: bool,
    used: bool,
    /// Frames are built here; kept between requests unless a large body made it big.
    write: Vec<u8>,
}

/// Everything but the socket, so frames can be handled while the socket is being read.
struct State {
    started: bool,
    next_stream: u32,
    encoder: hpack::Encoder,
    decoder: hpack::Decoder,
    peer_frame: usize,
    /// The server's INITIAL_WINDOW_SIZE: what a new stream may send before a WINDOW_UPDATE.
    peer_window: i64,
    /// What this connection may still send.
    send_window: i64,
    /// DATA received on this connection and not yet given back with a WINDOW_UPDATE.
    unacked: u32,
    /// A frame split across reads.
    partial: Vec<u8>,
    /// Control frames to send (SETTINGS and PING acknowledgements, window updates).
    out: Vec<u8>,
    /// A header block waiting for its CONTINUATION frames.
    block: Option<(u32, bool, Vec<u8>)>,
    goaway: Option<u32>,
}

/// The request in flight.
struct Stream {
    id: u32,
    window: i64,
    unacked: u32,
    mode: BodyMode,
    keep: bool,
    status: Option<u16>,
    headers: HeaderMap,
    body: Vec<u8>,
    body_bytes: u64,
    /// A frame for this stream arrived in the current read.
    seen: bool,
    done: bool,
    reset: Option<u32>,
}

impl LeanH2 {
    /// Takes over a TLS connection that negotiated `h2`. Nothing is sent until the first
    /// request, which goes out together with the connection preface.
    pub fn new(io: LeanConn) -> LeanH2 {
        LeanH2 {
            io,
            state: State {
                started: false,
                next_stream: 1,
                encoder: hpack::Encoder::default(),
                decoder: hpack::Decoder::default(),
                peer_frame: FRAME_LIMIT,
                peer_window: 65_535,
                send_window: 65_535,
                unacked: 0,
                partial: Vec::new(),
                out: Vec::new(),
                block: None,
                goaway: None,
            },
            closed: false,
            used: false,
            write: Vec::new(),
        }
    }

    pub fn tls_version(&self) -> Option<String> {
        self.io.tls_version()
    }

    /// Sends one request and reads its response. `pseudo` are `:method`, `:scheme`,
    /// `:authority` and `:path`; `headers` must hold no connection-specific fields.
    pub async fn exchange(
        &mut self,
        buffers: &Buffers,
        pseudo: [(&str, &str); 4],
        headers: &HeaderMap,
        body: &[u8],
        mode: BodyMode,
    ) -> Result<Reply, Failure> {
        let reused = self.used;
        self.used = true;
        self.closed = true; // until the response is complete
        let state = &mut self.state;
        if state.goaway.is_some() || state.next_stream > LAST_STREAM {
            return Err(Failure::Stale);
        }
        let id = state.next_stream;
        state.next_stream += 2;
        let mut stream = Stream {
            id,
            window: state.peer_window,
            unacked: 0,
            mode,
            keep: false,
            status: None,
            headers: HeaderMap::new(),
            body: Vec::new(),
            body_bytes: 0,
            seen: false,
            done: false,
            reset: None,
        };

        let buf = &mut self.write;
        buf.clear();
        if !state.started {
            state.started = true;
            buf.extend_from_slice(PREFACE);
            frame_head(buf, 12, SETTINGS, 0, 0);
            buf.extend_from_slice(&[0, 2, 0, 0, 0, 0]); // ENABLE_PUSH = 0
            buf.extend_from_slice(&[0, 4]); // INITIAL_WINDOW_SIZE
            buf.extend_from_slice(&STREAM_WINDOW.to_be_bytes());
            window_update(buf, 0, CONN_WINDOW - 65_535);
        }
        buf.append(&mut state.out);
        // The header block is encoded after a placeholder frame head, then split if needed.
        let head_at = buf.len();
        frame_head(buf, 0, HEADERS, 0, id);
        let block_at = buf.len();
        state.encoder.begin(buf);
        for (name, value) in pseudo {
            state.encoder.field(buf, name.as_bytes(), value.as_bytes());
        }
        for (name, value) in headers {
            state
                .encoder
                .field(buf, name.as_str().as_bytes(), value.as_bytes());
        }
        let block_len = buf.len() - block_at;
        let end = if body.is_empty() { END_STREAM } else { 0 };
        if block_len <= state.peer_frame {
            buf[head_at..head_at + 3].copy_from_slice(&(block_len as u32).to_be_bytes()[1..]);
            buf[head_at + 4] = END_HEADERS | end;
        } else {
            let block = buf.split_off(block_at);
            buf.truncate(head_at);
            let mut chunks = block.chunks(state.peer_frame).peekable();
            let mut kind = HEADERS;
            while let Some(chunk) = chunks.next() {
                let last = chunks.peek().is_none();
                let flags =
                    if last { END_HEADERS } else { 0 } | if kind == HEADERS { end } else { 0 };
                frame_head(buf, chunk.len(), kind, flags, id);
                buf.extend_from_slice(chunk);
                kind = CONTINUATION;
            }
        }
        let mut offset = state.data(buf, &mut stream, body, 0);
        let mut sent = match self.io.send(buf).await {
            Ok(n) => n,
            Err(_) if reused => return Err(Failure::Stale),
            Err(e) => return Err(Failure::Error(e)),
        };
        if buf.capacity() > 64 * 1024 {
            *buf = Vec::new();
        }

        let mut received = 0u64;
        let mut first_byte = None;
        let mut last_byte;
        loop {
            stream.seen = false;
            let state = &mut self.state;
            let arrived = match self
                .io
                .receive(buffers, &mut |plain| state.feed(&mut stream, plain))
                .await
            {
                Ok(arrived) => arrived,
                Err(Received::Io(e)) => {
                    return Err(if reused && first_byte.is_none() {
                        Failure::Stale
                    } else {
                        Failure::Error(e)
                    });
                }
                Err(Received::Data(e)) => return Err(Failure::Error(e)),
            };
            received += arrived.bytes;
            sent += arrived.sent;
            last_byte = arrived.at;
            if stream.seen && first_byte.is_none() {
                first_byte = Some(arrived.at);
            }
            if state.goaway.is_some_and(|last| id > last) {
                // The server will not process this request: safe to send again elsewhere.
                return Err(Failure::Stale);
            }
            if arrived.eof && !stream.done {
                return Err(if reused && first_byte.is_none() {
                    Failure::Stale
                } else {
                    Failure::Error(
                        "the server closed the connection before the response was complete".into(),
                    )
                });
            }
            if offset < body.len() && !stream.done {
                let mut out = std::mem::take(&mut state.out);
                offset = state.data(&mut out, &mut stream, body, offset);
                state.out = out;
            } else if offset < body.len() {
                // The response is complete before the body: stop sending it.
                frame_head(&mut state.out, 4, RST_STREAM, 0, id);
                state.out.extend_from_slice(&CANCEL.to_be_bytes());
                offset = body.len();
            }
            if state.unacked >= CONN_WINDOW / 2 {
                window_update(&mut state.out, 0, state.unacked);
                state.unacked = 0;
            }
            if !stream.done && stream.unacked >= STREAM_WINDOW / 2 {
                window_update(&mut state.out, id, stream.unacked);
                stream.unacked = 0;
            }
            if !state.out.is_empty() {
                let out = std::mem::take(&mut state.out);
                sent += self.io.send(&out).await.map_err(Failure::Error)?;
            }
            if stream.done {
                break;
            }
        }
        let status = match (stream.reset, stream.status) {
            (Some(REFUSED_STREAM), None) => return Err(Failure::Stale),
            (Some(code), _) => {
                return Err(Failure::Error(format!(
                    "the server reset the request (HTTP/2 error code {code})"
                )));
            }
            (None, Some(status)) => status,
            (None, None) => return Err(Failure::Error("the response has no status".into())),
        };
        self.closed = self.state.goaway.is_some() || self.state.next_stream > LAST_STREAM;
        Ok(Reply {
            status,
            headers: stream.headers,
            body: stream.body,
            body_bytes: stream.body_bytes,
            first_byte: first_byte.unwrap_or(last_byte),
            last_byte,
            sent,
            received,
            head: None,
        })
    }
}

impl State {
    /// Adds DATA frames for as much of `body` as the windows allow, from `offset`.
    fn data(
        &mut self,
        out: &mut Vec<u8>,
        stream: &mut Stream,
        body: &[u8],
        mut offset: usize,
    ) -> usize {
        while offset < body.len() {
            let room = self
                .send_window
                .min(stream.window)
                .min(self.peer_frame as i64);
            if room <= 0 {
                break;
            }
            let n = (body.len() - offset).min(room as usize);
            let end = if offset + n == body.len() {
                END_STREAM
            } else {
                0
            };
            frame_head(out, n, DATA, end, stream.id);
            out.extend_from_slice(&body[offset..offset + n]);
            offset += n;
            self.send_window -= n as i64;
            stream.window -= n as i64;
        }
        offset
    }

    fn feed(&mut self, stream: &mut Stream, data: &[u8]) -> Result<(), String> {
        if self.partial.is_empty() {
            let used = self.frames(stream, data)?;
            self.partial.extend_from_slice(&data[used..]);
        } else {
            let mut joined = std::mem::take(&mut self.partial);
            joined.extend_from_slice(data);
            let used = self.frames(stream, &joined)?;
            joined.drain(..used);
            self.partial = joined;
        }
        Ok(())
    }

    /// Handles the complete frames at the start of `data`; returns how many bytes they took.
    fn frames(&mut self, stream: &mut Stream, data: &[u8]) -> Result<usize, String> {
        let mut used = 0;
        while data.len() - used >= 9 {
            let head = &data[used..used + 9];
            let length = u32::from_be_bytes([0, head[0], head[1], head[2]]) as usize;
            if length > FRAME_LIMIT {
                return Err(format!(
                    "the server sent a {length}-byte HTTP/2 frame (limit {FRAME_LIMIT})"
                ));
            }
            if data.len() - used - 9 < length {
                break;
            }
            let id = u32_at(&head[5..]) & LAST_STREAM;
            self.frame(
                stream,
                head[3],
                head[4],
                id,
                &data[used + 9..used + 9 + length],
            )?;
            used += 9 + length;
        }
        Ok(used)
    }

    fn frame(
        &mut self,
        stream: &mut Stream,
        kind: u8,
        flags: u8,
        id: u32,
        payload: &[u8],
    ) -> Result<(), String> {
        if let Some((block_stream, _, block)) = self.block.as_mut() {
            if kind != CONTINUATION || id != *block_stream {
                return Err("HTTP/2 header block interrupted".into());
            }
            block.extend_from_slice(payload);
            if flags & END_HEADERS != 0 {
                let (block_stream, end, block) = self.block.take().expect("block");
                self.header_block(stream, block_stream, end, &block)?;
            }
            return Ok(());
        }
        let own = id == stream.id && !stream.done;
        match kind {
            DATA => {
                if id == 0 {
                    return Err("HTTP/2 DATA on stream 0".into());
                }
                // Flow control counts the whole payload, padding included.
                self.unacked += payload.len() as u32;
                if own {
                    stream.seen = true;
                    if stream.status.is_none() {
                        return Err("HTTP/2 DATA before the response headers".into());
                    }
                    stream.unacked += payload.len() as u32;
                    let data = unpad(flags, payload)?;
                    stream.body_bytes += data.len() as u64;
                    if stream.keep && stream.body.len() < stream.mode.limit() {
                        stream.body.extend_from_slice(
                            &data[..data.len().min(stream.mode.limit() - stream.body.len())],
                        );
                    }
                    if flags & END_STREAM != 0 {
                        stream.done = true;
                    }
                }
            }
            HEADERS => {
                if id == 0 {
                    return Err("HTTP/2 HEADERS on stream 0".into());
                }
                let mut block = unpad(flags, payload)?;
                if flags & PRIORITY != 0 {
                    block = block.get(5..).ok_or("HTTP/2 HEADERS frame too short")?;
                }
                let end = flags & END_STREAM != 0;
                if flags & END_HEADERS != 0 {
                    self.header_block(stream, id, end, block)?;
                } else {
                    self.block = Some((id, end, block.to_vec()));
                }
            }
            RST_STREAM => {
                if payload.len() != 4 {
                    return Err("HTTP/2 RST_STREAM frame of the wrong size".into());
                }
                if own {
                    stream.seen = true;
                    stream.reset = Some(u32_at(payload));
                    stream.done = true;
                }
            }
            SETTINGS => {
                if id != 0 || !payload.len().is_multiple_of(6) {
                    return Err("invalid HTTP/2 SETTINGS frame".into());
                }
                if flags & ACK != 0 {
                    return Ok(());
                }
                for setting in payload.chunks(6) {
                    let value = u32_at(&setting[2..]);
                    match u16::from_be_bytes([setting[0], setting[1]]) {
                        0x1 => self.encoder.set_limit(value as usize),
                        0x4 => {
                            if value > LAST_STREAM {
                                return Err("HTTP/2 window size above the limit".into());
                            }
                            // A new initial window changes the window of the open stream too.
                            let delta = value as i64 - self.peer_window;
                            self.peer_window = value as i64;
                            if !stream.done {
                                stream.window += delta;
                            }
                        }
                        0x5 => {
                            if !(16_384..=16_777_215).contains(&value) {
                                return Err("invalid HTTP/2 frame size setting".into());
                            }
                            self.peer_frame = value as usize;
                        }
                        _ => {}
                    }
                }
                frame_head(&mut self.out, 0, SETTINGS, ACK, 0);
            }
            PUSH_PROMISE => return Err("the server pushed a response although push is off".into()),
            PING => {
                if id != 0 || payload.len() != 8 {
                    return Err("invalid HTTP/2 PING frame".into());
                }
                if flags & ACK == 0 {
                    frame_head(&mut self.out, 8, PING, ACK, 0);
                    self.out.extend_from_slice(payload);
                }
            }
            GOAWAY => {
                if payload.len() < 8 {
                    return Err("HTTP/2 GOAWAY frame too short".into());
                }
                let last = u32_at(payload) & LAST_STREAM;
                self.goaway = Some(self.goaway.map_or(last, |previous| previous.min(last)));
            }
            WINDOW_UPDATE => {
                if payload.len() != 4 {
                    return Err("HTTP/2 WINDOW_UPDATE frame of the wrong size".into());
                }
                let increment = (u32_at(payload) & LAST_STREAM) as i64;
                if id == 0 {
                    self.send_window += increment;
                } else if own {
                    stream.window += increment;
                }
            }
            CONTINUATION => return Err("HTTP/2 CONTINUATION without a header block".into()),
            _ => {} // PRIORITY and unknown frame types
        }
        Ok(())
    }

    fn header_block(
        &mut self,
        stream: &mut Stream,
        id: u32,
        end: bool,
        block: &[u8],
    ) -> Result<(), String> {
        // Every block is decoded, even for an old stream: the compression state depends on it.
        let decoded = self.decoder.decode(block)?;
        if id != stream.id || stream.done {
            return Ok(());
        }
        stream.seen = true;
        match (stream.status, decoded.status) {
            // An interim response (103 Early Hints and the like); the final one follows.
            (None, Some(code)) if code < 200 => {
                if end {
                    return Err("the response ended after an interim status".into());
                }
                return Ok(());
            }
            (None, Some(code)) => {
                stream.status = Some(code);
                stream.headers = decoded.headers;
                stream.keep = stream.mode.keeps(code);
            }
            (None, None) => return Err("HTTP/2 response without :status".into()),
            (Some(_), _) => {} // trailers
        }
        if end {
            stream.done = true;
        }
        Ok(())
    }
}

fn unpad(flags: u8, payload: &[u8]) -> Result<&[u8], String> {
    if flags & PADDED == 0 {
        return Ok(payload);
    }
    let (&pad, rest) = payload
        .split_first()
        .ok_or("HTTP/2 padded frame too short")?;
    rest.len()
        .checked_sub(pad as usize)
        .map(|n| &rest[..n])
        .ok_or_else(|| "HTTP/2 padding larger than the frame".into())
}
