//! A lean HTTP/1.1 connection.
//!
//! Socket read buffers are borrowed from the worker
//! thread's pool for the length of one read: only one connection on a thread is being read at
//! any instant, so a few buffers serve every connection. TLS sessions retain their own internal
//! buffers. The HTTP parser keeps bytes of its own
//! only while a response head is split across reads, and a body only when a request asked for it.

use bytes::Bytes;
use http::{HeaderMap, HeaderName, HeaderValue};
use rustls::pki_types::ServerName;
use std::cell::RefCell;
use std::future::Future;
use std::io::{self, BufRead, IoSlice, Write};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};
use std::time::Instant;
use tokio::io::{AsyncRead, ReadBuf};
use tokio::net::TcpStream;

/// Size of a pooled buffer: room for a full TLS record and more.
const BUFFER: usize = 64 * 1024;
const HEAD_LIMIT: usize = 64 * 1024;

/// Buffers shared by every connection of one worker thread.
#[derive(Default)]
pub struct Buffers {
    free: RefCell<Vec<Vec<u8>>>,
}

impl Buffers {
    pub fn take(&self) -> Vec<u8> {
        self.free
            .borrow_mut()
            .pop()
            .unwrap_or_else(|| vec![0; BUFFER])
    }

    pub fn put(&self, buffer: Vec<u8>) {
        let mut free = self.free.borrow_mut();
        if free.len() < 8 && buffer.len() == BUFFER {
            free.push(buffer);
        }
    }
}

pub enum Failure {
    /// A reused connection failed before a reply. Even a request with no body
    /// may already have reached the server, so replay depends on the method.
    ReusedConnection(String),
    Error(String),
}

impl From<String> for Failure {
    fn from(message: String) -> Failure {
        Failure::Error(message)
    }
}

pub struct Reply {
    pub status: u16,
    pub headers: HeaderMap,
    pub body: Vec<u8>,
    pub body_bytes: u64,
    pub first_byte: Instant,
    pub last_byte: Instant,
    /// Bytes on the wire, TLS framing included.
    pub sent: u64,
    pub received: u64,
    /// The response head exactly as received, when it was asked for.
    pub head: Option<String>,
}

pub struct LeanConn {
    tcp: TcpStream,
    tls: Option<Box<rustls::ClientConnection>>,
    pub closed: bool,
    used: bool,
}

/// `io::Write` over a non-blocking socket: reports `WouldBlock` instead of waiting.
struct TryWriter<'a>(&'a TcpStream);

/// Let rustls prepare for the next read without supplying bytes or signalling EOF.
struct PendingRead;

impl io::Read for PendingRead {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        Err(io::ErrorKind::WouldBlock.into())
    }
}

fn prepare_tls_for_idle(tls: &mut rustls::ClientConnection) {
    // rustls 0.23 shrinks an empty deframer buffer when preparing its next read.
    // Do that before pooling the connection, rather than retaining the last record's
    // allocation throughout think time. WouldBlock neither supplies data nor marks EOF;
    // any partial TLS record stays in rustls. This is a best-effort memory hint: a
    // future rustls version may retain the allocation without affecting correctness.
    let _ = tls.read_tls(&mut PendingRead);
}

impl Write for TryWriter<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0.try_write(data)
    }

    fn write_vectored(&mut self, data: &[IoSlice<'_>]) -> io::Result<usize> {
        self.0.try_write_vectored(data)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// One non-blocking read that does not consult tokio's readiness flag, which `try_read`
/// would, and which a short read has cleared. The socket stays with `tcp`.
fn read_now(tcp: &TcpStream, buffer: &mut [u8]) -> io::Result<usize> {
    #[cfg(unix)]
    let raw = {
        use std::os::fd::{AsRawFd, FromRawFd};
        // SAFETY: the descriptor stays open while `tcp` lives; `ManuallyDrop` never closes it.
        unsafe { std::net::TcpStream::from_raw_fd(tcp.as_raw_fd()) }
    };
    #[cfg(windows)]
    let raw = {
        use std::os::windows::io::{AsRawSocket, FromRawSocket};
        // SAFETY: as above.
        unsafe { std::net::TcpStream::from_raw_socket(tcp.as_raw_socket()) }
    };
    let raw = std::mem::ManuallyDrop::new(raw);
    io::Read::read(&mut &*raw, buffer)
}

impl LeanConn {
    /// Whether an idle socket is still usable. A server that hung up (FIN or RST, or a TLS
    /// close_notify) leaves the socket readable; so does data it was never asked for. Either
    /// way the connection must not be reused. What TLS itself sends between requests (a
    /// session ticket, a key update) is taken in and the connection stays. Costs no syscall
    /// until the reactor has reported the socket readable since the last read; a hang-up the
    /// reactor has not seen yet is caught by a retry for an idempotent request. A request that
    /// cannot be sent again (`probe`) always reads, so it also finds a hang-up that is in the
    /// kernel but not yet seen by the reactor.
    pub fn is_alive(&mut self, probe: bool) -> bool {
        // Nobody waits on an idle socket, so the no-op waker replaces nothing that matters.
        // Unconstrained: a spent task budget must not read as "nothing has arrived".
        let mut readiness =
            std::pin::pin!(tokio::task::unconstrained(std::future::poll_fn(|cx| self
                .tcp
                .poll_read_ready(cx))));
        if !probe
            && readiness
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop()))
                .is_pending()
        {
            return true;
        }
        let mut arrived = [0u8; 4096];
        loop {
            let read = if probe {
                read_now(&self.tcp, &mut arrived)
            } else {
                self.tcp.try_read(&mut arrived)
            };
            let n = match read {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return true,
                Err(_) | Ok(0) => return false,
                Ok(n) => n,
            };
            // Bytes on an idle plaintext connection answer no request.
            let Some(tls) = self.tls.as_mut() else {
                return false;
            };
            let mut slice = &arrived[..n];
            while !slice.is_empty() {
                if tls.read_tls(&mut slice).is_err() {
                    return false;
                }
                match tls.process_new_packets() {
                    Ok(state)
                        if state.plaintext_bytes_to_read() == 0 && !state.peer_has_closed() => {}
                    _ => return false,
                }
            }
        }
    }

    pub fn tls_version(&self) -> Option<std::borrow::Cow<'static, str>> {
        self.tls
            .as_ref()
            .and_then(|tls| tls.protocol_version())
            .map(tls_version_name)
    }

    /// Continue an already negotiated TLS connection without a second handshake.
    pub fn from_tls(tcp: TcpStream, session: rustls::ClientConnection) -> Self {
        Self {
            tcp,
            tls: Some(Box::new(session)),
            closed: false,
            used: false,
        }
    }

    pub async fn connect(
        tcp: TcpStream,
        tls: Option<(Arc<rustls::ClientConfig>, ServerName<'static>)>,
        buffers: &Buffers,
    ) -> Result<LeanConn, String> {
        let mut conn = LeanConn {
            tcp,
            tls: None,
            closed: false,
            used: false,
        };
        if let Some((config, name)) = tls {
            let host = name.to_str().into_owned();
            let session = rustls::ClientConnection::new(config, name)
                .map_err(|e| format!("TLS setup for {host} failed: {e}"))?;
            conn.tls = Some(Box::new(session));
            conn.handshake(buffers)
                .await
                .map_err(|e| format!("TLS handshake with {host} failed: {e}"))?;
        }
        Ok(conn)
    }

    async fn handshake(&mut self, buffers: &Buffers) -> Result<(), String> {
        loop {
            self.flush_tls().await?;
            let tls = self.tls.as_mut().expect("tls");
            if !tls.is_handshaking() {
                return Ok(());
            }
            self.tcp.readable().await.map_err(|e| e.to_string())?;
            let mut net = buffers.take();
            let read = self.tcp.try_read(&mut net);
            let result = match read {
                Ok(0) => Err("the server closed the connection".to_owned()),
                Ok(n) => {
                    let tls = self.tls.as_mut().expect("tls");
                    let mut slice = &net[..n];
                    let mut outcome = Ok(());
                    while !slice.is_empty() && outcome.is_ok() {
                        outcome = tls
                            .read_tls(&mut slice)
                            .map_err(|e| e.to_string())
                            .and_then(|_| {
                                tls.process_new_packets()
                                    .map(|_| ())
                                    .map_err(|e| e.to_string())
                            });
                    }
                    outcome
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(()),
                Err(e) => Err(e.to_string()),
            };
            buffers.put(net);
            result?;
        }
    }

    /// Sends whatever TLS has ready. Returns the bytes written.
    async fn flush_tls(&mut self) -> Result<u64, String> {
        let mut sent = 0;
        let Some(tls) = self.tls.as_mut() else {
            return Ok(0);
        };
        while tls.wants_write() {
            match tls.write_tls(&mut TryWriter(&self.tcp)) {
                Ok(n) => {
                    crate::startup::byte_sent();
                    sent += n as u64;
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    self.tcp.writable().await.map_err(|e| e.to_string())?
                }
                Err(e) => return Err(e.to_string()),
            }
        }
        Ok(sent)
    }

    /// Writes `head` and `body` together so requests with a body avoid an extra TLS record
    /// and syscall.
    async fn write_request(&mut self, mut head: &[u8], mut body: &[u8]) -> Result<u64, String> {
        let mut sent = 0;
        if self.tls.is_some() {
            const RECORD: usize = 16 * 1024;
            while !head.is_empty() || !body.is_empty() {
                let mut budget = RECORD;
                {
                    let tls = self.tls.as_mut().expect("tls");
                    let mut writer = tls.writer();
                    if !head.is_empty() {
                        let take = head.len().min(budget);
                        let n = writer.write(&head[..take]).map_err(|e| e.to_string())?;
                        head = &head[n..];
                        budget -= n;
                    }
                    if head.is_empty() && !body.is_empty() && budget > 0 {
                        let take = body.len().min(budget);
                        let n = writer.write(&body[..take]).map_err(|e| e.to_string())?;
                        body = &body[n..];
                    }
                }
                sent += self.flush_tls().await?;
            }
            return Ok(sent);
        }
        while !head.is_empty() || !body.is_empty() {
            let result = if !head.is_empty() && !body.is_empty() {
                self.tcp
                    .try_write_vectored(&[IoSlice::new(head), IoSlice::new(body)])
            } else if !head.is_empty() {
                self.tcp.try_write(head)
            } else {
                self.tcp.try_write(body)
            };
            match result {
                Ok(n) => {
                    crate::startup::byte_sent();
                    sent += n as u64;
                    if n <= head.len() {
                        head = &head[n..];
                    } else {
                        let rem = n - head.len();
                        head = &[];
                        body = &body[rem..];
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    self.tcp.writable().await.map_err(|e| e.to_string())?
                }
                Err(e) => return Err(e.to_string()),
            }
        }
        Ok(sent)
    }

    /// Sends one request and reads its response. `head` is the request line and headers.
    pub async fn exchange(
        &mut self,
        buffers: &Buffers,
        head: &[u8],
        body: &[u8],
        head_method: bool,
        mode: crate::http::BodyMode,
        capture: bool,
    ) -> Result<Reply, Failure> {
        let reused = self.used;
        self.used = true;
        self.closed = true; // until the response is complete and the connection is known to be reusable
        let mut sent = match self.write_request(head, body).await {
            Ok(n) => n,
            Err(e) if reused => return Err(Failure::ReusedConnection(e)),
            Err(e) => return Err(Failure::Error(e)),
        };

        let mut parser = Parser::new(head_method, mode);
        parser.capture = capture;
        let mut received = 0u64;
        loop {
            let read = match self
                .receive(buffers, &mut |plain, at| parser.feed_at(plain, at))
                .await
            {
                Ok(read) => read,
                Err(Received::Io(e)) => {
                    return Err(if reused && received == 0 {
                        Failure::ReusedConnection(e)
                    } else {
                        Failure::Error(e)
                    });
                }
                Err(Received::Data(e)) => return Err(Failure::Error(e)),
            };
            received += read.bytes;
            sent += read.sent;
            if read.eof && !parser.done() {
                if reused && parser.first_byte.is_none() {
                    return Err(Failure::ReusedConnection(
                        "the server closed the connection before replying to the request".into(),
                    ));
                }
                parser.end_of_stream()?;
            }
            if parser.done() {
                self.closed = read.eof || !parser.keep_alive;
                if !self.closed
                    && let Some(tls) = self.tls.as_mut()
                {
                    prepare_tls_for_idle(tls);
                }
                return Ok(Reply {
                    status: parser.status,
                    headers: parser.headers.take().unwrap_or_default(),
                    head: parser.raw_head.take(),
                    body: std::mem::take(&mut parser.body),
                    body_bytes: parser.body_bytes,
                    first_byte: parser.first_byte.unwrap_or(read.at).min(read.at),
                    last_byte: read.at,
                    sent,
                    received,
                });
            }
        }
    }

    /// Waits for data, reads what has arrived and hands the plaintext to `feed`, in pieces.
    pub async fn receive(
        &mut self,
        buffers: &Buffers,
        feed: &mut dyn FnMut(&[u8], Instant) -> Result<(), String>,
    ) -> Result<Arrived, Received> {
        // The buffer is borrowed inside one poll only and handed back before returning
        // `Pending`, so a waiting connection holds none. `poll_read` clears readiness
        // after a short read; `try_read` would leave it set and cost a read that fails
        // with `EAGAIN` on the next check.
        let tcp = &mut self.tcp;
        let read = std::future::poll_fn(|cx| {
            let mut net = buffers.take();
            let mut buf = ReadBuf::new(&mut net);
            match Pin::new(&mut *tcp).poll_read(cx, &mut buf) {
                Poll::Ready(Ok(())) => {
                    let n = buf.filled().len();
                    Poll::Ready(Ok((net, n)))
                }
                Poll::Ready(Err(e)) => {
                    buffers.put(net);
                    Poll::Ready(Err(e))
                }
                Poll::Pending => {
                    buffers.put(net);
                    Poll::Pending
                }
            }
        })
        .await;
        let (net, n) = match read {
            Ok(read) => read,
            Err(e) => return Err(Received::Io(e.to_string())),
        };
        let at = Instant::now();
        let mut eof = n == 0;
        let fed = match self.tls.as_mut() {
            None => feed(&net[..n], at),
            Some(tls) => {
                let mut slice = &net[..n];
                let mut outcome = Ok(());
                'records: while outcome.is_ok() {
                    if !slice.is_empty() {
                        outcome = tls
                            .read_tls(&mut slice)
                            .map_err(|e| e.to_string())
                            .and_then(|_| {
                                tls.process_new_packets()
                                    .map(|_| ())
                                    .map_err(|e| e.to_string())
                            });
                    }
                    loop {
                        // Feed authenticated plaintext directly to the parser before
                        // consuming it. No response data is cached or reused.
                        let mut reader = tls.reader();
                        match reader.fill_buf() {
                            Ok([]) => {
                                eof = true;
                                break 'records;
                            }
                            Ok(plain) => {
                                let consumed = plain.len();
                                outcome = feed(plain, at);
                                reader.consume(consumed);
                            }
                            Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                            Err(e) => outcome = Err(e.to_string()),
                        }
                        if outcome.is_err() {
                            break;
                        }
                    }
                    if slice.is_empty() {
                        break;
                    }
                }
                outcome
            }
        };
        buffers.put(net);
        fed.map_err(Received::Data)?;
        let sent = if self.tls.as_ref().is_some_and(|tls| tls.wants_write()) {
            self.flush_tls().await.map_err(Received::Io)?
        } else {
            0
        };
        Ok(Arrived {
            bytes: n as u64,
            sent,
            eof,
            at,
        })
    }
}

/// One read: bytes on the wire, bytes TLS had to send back, end of stream, and when.
pub struct Arrived {
    pub bytes: u64,
    pub sent: u64,
    pub eof: bool,
    pub at: Instant,
}

pub enum Received {
    /// The socket failed.
    Io(String),
    /// What arrived could not be decrypted or understood.
    Data(String),
}

enum Framing {
    Head,
    Length(u64),
    Chunked(Chunk),
    UntilClose,
    Done,
}

enum Chunk {
    Size(u64),
    Extension(u64),
    SizeEnd(u64),
    Data(u64),
    DataCr,
    DataLf,
    /// Trailer lines after the last chunk; the value is the length of the current line.
    Trailer(usize),
}

/// Incremental parser of one HTTP/1.1 response.
struct Parser {
    framing: Framing,
    /// A response head that did not arrive in one read.
    partial: Vec<u8>,
    status: u16,
    headers: Option<HeaderMap>,
    keep_alive: bool,
    head_method: bool,
    want_body: bool,
    /// Most body bytes to keep.
    limit: usize,
    mode: crate::http::BodyMode,
    body: Vec<u8>,
    body_bytes: u64,
    first_byte: Option<Instant>,
    /// Keep the response head as text, for showing what came over the wire.
    capture: bool,
    raw_head: Option<String>,
}

impl Parser {
    fn new(head_method: bool, mode: crate::http::BodyMode) -> Parser {
        Parser {
            framing: Framing::Head,
            partial: Vec::new(),
            status: 0,
            headers: None,
            keep_alive: true,
            head_method,
            want_body: false,
            limit: crate::http::BODY_LIMIT,
            mode,
            body: Vec::new(),
            body_bytes: 0,
            first_byte: None,
            capture: false,
            raw_head: None,
        }
    }

    fn done(&self) -> bool {
        matches!(self.framing, Framing::Done)
    }

    fn end_of_stream(&mut self) -> Result<(), String> {
        match self.framing {
            Framing::UntilClose => {
                self.framing = Framing::Done;
                Ok(())
            }
            Framing::Done => Ok(()),
            _ => Err("the server closed the connection before the response was complete".into()),
        }
    }

    fn keep(&mut self, data: &[u8]) {
        self.body_bytes += data.len() as u64;
        if self.want_body && self.body.len() < self.limit {
            self.body
                .extend_from_slice(&data[..data.len().min(self.limit - self.body.len())]);
        }
    }

    #[cfg(test)]
    fn feed(&mut self, data: &[u8]) -> Result<(), String> {
        self.feed_at(data, Instant::now())
    }

    fn feed_at(&mut self, mut data: &[u8], at: Instant) -> Result<(), String> {
        if self.first_byte.is_none() && !data.is_empty() {
            self.first_byte = Some(at);
        }
        while !data.is_empty() {
            match &mut self.framing {
                Framing::Done => return Ok(()),
                Framing::Head => {
                    if !self.partial.is_empty() {
                        self.partial.extend_from_slice(data);
                        let joined = std::mem::take(&mut self.partial);
                        return match self.head(&joined)? {
                            Some(used) => self.feed_at(&joined[used..], at),
                            None => {
                                self.partial = joined;
                                Ok(())
                            }
                        };
                    }
                    match self.head(data)? {
                        Some(used) => data = &data[used..],
                        None => {
                            self.partial.extend_from_slice(data);
                            return Ok(());
                        }
                    }
                }
                Framing::Length(left) => {
                    let take = (*left).min(data.len() as u64) as usize;
                    *left -= take as u64;
                    if *left == 0 {
                        self.framing = Framing::Done;
                    }
                    self.keep(&data[..take]);
                    data = &data[take..];
                }
                Framing::UntilClose => {
                    self.keep(data);
                    return Ok(());
                }
                Framing::Chunked(state) => {
                    let byte = data[0];
                    match state {
                        Chunk::Size(size) => match byte {
                            b'0'..=b'9' | b'a'..=b'f' | b'A'..=b'F' => {
                                let digit = (byte as char).to_digit(16).unwrap_or(0) as u64;
                                *size = size
                                    .checked_mul(16)
                                    .and_then(|s| s.checked_add(digit))
                                    .ok_or("a chunk size is too large")?;
                                data = &data[1..];
                            }
                            b';' | b' ' | b'\t' => {
                                *state = Chunk::Extension(*size);
                                data = &data[1..];
                            }
                            b'\r' => {
                                *state = Chunk::SizeEnd(*size);
                                data = &data[1..];
                            }
                            _ => return Err("the chunked body is damaged".into()),
                        },
                        Chunk::Extension(size) => {
                            if byte == b'\r' {
                                *state = Chunk::SizeEnd(*size);
                            }
                            data = &data[1..];
                        }
                        Chunk::SizeEnd(size) => {
                            if byte != b'\n' {
                                return Err("the chunked body is damaged".into());
                            }
                            *state = if *size == 0 {
                                Chunk::Trailer(0)
                            } else {
                                Chunk::Data(*size)
                            };
                            data = &data[1..];
                        }
                        Chunk::Data(left) => {
                            let take = (*left).min(data.len() as u64) as usize;
                            *left -= take as u64;
                            if *left == 0 {
                                *state = Chunk::DataCr;
                            }
                            self.keep(&data[..take]);
                            data = &data[take..];
                        }
                        Chunk::DataCr | Chunk::DataLf => {
                            let expected = if matches!(state, Chunk::DataCr) {
                                b'\r'
                            } else {
                                b'\n'
                            };
                            if byte != expected {
                                return Err("the chunked body is damaged".into());
                            }
                            *state = if matches!(state, Chunk::DataCr) {
                                Chunk::DataLf
                            } else {
                                Chunk::Size(0)
                            };
                            data = &data[1..];
                        }
                        Chunk::Trailer(line) => {
                            match byte {
                                b'\n' if *line == 0 => self.framing = Framing::Done,
                                b'\n' => *line = 0,
                                b'\r' => {}
                                _ => *line += 1,
                            }
                            data = &data[1..];
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// Parses a response head. Returns how many bytes it took, or `None` when it is not
    /// complete yet.
    fn head(&mut self, data: &[u8]) -> Result<Option<usize>, String> {
        let mut storage = [httparse::EMPTY_HEADER; 96];
        let mut response = httparse::Response::new(&mut storage);
        let used = match response
            .parse(data)
            .map_err(|e| format!("the response is not valid HTTP: {e}"))?
        {
            httparse::Status::Complete(used) => used,
            httparse::Status::Partial if data.len() > HEAD_LIMIT => {
                return Err("the response headers are larger than 64 KB".into());
            }
            httparse::Status::Partial => return Ok(None),
        };
        let status = response.code.unwrap_or(0);
        if (100..200).contains(&status) && status != 101 {
            // Interim response (100 Continue, 103 Early Hints): the real one follows.
            return Ok(Some(used));
        }
        let mut headers = HeaderMap::with_capacity(response.headers.len());
        let head_bytes = if response.headers.is_empty() {
            Bytes::new()
        } else {
            Bytes::copy_from_slice(&data[..used])
        };
        let base_ptr = data.as_ptr() as usize;
        let mut length = None;
        let mut chunked = false;
        let mut keep_alive = response.version == Some(1);
        for header in response.headers.iter() {
            let Ok(name) = HeaderName::from_bytes(header.name.as_bytes()) else {
                continue;
            };
            let val_slice = if header.value.is_empty() {
                Bytes::new()
            } else {
                let offset = header.value.as_ptr() as usize - base_ptr;
                head_bytes.slice(offset..offset + header.value.len())
            };
            let Ok(value) = HeaderValue::from_maybe_shared(val_slice) else {
                continue;
            };
            if name == http::header::CONTENT_LENGTH {
                length = std::str::from_utf8(header.value)
                    .ok()
                    .and_then(|v| v.trim().parse::<u64>().ok());
            } else if name == http::header::TRANSFER_ENCODING {
                chunked = header
                    .value
                    .windows(7)
                    .any(|w| w.eq_ignore_ascii_case(b"chunked"));
            } else if name == http::header::CONNECTION {
                if header
                    .value
                    .windows(5)
                    .any(|w| w.eq_ignore_ascii_case(b"close"))
                {
                    keep_alive = false;
                } else if header
                    .value
                    .windows(10)
                    .any(|w| w.eq_ignore_ascii_case(b"keep-alive"))
                {
                    keep_alive = true;
                }
            }
            headers.append(name, value);
        }
        if self.capture {
            self.raw_head = Some(String::from_utf8_lossy(&data[..used]).into_owned());
        }
        self.status = status;
        self.want_body = self.mode.keeps(status);
        self.limit = self.mode.limit(&headers);
        self.headers = Some(headers);
        self.keep_alive = keep_alive;
        self.framing = if self.head_method || status == 204 || status == 304 {
            Framing::Done
        } else if chunked {
            Framing::Chunked(Chunk::Size(0))
        } else {
            match length {
                Some(0) => Framing::Done,
                Some(n) => {
                    if self.want_body {
                        let cap = (n as usize).min(self.limit);
                        if cap > 0 {
                            self.body.reserve(cap);
                        }
                    }
                    Framing::Length(n)
                }
                None => {
                    self.keep_alive = false;
                    Framing::UntilClose
                }
            }
        };
        Ok(Some(used))
    }
}

pub(crate) fn tls_version_name(version: rustls::ProtocolVersion) -> std::borrow::Cow<'static, str> {
    use std::borrow::Cow;
    match version {
        rustls::ProtocolVersion::TLSv1_3 => Cow::Borrowed("TLSv1_3"),
        rustls::ProtocolVersion::TLSv1_2 => Cow::Borrowed("TLSv1_2"),
        rustls::ProtocolVersion::TLSv1_1 => Cow::Borrowed("TLSv1_1"),
        rustls::ProtocolVersion::TLSv1_0 => Cow::Borrowed("TLSv1_0"),
        other => Cow::Owned(format!("{other:?}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_tls_read_preserves_partial_records_plaintext_and_future_reads() {
        use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
        let cert = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
        for version in [&rustls::version::TLS13, &rustls::version::TLS12] {
            for split in [0, 1, 4, 5, 100, 16383, 16420, 20000] {
                let provider = Arc::new(rustls::crypto::ring::default_provider());
                let mut roots = rustls::RootCertStore::empty();
                roots.add(cert.cert.der().clone()).unwrap();
                let client_config = rustls::ClientConfig::builder_with_provider(provider.clone())
                    .with_protocol_versions(&[version])
                    .unwrap()
                    .with_root_certificates(roots)
                    .with_no_client_auth();
                let server_config = rustls::ServerConfig::builder_with_provider(provider)
                    .with_protocol_versions(&[version])
                    .unwrap()
                    .with_no_client_auth()
                    .with_single_cert(
                        vec![cert.cert.der().clone()],
                        PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(
                            cert.signing_key.serialize_der(),
                        )),
                    )
                    .unwrap();
                let mut client = rustls::ClientConnection::new(
                    Arc::new(client_config),
                    "localhost".try_into().unwrap(),
                )
                .unwrap();
                let mut server = rustls::ServerConnection::new(Arc::new(server_config)).unwrap();
                for _ in 0..10 {
                    let mut wire = Vec::new();
                    while client.wants_write() {
                        client.write_tls(&mut wire).unwrap();
                    }
                    let mut input = wire.as_slice();
                    while !input.is_empty() {
                        server.read_tls(&mut input).unwrap();
                        server.process_new_packets().unwrap();
                    }
                    let mut wire = Vec::new();
                    while server.wants_write() {
                        server.write_tls(&mut wire).unwrap();
                    }
                    let mut input = wire.as_slice();
                    while !input.is_empty() {
                        client.read_tls(&mut input).unwrap();
                        client.process_new_packets().unwrap();
                    }
                    if !client.is_handshaking() && !server.is_handshaking() && !client.wants_write()
                    {
                        break;
                    }
                }
                assert!(!client.is_handshaking() && !server.is_handshaking());
                // A partial post-handshake message must survive too.
                if version.version == rustls::ProtocolVersion::TLSv1_3 {
                    server.refresh_traffic_keys().unwrap();
                }
                for round in 0..2 {
                    let body = vec![b'a' + round; 32768];
                    server.writer().write_all(&body).unwrap();
                    let mut wire = Vec::new();
                    while server.wants_write() {
                        server.write_tls(&mut wire).unwrap();
                    }
                    let (first, rest) = wire.split_at(split);
                    for part in [first, rest] {
                        let mut input = part;
                        while !input.is_empty() {
                            client.read_tls(&mut input).unwrap();
                            client.process_new_packets().unwrap();
                        }
                        prepare_tls_for_idle(&mut client);
                        prepare_tls_for_idle(&mut client);
                    }
                    let mut received = Vec::new();
                    loop {
                        let mut reader = client.reader();
                        match reader.fill_buf() {
                            Ok(bytes) => {
                                assert!(!bytes.is_empty(), "idle hint must not signal EOF");
                                let n = bytes.len();
                                received.extend_from_slice(bytes);
                                reader.consume(n);
                            }
                            Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                            Err(e) => panic!("{e}"),
                        }
                    }
                    assert_eq!(received, body);
                    prepare_tls_for_idle(&mut client);
                }
            }
        }
    }

    const REQUEST: &[u8] = b"GET / HTTP/1.1\r\nHost: x\r\n\r\n";
    const REPLY: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello";

    fn read_head(from: &mut impl std::io::Read) {
        let mut head = Vec::new();
        let mut byte = [0];
        while !head.ends_with(b"\r\n\r\n") {
            from.read_exact(&mut byte).unwrap();
            head.push(byte[0]);
        }
    }

    /// A plaintext server that runs `script` on its first connection.
    fn plain_server(
        script: impl FnOnce(std::net::TcpStream) + Send + 'static,
    ) -> std::net::SocketAddr {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || script(listener.accept().unwrap().0));
        addr
    }

    fn pause() -> tokio::time::Sleep {
        // Long enough for the reactor to see what the server did.
        tokio::time::sleep(std::time::Duration::from_millis(150))
    }

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
    }

    /// Whether the reactor has reported the socket readable since the last read.
    fn reported_readable(conn: &mut LeanConn) -> bool {
        conn.tcp
            .poll_read_ready(&mut Context::from_waker(Waker::noop()))
            .is_ready()
    }

    async fn request(conn: &mut LeanConn, buffers: &Buffers) -> Reply {
        match conn
            .exchange(
                buffers,
                REQUEST,
                b"",
                false,
                crate::http::BodyMode::Keep,
                false,
            )
            .await
        {
            Ok(reply) => reply,
            Err(_) => panic!("the exchange failed"),
        }
    }

    async fn plain_conn(addr: std::net::SocketAddr, buffers: &Buffers) -> LeanConn {
        let tcp = TcpStream::connect(addr).await.unwrap();
        LeanConn::connect(tcp, None, buffers).await.unwrap()
    }

    #[test]
    fn an_idle_connection_is_reusable_after_a_short_read() {
        let addr = plain_server(|mut socket| {
            read_head(&mut socket);
            socket.write_all(REPLY).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(500));
        });
        runtime().block_on(async {
            let buffers = Buffers::default();
            let mut conn = plain_conn(addr, &buffers).await;
            let reply = request(&mut conn, &buffers).await;
            assert_eq!((reply.status, reply.body.as_slice()), (200, &b"hello"[..]));
            // These selectors clear readiness on a short read, avoiding the idle probe.
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            assert!(!reported_readable(&mut conn));
            assert!(conn.is_alive(false));
            assert!(!reported_readable(&mut conn));
        });
    }

    #[test]
    fn a_reply_in_small_pieces_is_read_whole_and_leaves_the_connection_idle() {
        let addr = plain_server(|mut socket| {
            for _ in 0..2 {
                read_head(&mut socket);
                for piece in [&REPLY[..10], &REPLY[10..40], &REPLY[40..]] {
                    socket.write_all(piece).unwrap();
                    std::thread::sleep(std::time::Duration::from_millis(30));
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(300));
        });
        runtime().block_on(async {
            let buffers = Buffers::default();
            let mut conn = plain_conn(addr, &buffers).await;
            for _ in 0..2 {
                assert!(conn.is_alive(false));
                let reply = request(&mut conn, &buffers).await;
                assert_eq!((reply.status, reply.body.as_slice()), (200, &b"hello"[..]));
                assert_eq!(reply.received, REPLY.len() as u64);
                assert!(conn.is_alive(false));
            }
            assert!(buffers.free.borrow().len() <= 8);
        });
    }

    #[test]
    fn an_idle_plain_connection_the_server_closed_is_not_alive() {
        let addr = plain_server(|mut socket| {
            read_head(&mut socket);
            socket.write_all(REPLY).unwrap();
        });
        runtime().block_on(async {
            let buffers = Buffers::default();
            let mut conn = plain_conn(addr, &buffers).await;
            request(&mut conn, &buffers).await;
            pause().await;
            assert!(!conn.is_alive(false));
        });
    }

    #[test]
    fn bytes_nobody_asked_for_make_an_idle_plain_connection_not_alive() {
        let addr = plain_server(|mut socket| {
            read_head(&mut socket);
            socket.write_all(REPLY).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(50));
            socket.write_all(b"x").unwrap();
            std::thread::sleep(std::time::Duration::from_millis(500));
        });
        runtime().block_on(async {
            let buffers = Buffers::default();
            let mut conn = plain_conn(addr, &buffers).await;
            request(&mut conn, &buffers).await;
            assert!(conn.is_alive(false));
            pause().await;
            assert!(!conn.is_alive(false));
        });
    }

    #[test]
    fn a_probe_finds_a_hang_up_the_reactor_has_not_seen_yet() {
        let (close, hang_up) = std::sync::mpsc::channel::<()>();
        let addr = plain_server(move |mut socket| {
            read_head(&mut socket);
            socket.write_all(REPLY).unwrap();
            hang_up.recv().unwrap();
        });
        runtime().block_on(async {
            let buffers = Buffers::default();
            let mut conn = plain_conn(addr, &buffers).await;
            request(&mut conn, &buffers).await;
            // Level-triggered selectors can retain readiness after a short read.
            // Drain that flag while the peer is known to be open.
            assert!(conn.is_alive(false));
            assert!(!reported_readable(&mut conn));
            close.send(()).unwrap();
            // The kernel may deliver the loopback FIN after the peer's close returns.
            // Keep the reactor stopped while polling for it through the real socket.
            let deadline = Instant::now() + std::time::Duration::from_secs(5);
            while conn.is_alive(true) {
                assert!(Instant::now() < deadline, "a real read should see the FIN");
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            assert!(conn.is_alive(false), "the reactor has reported nothing yet");
        });
    }

    /// A TLS 1.3 server that runs `script` on its first connection, after the handshake.
    fn tls_server(
        script: impl FnOnce(rustls::StreamOwned<rustls::ServerConnection, std::net::TcpStream>)
        + Send
        + 'static,
    ) -> (std::net::SocketAddr, Arc<rustls::ClientConfig>) {
        use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
        let cert = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let mut roots = rustls::RootCertStore::empty();
        roots.add(cert.cert.der().clone()).unwrap();
        let client = rustls::ClientConfig::builder_with_provider(provider.clone())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();
        let server = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![cert.cert.der().clone()],
                PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(cert.signing_key.serialize_der())),
            )
            .unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let tcp = listener.accept().unwrap().0;
            let conn = rustls::ServerConnection::new(Arc::new(server)).unwrap();
            script(rustls::StreamOwned::new(conn, tcp));
        });
        (addr, Arc::new(client))
    }

    async fn tls_conn(
        addr: std::net::SocketAddr,
        config: Arc<rustls::ClientConfig>,
        buffers: &Buffers,
    ) -> LeanConn {
        let tcp = TcpStream::connect(addr).await.unwrap();
        let name = ServerName::try_from("localhost").unwrap();
        LeanConn::connect(tcp, Some((config, name)), buffers)
            .await
            .unwrap()
    }

    #[test]
    fn an_idle_tls_connection_the_server_closed_is_not_alive() {
        for notify in [true, false] {
            let (addr, config) = tls_server(move |mut stream| {
                read_head(&mut stream);
                stream.write_all(REPLY).unwrap();
                if notify {
                    stream.conn.send_close_notify();
                }
                stream.flush().unwrap();
                // Dropped: a FIN, after the close_notify when there was one.
            });
            runtime().block_on(async {
                let buffers = Buffers::default();
                let mut conn = tls_conn(addr, config, &buffers).await;
                request(&mut conn, &buffers).await;
                pause().await;
                assert!(!conn.is_alive(false), "close_notify: {notify}");
            });
        }
    }

    #[test]
    fn a_tls_key_update_while_idle_keeps_the_connection() {
        let (addr, config) = tls_server(|mut stream| {
            for _ in 0..2 {
                read_head(&mut stream);
                stream.write_all(REPLY).unwrap();
                stream.flush().unwrap();
                // Apart from the reply, or the client reads both in one go.
                std::thread::sleep(std::time::Duration::from_millis(50));
                stream.conn.refresh_traffic_keys().unwrap();
                stream.flush().unwrap();
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        });
        runtime().block_on(async {
            let buffers = Buffers::default();
            let mut conn = tls_conn(addr, config, &buffers).await;
            request(&mut conn, &buffers).await;
            pause().await;
            assert!(
                reported_readable(&mut conn),
                "the update should have arrived"
            );
            assert!(conn.is_alive(false));
            // The check took the update in and cleared readiness again.
            assert!(!reported_readable(&mut conn));
            let reply = request(&mut conn, &buffers).await;
            assert_eq!(reply.body.as_slice(), b"hello");
        });
    }

    fn parse(pieces: &[&[u8]]) -> Parser {
        let mut parser = Parser::new(false, crate::http::BodyMode::Keep);
        for piece in pieces {
            parser.feed(piece).unwrap();
        }
        parser
    }

    #[test]
    fn error_preview_counts_every_byte_and_preserves_encoded_input() {
        let body = vec![b'x'; crate::http::DIAGNOSTIC_LIMIT + 256];
        for (encoding, expected) in [
            ("", crate::http::DIAGNOSTIC_LIMIT + 1),
            ("Content-Encoding: gzip\r\n", body.len()),
        ] {
            let mut parser = Parser::new(false, crate::http::BodyMode::ErrorPreview);
            let head = format!(
                "HTTP/1.1 200 OK\r\n{encoding}Content-Length: {}\r\n\r\n",
                body.len()
            );
            parser.feed(head.as_bytes()).unwrap();
            parser.feed(&body).unwrap();
            assert!(parser.done());
            assert_eq!(parser.body_bytes, body.len() as u64);
            assert_eq!(parser.body.len(), expected);
        }
    }

    #[test]
    fn content_length_body_in_one_read() {
        let p = parse(&[b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nX-A: b\r\n\r\nhello"]);
        assert!(p.done() && p.keep_alive);
        assert_eq!((p.status, &p.body[..]), (200, &b"hello"[..]));
        assert_eq!(p.headers.unwrap()["x-a"], "b");
    }

    #[test]
    fn head_and_body_split_at_every_byte() {
        let whole = b"HTTP/1.1 201 Created\r\nTransfer-Encoding: chunked\r\n\r\n4;x=y\r\nWiki\r\n6\r\npedia \r\n0\r\nTrailer: 1\r\n\r\n";
        for cut in 1..whole.len() {
            let p = parse(&[&whole[..cut], &whole[cut..]]);
            assert!(p.done(), "cut at {cut}");
            assert_eq!(
                (p.status, &p.body[..]),
                (201, &b"Wikipedia "[..]),
                "cut at {cut}"
            );
        }
        let bytes: Vec<&[u8]> = whole.chunks(1).collect();
        assert_eq!(&parse(&bytes).body[..], b"Wikipedia ");
    }

    #[test]
    fn interim_response_is_skipped_and_close_is_honoured() {
        let p = parse(&[b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 404 Not Found\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"]);
        assert!(p.done() && !p.keep_alive);
        assert_eq!(p.status, 404);
    }

    #[test]
    fn body_without_length_ends_with_the_connection() {
        let mut p = parse(&[b"HTTP/1.0 200 OK\r\n\r\npart one, ", b"part two"]);
        assert!(!p.done());
        p.end_of_stream().unwrap();
        assert!(p.done() && !p.keep_alive);
        assert_eq!(&p.body[..], b"part one, part two");
        let mut cut = parse(&[b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nshort"]);
        assert!(cut.end_of_stream().is_err());
    }
}
