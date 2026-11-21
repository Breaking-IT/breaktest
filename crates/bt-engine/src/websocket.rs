//! One reader/writer task per VU-owned WebSocket. Only this task touches the wire:
//! a write and installation of its reply matcher happen before the next read.
use crate::metrics::{Kind, Recorder, Sample};
use crate::udp::Datagram;
use bt_plan::duration::Dur;
use bytes::Bytes;
use futures_util::SinkExt;
use serde::Deserialize;
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    io,
    rc::Rc,
    time::Duration,
};
use tokio::{
    sync::{mpsc, oneshot},
    task::JoinHandle,
    time::{Instant, timeout_at},
};
use yawc::{Frame, close::CloseCode, frame::OpCode};

const MIB: usize = 1024 * 1024;
const MAX_SOCKETS: usize = 64;
const MAX_WAITS: usize = 64;

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    Connect,
    Send,
    Receive,
    Close,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Pattern {
    Contains(String),
    Exact(String),
    Regex(String),
    Binary(Vec<u8>),
}

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum ExistingSessionAction {
    #[default]
    Reconnect,
    Reuse,
    Fail,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Operation {
    pub action: Action,
    pub socket_id: String,
    pub name: Option<String>,
    pub url: Option<String>,
    pub timeout: Option<Dur>,
    #[serde(default)]
    pub compression: bool,
    #[serde(default)]
    existing_session_action: ExistingSessionAction,
    #[serde(default)]
    headers: HashMap<String, String>,
    wait_for_response: Option<bool>,
    #[serde(rename = "match")]
    pattern: Option<Pattern>,
    count_incoming: Option<bool>,
    incoming_sample_name: Option<String>,
    #[serde(default)]
    handlers: Vec<Pattern>,
    generation: Option<u64>,
    pub id: Option<String>,
    #[serde(skip)]
    pub payload: Bytes,
    #[serde(skip)]
    pub binary: bool,
    #[serde(skip)]
    pub discard: bool,
    #[serde(skip)]
    pub read_once: bool,
}
impl Operation {
    fn deadline(&self) -> io::Result<Instant> {
        Instant::now()
            .checked_add(self.timeout.map_or(Duration::from_secs(10), |d| d.0))
            .ok_or_else(|| io::Error::other("invalid WebSocket timeout"))
    }

    pub fn label(&self) -> &str {
        self.name.as_deref().unwrap_or(match self.action {
            Action::Connect => "WS Connect",
            Action::Send => "WS Send",
            Action::Receive => "WS Receive",
            Action::Close => "WS Close",
        })
    }
}
enum Matcher {
    Data,
    Text(String, bool),
    Regex(regex::Regex),
    Binary(Bytes),
    Close,
}
impl Matcher {
    fn compile(p: Option<&Pattern>) -> io::Result<Self> {
        Ok(match p {
            None => Self::Data,
            Some(Pattern::Contains(s)) => Self::Text(s.clone(), false),
            Some(Pattern::Exact(s)) => Self::Text(s.clone(), true),
            Some(Pattern::Regex(s)) => Self::Regex(regex::Regex::new(s).map_err(io::Error::other)?),
            Some(Pattern::Binary(b)) => Self::Binary(Bytes::copy_from_slice(b)),
        })
    }
    fn accepts(&self, f: &Frame) -> bool {
        let data = f.payload();
        match self {
            Self::Data => matches!(f.opcode(), OpCode::Text | OpCode::Binary),
            Self::Text(s, exact) => {
                f.opcode() == OpCode::Text
                    && if *exact {
                        data.as_ref() == s.as_bytes()
                    } else {
                        memchr::memmem::find(data, s.as_bytes()).is_some()
                    }
            }
            Self::Regex(re) => {
                f.opcode() == OpCode::Text
                    && std::str::from_utf8(data).is_ok_and(|s| re.is_match(s))
            }
            Self::Binary(b) => {
                f.opcode() == OpCode::Binary && memchr::memmem::find(data, b).is_some()
            }
            Self::Close => f.opcode() == OpCode::Close,
        }
    }
}

type Reply = oneshot::Sender<io::Result<Option<Bytes>>>;
struct Pending {
    matcher: Matcher,
    reply: Reply,
    deadline: Option<Instant>,
}
fn prune(readers: &mut Vec<Pending>) {
    readers.retain(|p| {
        !p.reply.is_closed() && p.deadline.is_none_or(|deadline| deadline > Instant::now())
    });
}
#[derive(Default)]
struct Inbox {
    frames: VecDeque<Frame>,
    bytes: usize,
    missed: bool,
    /// Overflowed: nothing is kept until a receive asks for this queue again, so a
    /// queue the script never reads holds no memory for the rest of the run.
    idle: bool,
    readers: Vec<Pending>,
}
impl Inbox {
    fn push(&mut self, frame: &Frame) {
        prune(&mut self.readers);
        if let Some(i) = self.readers.iter().position(|p| p.matcher.accepts(frame)) {
            let _ = self
                .readers
                .remove(i)
                .reply
                .send(Ok(Some(frame.payload().clone())));
            return;
        }
        if self.idle {
            return;
        }
        self.bytes += frame.payload().len();
        self.frames.push_back(frame.clone());
        if self.frames.len() > 64 || self.bytes > 4 * MIB {
            self.frames = VecDeque::new();
            self.bytes = 0;
            self.missed = true;
            self.idle = true;
        }
    }
    fn receive(&mut self, p: Pending, terminal: bool) {
        prune(&mut self.readers);
        self.idle = false;
        if std::mem::take(&mut self.missed) {
            let _ = p
                .reply
                .send(Err(io::Error::other("WebSocket receive queue overflowed")));
        } else if let Some(i) = self.frames.iter().position(|f| p.matcher.accepts(f)) {
            let bytes = self.frames.remove(i).unwrap().into_payload();
            self.bytes -= bytes.len();
            let _ = p.reply.send(Ok(Some(bytes)));
        } else if terminal {
            let result = if p.deadline.is_none() {
                Ok(None)
            } else {
                Err(disconnected())
            };
            let _ = p.reply.send(result);
        } else if self.readers.len() >= MAX_WAITS {
            let _ = p
                .reply
                .send(Err(io::Error::other("too many pending WebSocket receives")));
        } else {
            self.readers.push(p);
        }
    }
}
struct Command {
    frame: Option<Frame>,
    matcher: Option<Matcher>,
    reply: Reply,
    deadline: Option<Instant>,
    sent: Option<Rc<Cell<usize>>>,
    handler: Option<usize>,
}

fn receive(cmd: Command, inbox: &mut Inbox, handlers: &mut [(Matcher, Inbox)], terminal: bool) {
    let queue = match cmd.handler {
        Some(index) => handlers.get_mut(index).map(|(_, queue)| queue),
        None => Some(inbox),
    };
    if let Some(queue) = queue {
        queue.receive(
            Pending {
                matcher: cmd.matcher.unwrap_or(Matcher::Data),
                reply: cmd.reply,
                deadline: cmd.deadline,
            },
            terminal,
        );
    } else {
        let _ = cmd
            .reply
            .send(Err(io::Error::other("unknown WebSocket Match handler")));
    }
}

async fn drive<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    mut ws: yawc::WebSocket<S>,
    mut commands: mpsc::Receiver<Command>,
    mut handlers: Vec<(Matcher, Inbox)>,
    arrivals: Option<Arrivals>,
    dead: Rc<Cell<bool>>,
) {
    let mut inbox = Inbox::default();
    let mut replies: Vec<Pending> = Vec::new();
    let (clean_close, reason) = loop {
        tokio::select! {
            command = commands.recv() => {
                let Some(mut cmd) = command else { return };
                if cmd.reply.is_closed() { continue; }
                if cmd.deadline.is_some_and(|deadline| Instant::now() >= deadline) {
                    let _ = cmd.reply.send(Err(timed_out()));
                    continue;
                }
                let Some(frame) = cmd.frame.take() else {
                    receive(cmd, &mut inbox, &mut handlers, false);
                    continue;
                };
                prune(&mut replies);
                if cmd.matcher.is_some() && replies.len() >= MAX_WAITS {
                    let _ = cmd.reply.send(Err(io::Error::other("too many WebSocket reply waiters")));
                    continue;
                }
                let size = frame.payload().len();
                if let Err(error) = timeout_at(cmd.deadline.expect("writes have a deadline"), ws.send(frame)).await.map_err(timeout)
                    .and_then(|result| result.map_err(io::Error::other)) {
                    let reason = error.to_string();
                    let _ = cmd.reply.send(Err(error));
                    break (false, reason);
                }
                if let Some(sent) = cmd.sent { sent.set(size); }
                crate::startup::byte_sent();
                if let Some(matcher) = cmd.matcher {
                    replies.push(Pending { matcher, reply: cmd.reply, deadline: cmd.deadline });
                } else {
                    let _ = cmd.reply.send(Ok(None));
                }
            }
            message = ws.next_frame() => {
                let frame = match message {
                    Ok(frame) => frame,
                    Err(error) => break (false, error.to_string()),
                };
                let data = matches!(frame.opcode(), OpCode::Text | OpCode::Binary);
                if data {
                    if let Some(arrivals) = &arrivals { arrivals.record(frame.payload()); }
                    for (matcher, queue) in &mut handlers {
                        if matcher.accepts(&frame) { queue.push(&frame); }
                    }
                }
                prune(&mut replies);
                if let Some(index) = replies.iter().position(|pending| pending.matcher.accepts(&frame)) {
                    let _ = replies.remove(index).reply.send(Ok(Some(frame.payload().clone())));
                } else if data {
                    inbox.push(&frame);
                }
                if frame.opcode() == OpCode::Close {
                    // yawc drains its obligatory close reply on the next read poll.
                    let _ = tokio::time::timeout(Duration::from_secs(1), ws.next_frame()).await;
                    break (true, "WebSocket closed by peer".to_owned());
                }
            }
        }
    };
    drop(ws);
    dead.set(true);
    for pending in replies.into_iter().chain(inbox.readers.drain(..)) {
        let _ = pending.reply.send(Err(io::Error::other(reason.clone())));
    }
    for (_, queue) in &mut handlers {
        for pending in queue.readers.drain(..) {
            let _ = pending.reply.send(Ok(None));
        }
    }
    // Retain final messages until the VU consumes them, closes, or reuses this ID.
    while let Some(cmd) = commands.recv().await {
        if let Some(frame) = &cmd.frame {
            let result = if clean_close && frame.opcode() == OpCode::Close {
                Ok(None)
            } else {
                Err(io::Error::other(reason.clone()))
            };
            let _ = cmd.reply.send(result);
        } else {
            receive(cmd, &mut inbox, &mut handlers, true);
        }
    }
}

struct Arrivals {
    recorder: Rc<RefCell<Recorder>>,
    name: String,
    flow: Option<(String, String)>,
    url: String,
}

impl Arrivals {
    fn record(&self, data: &[u8]) {
        let mut recorder = self.recorder.borrow_mut();
        let body = (self.flow.is_some() && recorder.json)
            .then(|| crate::exec::socket_sample::display_body(data));
        let detail = body.as_ref().map(|body| bt_writer_db::ErrorDetail {
            url: &self.url,
            protocol: "WebSocket",
            message: "",
            assertions: "",
            request_headers: "",
            response_headers: "",
            request_body: None,
            response_body: Some(body),
        });
        recorder.record(&Sample {
            // An arrival is no request: it stays out of request counts and response times.
            kind: Kind::Custom,
            name: &self.name,
            ok: true,
            status: 200,
            received: data.len() as u64,
            elapsed: Duration::ZERO,
            latency: Duration::ZERO,
            sent: 0,
            connect: None,
            error: None,
            parent: None,
            detail: detail.as_ref(),
            recording_id: None,
            flow: self
                .flow
                .as_ref()
                .map(|(id, name)| (id.as_str(), name.as_str())),
            transaction_id: None,
            transaction_started: None,
            response_stats: None,
            source_path: None,
        });
    }
}

struct Socket {
    generation: Option<u64>,
    dead: Rc<Cell<bool>>,
    tx: mpsc::Sender<Command>,
    task: JoinHandle<()>,
}
impl Drop for Socket {
    fn drop(&mut self) {
        self.task.abort();
    }
}
type Slot = Rc<std::cell::OnceCell<Socket>>;
#[derive(Default)]
pub struct Sessions {
    sockets: RefCell<HashMap<String, Slot>>,
}

/// Release precisely this reservation on error, cancellation or close. A concurrent
/// reconnect may already own the same ID.
struct Release<'a> {
    sessions: &'a Sessions,
    id: &'a str,
    slot: Slot,
    armed: bool,
}
impl Drop for Release<'_> {
    fn drop(&mut self) {
        if self.armed {
            let mut sockets = self.sessions.sockets.borrow_mut();
            if sockets
                .get(self.id)
                .is_some_and(|slot| Rc::ptr_eq(slot, &self.slot))
            {
                sockets.remove(self.id);
            }
        }
    }
}

impl Sessions {
    pub async fn next_match(
        &self,
        id: &str,
        generation: u64,
        handler: usize,
    ) -> io::Result<Option<Bytes>> {
        let tx = self
            .sockets
            .borrow()
            .get(id)
            .and_then(|slot| slot.get())
            .filter(|socket| socket.generation == Some(generation))
            .map(|socket| socket.tx.clone());
        let Some(tx) = tx else { return Ok(None) };
        let (reply, rx) = oneshot::channel();
        if tx
            .send(Command {
                frame: None,
                matcher: None,
                deadline: None,
                sent: None,
                handler: Some(handler),
                reply,
            })
            .await
            .is_err()
        {
            return Ok(None);
        }
        rx.await.unwrap_or(Ok(None))
    }

    pub async fn exchange(
        &self,
        op: &Operation,
        sent: Rc<Cell<usize>>,
        client: &crate::http::Client,
        capture: Option<std::sync::Arc<std::sync::Mutex<Handshake>>>,
        status: &mut u16,
        recorder: &Rc<RefCell<Recorder>>,
        flow: Option<(&str, &str)>,
    ) -> io::Result<Option<Datagram>> {
        let id = &op.socket_id;
        if id.trim().is_empty() {
            return Err(io::Error::other("WebSocket socketId must not be blank"));
        }
        if op.action == Action::Connect {
            let slot = Slot::default();
            {
                let mut map = self.sockets.borrow_mut();
                if let Some(old) = map.get(id) {
                    let socket = old
                        .get()
                        .ok_or_else(|| io::Error::other("WebSocket ID is connecting"))?;
                    if op.existing_session_action == ExistingSessionAction::Fail {
                        return Err(io::Error::other("WebSocket ID is already in use"));
                    }
                    if op.existing_session_action == ExistingSessionAction::Reuse
                        && !socket.dead.get()
                        && !socket.tx.is_closed()
                    {
                        // No handshake: 200 rather than the 101 of a new connection.
                        return Ok(Some(Datagram { size: 0, body: None }));
                    }
                    // End outstanding operations on this generation even when they hold a slot reference.
                    socket.task.abort();
                } else if map.len() >= MAX_SOCKETS {
                    return Err(io::Error::other("too many WebSocket IDs"));
                }
                map.insert(id.clone(), slot.clone());
            }
            let mut reservation = Release {
                sessions: self,
                id,
                slot: slot.clone(),
                armed: true,
            };
            let url = url::Url::parse(op.url.as_deref().unwrap_or("")).map_err(io::Error::other)?;
            if !matches!(url.scheme(), "ws" | "wss") {
                return Err(io::Error::other("expected ws:// or wss:// URL"));
            }
            if op.handlers.len() > 16 {
                return Err(io::Error::other(
                    "at most 16 WebSocket Match handlers per socket",
                ));
            }
            let handlers = op
                .handlers
                .iter()
                .map(|pattern| Ok((Matcher::compile(Some(pattern))?, Inbox::default())))
                .collect::<io::Result<Vec<_>>>()?;
            let mut options = yawc::Options::default()
                .with_utf8()
                .with_limits(MIB, 2 * MIB)
                .with_no_delay();
            if op.compression {
                options = options.with_low_latency_compression();
            }
            let mut builder = http::Request::builder();
            for (k, v) in &op.headers {
                if matches!(
                    k.to_ascii_lowercase().as_str(),
                    "host"
                        | "upgrade"
                        | "connection"
                        | "sec-websocket-key"
                        | "sec-websocket-version"
                        | "sec-websocket-extensions"
                ) {
                    return Err(io::Error::other(format!(
                        "transport owns WebSocket header {k}"
                    )));
                }
                builder = builder.header(k, v);
            }
            if builder
                .headers_ref()
                .is_some_and(|h| !h.contains_key(http::header::COOKIE))
                && let Some(cookie) = client.websocket_cookie(&url)
            {
                builder = builder.header(http::header::COOKIE, cookie);
            }
            let deadline = op.deadline()?;
            // An IPv6 literal is bracketed in the URL only.
            let host = url
                .host_str()
                .ok_or_else(|| io::Error::other("missing WebSocket host"))?
                .trim_matches(['[', ']']);
            let port = url
                .port_or_known_default()
                .ok_or_else(|| io::Error::other("missing WebSocket port"))?;
            let tcp = timeout_at(deadline, client.websocket_tcp(host, port))
                .await
                .map_err(timeout)??;
            let stream: Box<dyn HandshakeIo> = if url.scheme() == "wss" {
                let domain = rustls::pki_types::ServerName::try_from(host.to_owned())
                    .map_err(io::Error::other)?;
                Box::new(
                    timeout_at(deadline, client.websocket_tls().connect(domain, tcp))
                        .await
                        .map_err(timeout)??,
                )
            } else {
                Box::new(tcp)
            };
            let stream = CapturedIo {
                inner: stream,
                capture: capture.clone(),
            };
            let result = timeout_at(
                deadline,
                yawc::WebSocket::handshake_with_request(url, stream, options, builder),
            )
            .await
            .map_err(timeout)?;
            let ws = match result {
                Ok(ws) => ws,
                Err(error) => {
                    if let yawc::WebSocketError::InvalidStatusCode(code) = error {
                        *status = code;
                    }
                    return Err(io::Error::other(error));
                }
            };
            let (tx, rx) = mpsc::channel(64);
            let dead = Rc::new(Cell::new(false));
            let arrivals = op.count_incoming.unwrap_or(true).then(|| Arrivals {
                recorder: recorder.clone(),
                name: op
                    .incoming_sample_name
                    .clone()
                    .unwrap_or_else(|| format!("{} / message", op.label())),
                flow: flow.map(|(id, name)| (id.to_owned(), name.to_owned())),
                url: op.url.clone().unwrap_or_default(),
            });
            slot.set(Socket {
                generation: op.generation,
                dead: dead.clone(),
                tx,
                task: tokio::task::spawn_local(drive(ws, rx, handlers, arrivals, dead)),
            })
            .ok()
            .unwrap();
            // The registry now owns the live session.
            reservation.armed = false;
            return Ok(None);
        }
        let slot = self
            .sockets
            .borrow()
            .get(id)
            .cloned()
            .ok_or_else(|| io::Error::other(format!("WebSocket {id:?} is not open")))?;
        let socket = slot
            .get()
            .ok_or_else(|| io::Error::other("WebSocket is connecting"))?;
        let end = op.deadline()?;
        let _close = (op.action == Action::Close).then(|| Release {
            sessions: self,
            id,
            slot: slot.clone(),
            armed: true,
        });
        let frame = match op.action {
            Action::Connect => unreachable!(),
            Action::Receive => None,
            Action::Send => Some(if op.binary {
                Frame::binary(op.payload.clone())
            } else {
                Frame::text(op.payload.clone())
            }),
            Action::Close => Some(Frame::close(CloseCode::Normal, b"")),
        };
        let matcher = match op.action {
            Action::Close => Some(Matcher::Close),
            Action::Receive => Some(Matcher::compile(op.pattern.as_ref())?),
            Action::Send if op.wait_for_response.unwrap_or(op.pattern.is_some()) => {
                Some(Matcher::compile(op.pattern.as_ref())?)
            }
            _ => None,
        };
        let (reply, rx) = oneshot::channel();
        timeout_at(end, async {
            socket
                .tx
                .send(Command {
                    frame,
                    matcher,
                    reply,
                    deadline: Some(end),
                    sent: Some(sent),
                    handler: None,
                })
                .await
                .map_err(|_| disconnected())?;
            let bytes = rx.await.map_err(|_| {
                if Instant::now() >= end {
                    timed_out()
                } else {
                    disconnected()
                }
            })??;
            Ok(bytes.map(|b| Datagram {
                size: b.len(),
                body: Some(b),
            }))
        })
        .await
        .map_err(timeout)?
    }
}
fn timeout(_: tokio::time::error::Elapsed) -> io::Error {
    timed_out()
}
fn timed_out() -> io::Error {
    io::Error::new(io::ErrorKind::TimedOut, "WebSocket operation timed out")
}
fn disconnected() -> io::Error {
    io::Error::other("WebSocket disconnected")
}

trait HandshakeIo: tokio::io::AsyncRead + tokio::io::AsyncWrite + Send + Unpin {}
impl<T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Send + Unpin> HandshakeIo for T {}

#[derive(Default)]
pub struct Handshake {
    pub request: Vec<u8>,
    pub response: Vec<u8>,
}
struct CapturedIo {
    inner: Box<dyn HandshakeIo>,
    capture: Option<std::sync::Arc<std::sync::Mutex<Handshake>>>,
}
fn capture_head(target: &mut Vec<u8>, bytes: &[u8]) {
    if target.windows(4).any(|w| w == b"\r\n\r\n") {
        return;
    }
    let remaining = (64 * 1024usize).saturating_sub(target.len());
    target.extend_from_slice(&bytes[..bytes.len().min(remaining)]);
}
impl tokio::io::AsyncRead for CapturedIo {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<io::Result<()>> {
        let before = buf.filled().len();
        let result = std::pin::Pin::new(&mut self.inner).poll_read(cx, buf);
        if result.is_ready()
            && let Some(capture) = &self.capture
        {
            capture_head(
                &mut capture.lock().unwrap().response,
                &buf.filled()[before..],
            );
        }
        result
    }
}
impl tokio::io::AsyncWrite for CapturedIo {
    fn poll_write(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        bytes: &[u8],
    ) -> std::task::Poll<io::Result<usize>> {
        let result = std::pin::Pin::new(&mut self.inner).poll_write(cx, bytes);
        if let std::task::Poll::Ready(Ok(n)) = result
            && let Some(capture) = &self.capture
        {
            capture_head(&mut capture.lock().unwrap().request, &bytes[..n]);
        }
        result
    }
    fn poll_flush(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<io::Result<()>> {
        std::pin::Pin::new(&mut self.inner).poll_flush(cx)
    }
    fn poll_shutdown(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<io::Result<()>> {
        std::pin::Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_queue_nothing_reads_is_emptied_on_overflow_and_keeps_nothing_until_a_receive() {
        let mut inbox = Inbox::default();
        for n in 0..80 {
            inbox.push(&Frame::text(n.to_string()));
        }
        assert!(inbox.frames.is_empty() && inbox.bytes == 0);
        let pending = || {
            let (reply, rx) = oneshot::channel();
            (Pending { matcher: Matcher::Data, reply, deadline: None }, rx)
        };
        let (first, mut lost) = pending();
        inbox.receive(first, false);
        assert!(lost.try_recv().unwrap().is_err());
        inbox.push(&Frame::text("kept"));
        let (second, mut kept) = pending();
        inbox.receive(second, false);
        assert_eq!(kept.try_recv().unwrap().unwrap().unwrap(), "kept");
    }
}
