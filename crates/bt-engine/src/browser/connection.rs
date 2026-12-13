//! One user's WebSocket to its browser server.
//!
//! A task on the worker owns the socket. It writes what the flow sends, appends every text
//! frame it reads to one ordered queue, and pings the server. The flow's glue drains the queue
//! when [`Session::wake`] says there is something to do: messages, its next timer, or a closed
//! connection.
//!
//! Both directions are bounded. Past [`INBOUND_LIMIT`] unread or [`OUTBOUND_LIMIT`] unsent
//! bytes the session breaks: the connection closes and every later call fails with the cause.
//! A queue under its limit still takes one more message of any size, so one large upload or
//! screenshot fits. A server that sends no frame for [`Heartbeat::timeout`] (it answers the
//! pings sent every [`Heartbeat::interval`]) is taken as gone, and the session closes.
//!
//! A user that ends can hand its socket to the next new user ([`Session::hand_over`], with the
//! glue's state of the connection, context and page); a [`Pool`] keeps it in between, its
//! heartbeat going on, and [`Session::adopt`] gives it to the next user of the same settings.

use bt_plan::model::BrowserSettings;
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Notify, mpsc};
use tokio::time::Instant;
use yawc::{Frame, close::CloseCode, frame::OpCode};

/// Inbound bytes the flow has not read yet.
pub const INBOUND_LIMIT: usize = 64 * 1024 * 1024;
/// Outbound bytes not written to the socket yet.
pub const OUTBOUND_LIMIT: usize = 16 * 1024 * 1024;
/// The largest single message either way (a full-page screenshot, a 50 MB upload in base64).
const MAX_MESSAGE: usize = 128 * 1024 * 1024;
/// What one drain hands to the flow at most, so one entry into V8 stays short.
const DRAIN_MESSAGES: usize = 256;
const DRAIN_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Copy)]
pub struct Heartbeat {
    pub interval: Duration,
    pub timeout: Duration,
}

impl Default for Heartbeat {
    fn default() -> Self {
        Heartbeat {
            interval: Duration::from_secs(5),
            timeout: Duration::from_secs(15),
        }
    }
}

#[derive(Default)]
struct Shared {
    inbound: RefCell<VecDeque<Bytes>>,
    inbound_bytes: Cell<usize>,
    outbound_bytes: Cell<usize>,
    /// Why the connection ended; set once.
    closed: RefCell<Option<String>>,
    notify: Notify,
}

impl Shared {
    fn close(&self, reason: String) {
        if self.closed.borrow().is_none() {
            *self.closed.borrow_mut() = Some(reason);
        }
        self.notify.notify_one();
    }
}

struct Link {
    /// Dropping it makes the task send a close frame and end.
    outbound: mpsc::UnboundedSender<String>,
    shared: Rc<Shared>,
}

/// Why [`Session::wake`] returned.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Wake {
    Messages,
    Deadline,
    Closed,
}

impl Wake {
    pub fn as_str(self) -> &'static str {
        match self {
            Wake::Messages => "messages",
            Wake::Deadline => "deadline",
            Wake::Closed => "closed",
        }
    }
}

/// What a user keeps for its browser: its connection, and when the glue's next timer is due.
pub struct Session {
    config: Arc<super::Config>,
    /// A one-iteration user can still hand its context on when reset is enabled.
    pub(crate) single_iteration: bool,
    heartbeat: Heartbeat,
    link: RefCell<Option<Link>>,
    deadline: Cell<Option<Instant>>,
    /// The settings of the flow the user runs, for its context.
    settings: RefCell<Arc<BrowserSettings>>,
    /// What the run keeps of the browser's requests beyond their samples: [`INSPECT`] or
    /// [`ERROR_DETAILS`].
    details: Cell<u8>,
    /// A validation's pause switch, and what the client sent while it was on: held, in order,
    /// since the first was, which was a call of this Playwright method (`goto`, `click`).
    pause: RefCell<Option<Arc<crate::Pause>>>,
    held: RefCell<Vec<String>>,
    held_since: Cell<Option<std::time::Instant>>,
    held_call: RefCell<Option<String>>,
    /// The glue's state of a session the user took over and the glue has not taken yet
    /// (`__browserAdopt()`): the previous user's Playwright connection, context and page.
    glue: RefCell<Option<v8::Global<v8::Value>>>,
}

/// A user's browser session after the user ended, for the next new user: its socket, and the
/// glue's state of the Playwright connection, context and page over it. Dropping it closes the
/// socket; the browser server then closes the context.
pub struct Idle {
    link: Link,
    glue: v8::Global<v8::Value>,
    /// The settings the context was made with ([`Session::reuse_key`]).
    key: String,
}

impl Idle {
    fn open(&self) -> bool {
        self.link.shared.closed.borrow().is_none()
    }
}

/// The idle sessions of a worker's users, at most one per slot that can still start a user
/// (a closed-model user slot, an open workload's arrivals and each arrival running, the setup
/// or teardown sequence): a slot that ends takes the oldest idle session with it.
#[derive(Default)]
pub struct Pool {
    idle: RefCell<Vec<Idle>>,
    slots: Cell<usize>,
}

/// A slot of a [`Pool`], held for as long as it may start a user.
pub struct Slot<'a>(&'a Pool);

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.0.slots.set(self.0.slots.get().saturating_sub(1));
        self.0.trim();
    }
}

impl Pool {
    pub fn slot(&self) -> Slot<'_> {
        self.slots.set(self.slots.get() + 1);
        Slot(self)
    }

    /// Keeps `idle` for the next new user; the oldest goes when there are more than slots.
    pub fn put(&self, idle: Idle) {
        self.idle.borrow_mut().push(idle);
        self.trim();
    }

    /// The idle session most recently put whose context has these settings and whose socket
    /// is still open. Closed ones go.
    pub fn take(&self, key: &str) -> Option<Idle> {
        let mut idle = self.idle.borrow_mut();
        idle.retain(Idle::open);
        let at = idle.iter().rposition(|i| i.key == key)?;
        Some(idle.remove(at))
    }

    fn trim(&self) {
        let excess = {
            let mut idle = self.idle.borrow_mut();
            let over = idle.len().saturating_sub(self.slots.get());
            idle.drain(..over).collect::<Vec<_>>()
        };
        drop(excess);
    }
}

/// `__browserCapture()`: the browser's requests are recorded (`capture` is not false).
pub const CAPTURE: u8 = 1;
/// A validation run that shows every exchange: headers and bodies of every request, and
/// cache hits.
pub const INSPECT: u8 = 2;
/// A sink keeps error details: headers and bodies of failed requests.
pub const ERROR_DETAILS: u8 = 4;
/// A sink stores error details, so a failed transaction's screenshot has a place to go. Not a
/// flag of `__browserCapture()`.
const ERROR_SHOTS: u8 = 8;
/// `__browserCapture()`: the page metrics recorded, one flag each from this one on, in
/// `bt_plan::model::PAGE_METRICS` order (FCP, LCP, CLS, INP, DOMContentLoaded, Load).
pub const METRICS: u16 = 16;
/// `__browserCapture()`: the flow has `block` or `ignore` patterns; with `capture: false` the
/// only DevTools flag.
pub const FILTER: u16 = 1024;
/// `__browserCapture()`: a validation that shows every exchange ([`INSPECT`]) with
/// `--filmstrip` captures its pages' frames.
pub const FILMSTRIP: u16 = 2048;
/// Playwright calls are timed in the client, even without DevTools.
const ACTIONS: u16 = 4096;
const VALIDATION: u8 = 16;
/// JPEG quality of the screenshot of each transaction in a validation run.
const SHOW_QUALITY: u8 = 70;
/// WebP quality of the screenshot of a failed transaction in a run, unless the settings say
/// otherwise: text stays readable at about a tenth of the size of a PNG.
const ERROR_QUALITY: u8 = 80;

impl Session {
    pub fn new(config: Arc<super::Config>) -> Session {
        Session::with_heartbeat(config, Heartbeat::default())
    }

    pub(crate) fn with_heartbeat(config: Arc<super::Config>, heartbeat: Heartbeat) -> Session {
        Session {
            config,
            single_iteration: false,
            heartbeat,
            link: RefCell::new(None),
            deadline: Cell::new(None),
            settings: Default::default(),
            details: Cell::new(0),
            pause: RefCell::new(None),
            held: RefCell::new(Vec::new()),
            held_since: Cell::new(None),
            held_call: RefCell::new(None),
            glue: RefCell::new(None),
        }
    }

    /// What a context made for the user's current flow is made with, as the glue sets it up:
    /// its options and what is recorded of its pages. A session is handed only to a user whose
    /// flow has the same. None when the flow's `newUserContext` is `new`.
    pub fn reuse_key(&self) -> Option<String> {
        if !self.settings.borrow().reuses_context() {
            return None;
        }
        Some(format!(
            "{}\n{}",
            self.context_options(),
            self.capture_flags()
        ))
    }

    /// The user ended: its open socket and the glue's state of its connection, context and page
    /// (`glue`, from the glue's `release`), for the next new user. With none given, the state
    /// the user took over and never used. None when the socket is closed, there is no such
    /// state, or the user's flow does not hand on its context.
    pub(crate) fn hand_over(&self, glue: Option<v8::Global<v8::Value>>) -> Option<Idle> {
        let key = self.reuse_key()?;
        let glue = glue.or_else(|| self.glue.borrow_mut().take())?;
        let link = self.link.borrow_mut().take()?;
        if link.shared.closed.borrow().is_some() {
            return None;
        }
        self.discard_held();
        Some(Idle { link, glue, key })
    }

    /// Whether the user took over a session the glue has not taken yet.
    pub(crate) fn unused_glue(&self) -> bool {
        self.glue.borrow().is_some()
    }

    /// The user takes over a session a user before it ended with.
    pub fn adopt(&self, idle: Idle) {
        *self.link.borrow_mut() = Some(idle.link);
        *self.glue.borrow_mut() = Some(idle.glue);
    }

    /// `__browserAdopt()`: the glue's state of the session the user took over, once.
    pub(crate) fn take_glue(&self) -> Option<v8::Global<v8::Value>> {
        self.glue.borrow_mut().take()
    }

    /// Whether the user has a socket, open or closed.
    pub(crate) fn connected(&self) -> bool {
        self.link.borrow().is_some()
    }

    /// The validation's pause switch the user's flows follow.
    pub(crate) fn use_pause(&self, pause: Option<&Arc<crate::Pause>>) {
        let mut current = self.pause.borrow_mut();
        if current.as_ref().map(Arc::as_ptr) != pause.map(Arc::as_ptr) {
            *current = pause.cloned();
        }
    }

    fn paused(&self) -> bool {
        self.pause.borrow().as_ref().is_some_and(|p| p.is_paused())
    }

    /// The glue's clock (`performance.now()` of the client): monotonic milliseconds that stand
    /// still while the validation is paused, so no timer of the client runs out meanwhile.
    pub fn now_ms(&self) -> f64 {
        let paused = self
            .pause
            .borrow()
            .as_ref()
            .map_or(0.0, |p| p.paused_for().as_secs_f64() * 1000.0);
        super::now_ms() - paused
    }

    /// Since when messages are held for a pause, and the Playwright method of the first.
    pub(crate) fn holding(&self) -> Option<(std::time::Instant, Option<String>)> {
        self.held_since
            .get()
            .map(|since| (since, self.held_call.borrow().clone()))
    }

    /// Sends what was held for a pause, in order.
    pub(crate) fn release(&self) {
        self.held_since.set(None);
        self.held_call.borrow_mut().take();
        let held = std::mem::take(&mut *self.held.borrow_mut());
        for text in held {
            // A failure closed the connection: the glue sees it at its next wake.
            if self.send_now(text).is_err() {
                break;
            }
        }
    }

    /// Forgets what was held: the flow stopped while paused.
    pub(crate) fn discard_held(&self) {
        self.held_since.set(None);
        self.held_call.borrow_mut().take();
        self.held.borrow_mut().clear();
    }

    /// The user runs a flow with these browser settings; its context starts with them.
    pub fn use_settings(&self, settings: &Arc<BrowserSettings>) {
        if !Arc::ptr_eq(&self.settings.borrow(), settings) {
            *self.settings.borrow_mut() = settings.clone();
        }
    }

    /// What the run keeps of each request beyond its sample; `stored`: a sink stores error
    /// details.
    pub(crate) fn set_details(
        &self,
        inspect: bool,
        validation: bool,
        error_details: bool,
        stored: bool,
    ) {
        self.details.set(
            if inspect { INSPECT } else { 0 }
                | if error_details { ERROR_DETAILS } else { 0 }
                | if stored { ERROR_SHOTS } else { 0 }
                | if validation { VALIDATION } else { 0 },
        );
    }

    /// The screenshot to take as a transaction that used the browser ends, as
    /// `page.screenshot()` options in JSON; `failed`: its error is recorded. A validation run
    /// that shows every exchange takes a JPEG of each such transaction, which its event shows
    /// (`show`). A run takes one of a failed transaction only for a sink that stores error
    /// details, and not with `screenshots.onError: false`; a WebP unless the settings choose
    /// another format.
    pub fn screenshot(&self, failed: bool) -> Option<String> {
        use bt_plan::model::BrowserScreenshotType;
        let details = self.details.get();
        if details & INSPECT != 0 {
            return Some(format!(
                r#"{{"type":"jpeg","quality":{SHOW_QUALITY},"show":true}}"#
            ));
        }
        let settings = self.settings.borrow();
        let shots = &settings.screenshots;
        if !failed || details & ERROR_SHOTS == 0 || shots.on_error == Some(false) {
            return None;
        }
        Some(match (shots.image_type, shots.quality) {
            (Some(BrowserScreenshotType::Png), _) => r#"{"type":"png"}"#.into(),
            (Some(BrowserScreenshotType::Jpeg), Some(quality)) => {
                format!(r#"{{"type":"jpeg","quality":{quality}}}"#)
            }
            (Some(BrowserScreenshotType::Jpeg), None) => r#"{"type":"jpeg"}"#.into(),
            // Playwright's own WebP default is lossless, which captures slowly and is large.
            (Some(BrowserScreenshotType::Webp) | None, quality) => format!(
                r#"{{"type":"webp","quality":{}}}"#,
                quality.unwrap_or(ERROR_QUALITY)
            ),
        })
    }

    /// What the glue records of the browser's requests: [`CAPTURE`], [`INSPECT`] and
    /// [`ERROR_DETAILS`] flags, a flag per page metric from [`METRICS`] on, [`FILTER`] and
    /// [`FILMSTRIP`] and [`ACTIONS`]; with
    /// `capture: false`, whose pages have no DevTools session to measure them with, only
    /// blocking and action timings remain available.
    pub fn capture_flags(&self) -> u16 {
        let settings = self.settings.borrow();
        let filter =
            if settings.block_patterns().is_empty() && settings.ignore_patterns().is_empty() {
                0
            } else {
                FILTER
            };
        let actions = if settings
            .action_timings
            .unwrap_or(self.details.get() & VALIDATION != 0)
        {
            ACTIONS
        } else {
            0
        };
        if settings.capture == Some(false) {
            // No requests are recorded, so ignore patterns do not apply.
            return actions
                | if settings.block_patterns().is_empty() {
                    0
                } else {
                    FILTER
                };
        }
        let selected = match &settings.metrics {
            Some(metrics) => metrics.selected(),
            None => bt_plan::model::DEFAULT_PAGE_METRICS.to_vec(),
        };
        let metrics = bt_plan::model::PAGE_METRICS
            .iter()
            .enumerate()
            .filter(|(_, name)| selected.contains(name))
            .fold(0, |flags, (bit, _)| flags | METRICS << bit);
        let filmstrip = if self.config.filmstrip && self.details.get() & INSPECT != 0 {
            FILMSTRIP
        } else {
            0
        };
        u16::from(CAPTURE | (self.details.get() & (INSPECT | ERROR_DETAILS)))
            | metrics
            | filter
            | filmstrip
            | actions
    }

    /// What the user's context starts with, as JSON.
    pub fn context_options(&self) -> String {
        self.config
            .context_options(&self.settings.borrow(), self.single_iteration)
    }

    /// Opens the user's WebSocket to its endpoint. A user connects once; the glue does not
    /// call this again for a session that has a connection, open or closed.
    pub async fn connect(&self, user: u64) -> Result<(), String> {
        let endpoint = self
            .config
            .endpoint(user)
            .ok_or("no browser endpoint: pass --browser-endpoint")?;
        let options = yawc::Options::default()
            .with_utf8()
            .with_limits(MAX_MESSAGE, MAX_MESSAGE)
            .with_no_delay();
        let ws = tokio::time::timeout(
            Duration::from_secs(30),
            yawc::WebSocket::connect(endpoint.clone())
                .with_options(options)
                .with_request(
                    yawc::HttpRequestBuilder::new()
                        .header("User-Agent", super::version::user_agent()),
                ),
        )
        .await
        .map_err(|_| format!("browser server {endpoint}: no connection within 30s"))?
        .map_err(|e| format!("browser server {endpoint}: {e}"))?;
        let (outbound, receiver) = mpsc::unbounded_channel();
        let shared = Rc::new(Shared::default());
        tokio::task::spawn_local(drive(ws, receiver, shared.clone(), self.heartbeat));
        *self.link.borrow_mut() = Some(Link { outbound, shared });
        Ok(())
    }

    /// Why the connection ended, once it has.
    pub fn closed(&self) -> Option<String> {
        self.link
            .borrow()
            .as_ref()
            .and_then(|link| link.shared.closed.borrow().clone())
    }

    /// Queues a text frame. Fails when there is no open connection, and breaks the session
    /// when the server is not taking what was sent before.
    pub fn send(&self, text: String) -> Result<(), String> {
        if self.paused() && self.link.borrow().is_some() {
            if self.held_since.get().is_none() {
                self.held_since.set(Some(std::time::Instant::now()));
                // A DevTools call (`send`) by its own method: `Network.getResponseBody`.
                *self.held_call.borrow_mut() = serde_json::from_str::<serde_json::Value>(&text)
                    .ok()
                    .and_then(|m| {
                        let method = m["method"].as_str()?;
                        let named = (method == "send").then(|| m["params"]["method"].as_str());
                        named.flatten().or(Some(method)).map(str::to_owned)
                    });
            }
            self.held.borrow_mut().push(text);
            return Ok(());
        }
        self.send_now(text)
    }

    fn send_now(&self, text: String) -> Result<(), String> {
        let link = self.link.borrow();
        let link = link.as_ref().ok_or("the browser is not connected")?;
        if let Some(reason) = link.shared.closed.borrow().clone() {
            return Err(reason);
        }
        let queued = link.shared.outbound_bytes.get();
        if queued > OUTBOUND_LIMIT {
            let reason = format!(
                "browser connection broken: more than {} MiB were waiting to be sent to the browser server",
                OUTBOUND_LIMIT >> 20
            );
            link.shared.close(reason.clone());
            return Err(reason);
        }
        link.shared.outbound_bytes.set(queued + text.len());
        link.outbound
            .send(text)
            .map_err(|_| "browser connection closed".to_owned())
    }

    /// The next queued messages in arrival order: at least one when any is queued, at most a
    /// bounded batch.
    pub fn drain(&self) -> Vec<Bytes> {
        let link = self.link.borrow();
        let Some(link) = link.as_ref() else {
            return Vec::new();
        };
        let mut inbound = link.shared.inbound.borrow_mut();
        let (mut count, mut bytes) = (0, 0);
        for message in inbound.iter() {
            if count > 0 && (count == DRAIN_MESSAGES || bytes + message.len() > DRAIN_BYTES) {
                break;
            }
            count += 1;
            bytes += message.len();
        }
        link.shared
            .inbound_bytes
            .set(link.shared.inbound_bytes.get() - bytes);
        inbound.drain(..count).collect()
    }

    /// The glue's next timer is due `delay_ms` from now; negative for none.
    pub fn set_deadline(&self, delay_ms: f64) {
        self.deadline.set(
            (delay_ms >= 0.0 && delay_ms.is_finite())
                .then(|| Instant::now() + Duration::from_secs_f64(delay_ms / 1000.0)),
        );
    }

    /// Whether [`Session::wake`] can return: there is a connection or a timer.
    pub fn can_wake(&self) -> bool {
        self.link.borrow().is_some() || self.deadline.get().is_some()
    }

    /// Resolves when messages are queued, the deadline passes or the connection is closed.
    /// The executor makes a new one after each entry into V8, which may move the deadline.
    pub async fn wake(&self) -> Wake {
        loop {
            let shared = self.link.borrow().as_ref().map(|l| l.shared.clone());
            if let Some(shared) = &shared {
                if !shared.inbound.borrow().is_empty() {
                    return Wake::Messages;
                }
                if shared.closed.borrow().is_some() {
                    return Wake::Closed;
                }
            }
            // While paused the glue's clock stands still: no timer can be due.
            let deadline = self.deadline.get().filter(|_| !self.paused());
            if deadline.is_some_and(|d| Instant::now() >= d) {
                self.deadline.set(None);
                return Wake::Deadline;
            }
            let notified = async {
                match &shared {
                    Some(shared) => shared.notify.notified().await,
                    None => std::future::pending().await,
                }
            };
            let sleep = async {
                match deadline {
                    Some(deadline) => tokio::time::sleep_until(deadline).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                _ = notified => {}
                _ = sleep => {}
            }
        }
    }
}

// with_utf8() already checked text messages. Keep the frame's buffer until V8
// reads it. Binary messages can need replacement characters, which count towards
// both queue and batch limits.
fn message_bytes(frame: Frame) -> Bytes {
    if frame.opcode() == OpCode::Binary
        && let std::borrow::Cow::Owned(text) = String::from_utf8_lossy(frame.payload())
    {
        return Bytes::from(text);
    }
    frame.into_payload()
}

async fn drive(
    ws: yawc::TcpWebSocket,
    mut outbound: mpsc::UnboundedReceiver<String>,
    shared: Rc<Shared>,
    heartbeat: Heartbeat,
) {
    let (mut sink, mut stream) = ws.split();
    let last_frame = Cell::new(Instant::now());
    // Reading goes on while a large frame is written, so the heartbeat sees the server.
    let writer = async {
        let mut ping =
            tokio::time::interval_at(Instant::now() + heartbeat.interval, heartbeat.interval);
        loop {
            tokio::select! {
                message = outbound.recv() => match message {
                    Some(text) => {
                        let size = text.len();
                        if let Err(error) = sink.send(Frame::text(text)).await {
                            return format!("browser connection failed: {error}");
                        }
                        shared.outbound_bytes.set(shared.outbound_bytes.get().saturating_sub(size));
                    }
                    None => {
                        let _ = tokio::time::timeout(
                            Duration::from_secs(1),
                            sink.send(Frame::close(CloseCode::Normal, b"")),
                        )
                        .await;
                        return "browser connection closed".into();
                    }
                },
                _ = ping.tick() => {
                    if let Err(error) = sink.send(Frame::ping("")).await {
                        return format!("browser connection failed: {error}");
                    }
                }
            }
        }
    };
    let reader = async {
        let mut check = tokio::time::interval(heartbeat.interval.min(heartbeat.timeout) / 2);
        loop {
            tokio::select! {
                frame = stream.next() => {
                    let Some(frame) = frame else {
                        return "browser connection failed: the browser server closed the socket".to_owned();
                    };
                    last_frame.set(Instant::now());
                    match frame.opcode() {
                        OpCode::Text | OpCode::Binary => {
                            let queued = shared.inbound_bytes.get();
                            if queued > INBOUND_LIMIT {
                                return format!(
                                    "browser connection broken: more than {} MiB from the browser server were not read by the flow",
                                    INBOUND_LIMIT >> 20
                                );
                            }
                            let text = message_bytes(frame);
                            shared.inbound_bytes.set(queued + text.len());
                            shared.inbound.borrow_mut().push_back(text);
                            shared.notify.notify_one();
                        }
                        OpCode::Close => return "the browser server closed the connection".to_owned(),
                        _ => {}
                    }
                }
                _ = check.tick() => {
                    if last_frame.get().elapsed() >= heartbeat.timeout {
                        return format!(
                            "the browser server did not answer for {}s; it is taken as gone",
                            heartbeat.timeout.as_secs_f64()
                        );
                    }
                }
            }
        }
    };
    let reason = tokio::select! {
        reason = writer => reason,
        reason = reader => reason,
    };
    shared.close(reason);
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// Accepts one WebSocket on a free port: the server's socket and the `User-Agent` the
    /// client sent. The handshake is written out here, as a test server needs no more.
    async fn accept(
        listener: tokio::net::TcpListener,
    ) -> (yawc::WebSocket<tokio::net::TcpStream>, String) {
        use base64::Engine;
        use sha1::Digest;
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        let mut buffer = [0u8; 1024];
        while !request.windows(4).any(|w| w == b"\r\n\r\n") {
            let read = stream.read(&mut buffer).await.unwrap();
            request.extend_from_slice(&buffer[..read]);
        }
        let text = String::from_utf8_lossy(&request).into_owned();
        let header = |name: &str| {
            text.lines()
                .find_map(|line| {
                    let (key, value) = line.split_once(':')?;
                    key.eq_ignore_ascii_case(name)
                        .then(|| value.trim().to_owned())
                })
                .unwrap_or_default()
        };
        let digest = sha1::Sha1::digest(format!(
            "{}258EAFA5-E914-47DA-95CA-C5AB0DC85B11",
            header("sec-websocket-key")
        ));
        let response = format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
            base64::engine::general_purpose::STANDARD.encode(digest)
        );
        stream.write_all(response.as_bytes()).await.unwrap();
        let ws = yawc::WebSocket::from_stream(stream, yawc::Role::Server, yawc::Options::default())
            .unwrap();
        (ws, header("user-agent"))
    }

    /// Runs `test` with a session whose one endpoint is a fresh listener, on a local set as
    /// on a worker.
    fn with_session<F: std::future::Future<Output = ()>>(
        heartbeat: Heartbeat,
        test: impl FnOnce(Session, tokio::net::TcpListener) -> F,
    ) {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        tokio::task::LocalSet::new().block_on(&runtime, async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("ws://{}/", listener.local_addr().unwrap());
            let config = Arc::new(super::super::Config::new(&[url], false).unwrap());
            test(Session::with_heartbeat(config, heartbeat), listener).await;
        });
    }

    async fn closed(session: &Session) -> String {
        let woke = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if session.wake().await == Wake::Closed {
                    break;
                }
                session.drain();
            }
        })
        .await;
        assert!(woke.is_ok(), "the session did not close");
        session.closed().unwrap()
    }

    #[test]
    fn the_handshake_names_the_version_and_messages_keep_their_order() {
        with_session(Heartbeat::default(), |session, listener| async move {
            let server = tokio::task::spawn_local(async move {
                let (mut ws, agent) = accept(listener).await;
                for i in 0..1000 {
                    ws.send(Frame::text(format!("down {i}"))).await.unwrap();
                }
                let mut received = Vec::new();
                while received.len() < 500 {
                    let frame = ws.next_frame().await.unwrap();
                    if frame.opcode() == OpCode::Text {
                        received.push(String::from_utf8(frame.payload().to_vec()).unwrap());
                    }
                }
                (agent, received, ws)
            });
            session.connect(0).await.unwrap();
            for i in 0..500 {
                session.send(format!("up {i}")).unwrap();
            }
            let mut messages = Vec::new();
            while messages.len() < 1000 {
                assert_eq!(session.wake().await, Wake::Messages);
                let batch = session.drain();
                assert!(!batch.is_empty() && batch.len() <= DRAIN_MESSAGES);
                messages.extend(batch);
            }
            assert!(
                messages
                    .iter()
                    .enumerate()
                    .all(|(i, m)| *m == format!("down {i}"))
            );
            let (agent, received, _ws) = server.await.unwrap();
            assert_eq!(agent, super::super::version::user_agent());
            assert!(agent.starts_with(&format!("Playwright/{}", super::super::PLAYWRIGHT)));
            assert!(
                received
                    .iter()
                    .enumerate()
                    .all(|(i, m)| *m == format!("up {i}"))
            );
        });
    }

    #[test]
    fn valid_messages_keep_their_buffer_and_invalid_binary_is_repaired() {
        for frame in [Frame::text("Zoë 🌍"), Frame::binary("東京")] {
            let payload = frame.payload().clone();
            let message = message_bytes(frame);
            assert_eq!(message, payload);
            assert_eq!(message.as_ptr(), payload.as_ptr());
        }
        let message = message_bytes(Frame::binary(&b"bad\xffbyte"[..]));
        assert_eq!(message, "bad\u{fffd}byte");
    }

    #[test]
    fn a_server_that_answers_pings_stays_connected() {
        let heartbeat = Heartbeat {
            interval: Duration::from_millis(20),
            timeout: Duration::from_millis(100),
        };
        with_session(heartbeat, |session, listener| async move {
            // Reading is enough: the server answers each ping with a pong.
            tokio::task::spawn_local(async move {
                let (mut ws, _) = accept(listener).await;
                while ws.next_frame().await.is_ok() {}
            });
            session.connect(0).await.unwrap();
            let quiet = tokio::time::timeout(Duration::from_millis(500), session.wake()).await;
            assert!(
                quiet.is_err(),
                "woke with {quiet:?}: {:?}",
                session.closed()
            );
            assert!(session.send("still here".into()).is_ok());
        });
    }

    #[test]
    fn a_server_that_goes_silent_closes_the_session() {
        let heartbeat = Heartbeat {
            interval: Duration::from_millis(20),
            timeout: Duration::from_millis(100),
        };
        with_session(heartbeat, |session, listener| async move {
            // Accepted, then never read: no pong comes back.
            let (tx, rx) = tokio::sync::oneshot::channel();
            tokio::task::spawn_local(async move {
                let (ws, _) = accept(listener).await;
                let _ = rx.await;
                drop(ws);
            });
            session.connect(0).await.unwrap();
            let started = Instant::now();
            let reason = closed(&session).await;
            assert!(reason.contains("did not answer"), "{reason}");
            assert!(started.elapsed() >= Duration::from_millis(100));
            let error = session.send("late".into()).unwrap_err();
            assert_eq!(error, reason);
            let _ = tx.send(());
        });
    }

    #[test]
    fn unread_messages_past_the_bound_break_the_session() {
        with_session(Heartbeat::default(), |session, listener| async move {
            tokio::task::spawn_local(async move {
                let (mut ws, _) = accept(listener).await;
                let chunk = "x".repeat(1024 * 1024);
                for _ in 0..80 {
                    if ws.send(Frame::text(chunk.clone())).await.is_err() {
                        break;
                    }
                }
                while ws.next_frame().await.is_ok() {}
            });
            session.connect(0).await.unwrap();
            // The flow reads nothing until the connection is closed.
            let closing = tokio::time::timeout(Duration::from_secs(5), async {
                while session.closed().is_none() {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            });
            assert!(closing.await.is_ok());
            let reason = session.closed().unwrap();
            assert!(reason.contains("were not read by the flow"), "{reason}");
            assert!(session.send("more".into()).is_err());
        });
    }

    #[test]
    fn unsent_messages_past_the_bound_break_the_session() {
        with_session(Heartbeat::default(), |session, listener| async move {
            let (tx, rx) = tokio::sync::oneshot::channel();
            tokio::task::spawn_local(async move {
                let (ws, _) = accept(listener).await;
                let _ = rx.await;
                drop(ws);
            });
            session.connect(0).await.unwrap();
            let chunk = "y".repeat(1024 * 1024);
            let mut error = None;
            for _ in 0..200 {
                if let Err(e) = session.send(chunk.clone()) {
                    error = Some(e);
                    break;
                }
                tokio::task::yield_now().await;
            }
            let error = error.expect("the outbound queue is bounded");
            assert!(error.contains("waiting to be sent"), "{error}");
            assert_eq!(closed(&session).await, error);
            let _ = tx.send(());
        });
    }
}
