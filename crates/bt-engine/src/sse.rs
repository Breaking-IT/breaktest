//! SSE streams live across sampler calls within a single virtual user.
use crate::http::Client;
use crate::metrics::Recorder;
use bt_plan::{
    duration::Dur,
    sse::{DEFAULT_EVENT_BYTES, Decoder, Event, QUEUE_BYTES, QUEUE_EVENTS, is_event_stream},
};
use bytes::Bytes;
use http::{HeaderMap, HeaderName, HeaderValue, Method};
use http_body_util::BodyExt;
use serde::Deserialize;
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet, VecDeque},
    io,
    rc::Rc,
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};
use tokio::{sync::oneshot, task::JoinHandle};
use url::Url;

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    Connect,
    Receive,
    Close,
}
#[derive(Default, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum Existing {
    #[default]
    Reconnect,
    Reuse,
    Fail,
}
#[derive(Deserialize)]
#[serde(untagged)]
enum Filter {
    Contains(String),
    Fields(Fields),
}
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Fields {
    event_name: Option<String>,
    event_id: Option<String>,
    contains: Option<String>,
    exact: Option<String>,
    regex: Option<String>,
}
#[derive(Default)]
struct Matcher {
    name: Option<String>,
    id: Option<String>,
    contains: Option<String>,
    exact: Option<String>,
    regex: Option<regex::Regex>,
}
impl Matcher {
    fn compile(filter: Option<&Filter>) -> io::Result<Self> {
        Ok(match filter {
            None => Self::default(),
            Some(Filter::Contains(text)) => Self {
                contains: Some(text.clone()),
                ..Self::default()
            },
            Some(Filter::Fields(f)) => Self {
                name: f.event_name.clone(),
                id: f.event_id.clone(),
                contains: f.contains.clone(),
                exact: f.exact.clone(),
                regex: f
                    .regex
                    .as_deref()
                    .map(regex::Regex::new)
                    .transpose()
                    .map_err(io::Error::other)?,
            },
        })
    }
    fn accepts(&self, e: &Event) -> bool {
        self.name.as_ref().is_none_or(|v| v == &e.name)
            && self.id.as_ref().is_none_or(|v| v == &e.id)
            && self.contains.as_ref().is_none_or(|v| e.data.contains(v))
            && self.exact.as_ref().is_none_or(|v| v == &e.data)
            && self.regex.as_ref().is_none_or(|r| r.is_match(&e.data))
    }
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Operation {
    pub action: Action,
    pub socket_id: String,
    pub name: Option<String>,
    pub url: Option<String>,
    pub id: Option<String>,
    method: Option<String>,
    #[serde(skip)]
    pub body: Option<Bytes>,
    #[serde(default)]
    headers: HashMap<String, String>,
    pub timeout: Option<Dur>,
    #[serde(default)]
    existing_session_action: Existing,
    #[serde(default)]
    listeners: HashMap<String, Filter>,
    #[serde(default)]
    handlers: Vec<Filter>,
    generation: Option<u64>,
    listener: Option<String>,
    #[serde(rename = "match")]
    filter: Option<Filter>,
    pub fail_on_timeout: Option<bool>,
    count_incoming: Option<bool>,
    incoming_sample_name: Option<String>,
    max_event_bytes: Option<usize>,
}
impl Operation {
    pub fn label(&self) -> &str {
        self.name.as_deref().unwrap_or(match self.action {
            Action::Connect => "SSE Connect",
            Action::Receive => "SSE Receive",
            Action::Close => "SSE Close",
        })
    }
}

/// Default arrival series are shared by every connection with the same sampler name.
const NAMED_EVENT_TYPES: usize = 32;

#[derive(Default)]
pub(crate) struct ArrivalTypes(Mutex<HashMap<String, Arc<EventTypes>>>);

impl ArrivalTypes {
    fn for_sampler(&self, name: &str) -> Arc<EventTypes> {
        let mut samplers = self.0.lock().unwrap();
        if let Some(types) = samplers.get(name) {
            return types.clone();
        }
        let types = Arc::new(EventTypes::default());
        samplers.insert(name.to_owned(), types.clone());
        types
    }
}

#[derive(Default)]
struct EventTypes {
    admitted: Mutex<HashSet<String>>,
    // Once full, all workers can look up the whitelist without taking the lock.
    full: OnceLock<HashSet<String>>,
}

impl EventTypes {
    fn admit(&self, name: &str) -> bool {
        if let Some(full) = self.full.get() {
            return full.contains(name);
        }
        let mut admitted = self.admitted.lock().unwrap();
        if let Some(full) = self.full.get() {
            return full.contains(name);
        }
        if !admitted.contains(name) {
            admitted.insert(name.to_owned());
            if admitted.len() == NAMED_EVENT_TYPES {
                let _ = self.full.set(std::mem::take(&mut *admitted));
            }
        }
        true
    }
}

fn size(e: &Event) -> usize {
    e.data.len() + e.name.len() + e.id.len()
}
#[derive(Default)]
struct Inbox {
    events: VecDeque<Rc<Event>>,
    bytes: usize,
    overflow: bool,
    /// Overflowed: nothing is kept until a receive asks for this queue again, so a
    /// queue the script never reads holds no memory for the rest of the run.
    idle: bool,
    readers: Vec<(
        Matcher,
        Option<tokio::time::Instant>,
        oneshot::Sender<io::Result<Rc<Event>>>,
    )>,
}
impl Inbox {
    fn push(&mut self, e: &Rc<Event>) {
        self.prune();
        if let Some(i) = self
            .readers
            .iter()
            .position(|(matcher, _, _)| matcher.accepts(e))
        {
            let _ = self.readers.remove(i).2.send(Ok(e.clone()));
            return;
        }
        if self.idle {
            return;
        }
        self.bytes += size(e);
        self.events.push_back(e.clone());
        // One event may exceed the byte limit on its own (`maxEventBytes`): it is kept.
        if self.events.len() > QUEUE_EVENTS || (self.bytes > QUEUE_BYTES && self.events.len() > 1) {
            self.events = VecDeque::new();
            self.bytes = 0;
            self.overflow = true;
            self.idle = true;
        }
    }
    fn prune(&mut self) {
        let now = tokio::time::Instant::now();
        self.readers
            .retain(|(_, deadline, tx)| !tx.is_closed() && deadline.is_none_or(|d| d > now));
    }
    fn take(&mut self, m: &Matcher) -> io::Result<Option<Rc<Event>>> {
        self.idle = false;
        if std::mem::take(&mut self.overflow) {
            return Err(io::Error::other("SSE receive queue overflowed"));
        }
        let event = self
            .events
            .iter()
            .position(|e| m.accepts(e))
            .and_then(|i| self.events.remove(i));
        if let Some(e) = &event {
            self.bytes -= size(e);
        }
        Ok(event)
    }
}
struct Queues {
    default: Inbox,
    listeners: HashMap<String, (Matcher, Inbox)>,
    handlers: Vec<(Matcher, Inbox)>,
    end: Option<String>,
}
enum Queue<'a> {
    Receive(Option<&'a str>),
    Handler(usize),
}
/// Only the opening sample carries the headers and body. Subsequent samples
/// reference that connection even if the script later reuses the socket ID.
#[derive(Default)]
pub(crate) struct Trace {
    pub status: u16,
    pub headers: HeaderMap,
    pub opening: Option<u64>,
    pub source: Option<u64>,
    pub request: String,
    pub response: String,
}

struct Stream {
    opening: Option<u64>,
    generation: Option<u64>,
    queues: RefCell<Queues>,
}
impl Stream {
    fn end(&self, reason: String) {
        let mut queues = self.queues.borrow_mut();
        for (_, _, tx) in queues.default.readers.drain(..) {
            let _ = tx.send(Err(io::Error::other(reason.clone())));
        }
        for (_, queue) in queues.listeners.values_mut() {
            for (_, _, tx) in queue.readers.drain(..) {
                let _ = tx.send(Err(io::Error::other(reason.clone())));
            }
        }
        for (_, queue) in &mut queues.handlers {
            queue.readers.clear();
        }
        queues.end = Some(reason);
    }
    async fn receive(
        &self,
        queue: Queue<'_>,
        matcher: Matcher,
        deadline: Option<tokio::time::Instant>,
    ) -> io::Result<Option<Event>> {
        let rx = {
            let mut queues = self.queues.borrow_mut();
            let end = queues.end.clone();
            let inbox = match queue {
                Queue::Receive(None) => &mut queues.default,
                Queue::Receive(Some(name)) => {
                    &mut queues
                        .listeners
                        .get_mut(name)
                        .ok_or_else(|| io::Error::other("unknown SSE listener"))?
                        .1
                }
                Queue::Handler(index) => {
                    &mut queues
                        .handlers
                        .get_mut(index)
                        .ok_or_else(|| io::Error::other("unknown SSE Match handler"))?
                        .1
                }
            };
            if let Some(e) = inbox.take(&matcher)? {
                return Ok(Some(Rc::unwrap_or_clone(e)));
            }
            if let Some(reason) = end {
                return if deadline.is_some() {
                    Err(io::Error::other(reason))
                } else {
                    Ok(None)
                };
            }
            inbox.prune();
            if inbox.readers.len() >= 64 {
                return Err(io::Error::other("too many pending SSE receives"));
            }
            let (tx, rx) = oneshot::channel();
            inbox.readers.push((matcher, deadline, tx));
            rx
        };
        match rx.await {
            Ok(event) => Ok(Some(Rc::unwrap_or_clone(event?))),
            Err(_) if deadline.is_none() => Ok(None),
            Err(_) if deadline.is_some_and(|end| tokio::time::Instant::now() >= end) => Err(
                io::Error::new(io::ErrorKind::TimedOut, "SSE operation timed out"),
            ),
            Err(_) => Err(io::Error::other("SSE reader closed")),
        }
    }
}
struct Session {
    stream: Rc<Stream>,
    reader: JoinHandle<()>,
}
impl Drop for Session {
    fn drop(&mut self) {
        self.reader.abort();
        self.stream.end("SSE session closed".into());
    }
}
#[derive(Default)]
pub struct Sessions {
    slots: RefCell<HashMap<String, Option<Session>>>,
}
struct Opening<'a> {
    sessions: &'a Sessions,
    id: &'a str,
}
impl Drop for Opening<'_> {
    fn drop(&mut self) {
        let mut slots = self.sessions.slots.borrow_mut();
        if slots.get(self.id).is_some_and(Option::is_none) {
            slots.remove(self.id);
        }
    }
}
impl Sessions {
    pub async fn next_match(
        &self,
        id: &str,
        generation: u64,
        handler: usize,
    ) -> io::Result<Option<Event>> {
        let stream = self
            .slots
            .borrow()
            .get(id)
            .and_then(Option::as_ref)
            .map(|session| session.stream.clone())
            .filter(|stream| stream.generation == Some(generation));
        let Some(stream) = stream else {
            return Ok(None);
        };
        stream
            .receive(Queue::Handler(handler), Matcher::default(), None)
            .await
    }

    pub async fn exchange(
        &self,
        op: &Operation,
        client: &Client,
        recorder: Rc<RefCell<Recorder>>,
        flow: Option<(&str, &str)>,
        trace: &mut Trace,
    ) -> io::Result<Option<Event>> {
        let id = &op.socket_id;
        if id.trim().is_empty() {
            return Err(io::Error::other("SSE socketId must not be blank"));
        }
        let duration = op.timeout.map_or(Duration::from_secs(10), |d| d.0);
        let deadline = tokio::time::Instant::now()
            .checked_add(duration)
            .ok_or_else(|| io::Error::other("invalid SSE timeout"))?;
        tokio::time::timeout_at(deadline, async {
            if op.action == Action::Connect {
                return self.connect(op, client, recorder, flow, trace).await;
            }
            let mut slots = self.slots.borrow_mut();
            let stream = slots
                .get(id)
                .ok_or_else(|| io::Error::other("SSE session is not open"))?
                .as_ref()
                .ok_or_else(|| io::Error::other("SSE session is connecting"))?
                .stream
                .clone();
            if op.action == Action::Close {
                slots.remove(id);
                return Ok(None);
            }
            trace.source = stream.opening;
            drop(slots);
            stream
                .receive(
                    Queue::Receive(op.listener.as_deref()),
                    Matcher::compile(op.filter.as_ref())?,
                    Some(deadline),
                )
                .await
        })
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "SSE operation timed out"))?
    }
    async fn connect(
        &self,
        op: &Operation,
        client: &Client,
        recorder: Rc<RefCell<Recorder>>,
        flow: Option<(&str, &str)>,
        trace: &mut Trace,
    ) -> io::Result<Option<Event>> {
        let id = &op.socket_id;
        {
            let mut slots = self.slots.borrow_mut();
            match slots.get(id) {
                Some(None) => return Err(io::Error::other("SSE session is connecting")),
                Some(Some(_)) if op.existing_session_action == Existing::Fail => {
                    return Err(io::Error::other("SSE session ID already exists"));
                }
                Some(Some(s))
                    if op.existing_session_action == Existing::Reuse
                        && s.stream.queues.borrow().end.is_none() =>
                {
                    return Ok(None);
                }
                None if slots.len() >= 64 => return Err(io::Error::other("too many SSE streams")),
                _ => {}
            }
            slots.insert(id.clone(), None);
        }
        let _opening = Opening { sessions: self, id };
        let limit = op.max_event_bytes.unwrap_or(DEFAULT_EVENT_BYTES);
        if limit == 0 || op.listeners.len() > 16 {
            return Err(io::Error::other(
                "SSE requires a positive event limit and at most 16 listeners",
            ));
        }
        if op.handlers.len() > 16 {
            return Err(io::Error::other("at most 16 SSE Match handlers per stream"));
        }
        let handlers = op
            .handlers
            .iter()
            .map(|f| Ok((Matcher::compile(Some(f))?, Inbox::default())))
            .collect::<io::Result<_>>()?;
        let listeners = op
            .listeners
            .iter()
            .map(|(name, f)| Ok((name.clone(), (Matcher::compile(Some(f))?, Inbox::default()))))
            .collect::<io::Result<_>>()?;
        let opening = (flow.is_some() && recorder.borrow().json).then(|| {
            use std::sync::atomic::{AtomicU64, Ordering};
            static NEXT: AtomicU64 = AtomicU64::new(1);
            NEXT.fetch_add(1, Ordering::Relaxed)
        });
        trace.opening = opening;
        let stream = Rc::new(Stream {
            opening,
            generation: op.generation,
            queues: RefCell::new(Queues {
                default: Inbox::default(),
                listeners,
                handlers,
                end: None,
            }),
        });
        let mut url = Url::parse(op.url.as_deref().unwrap_or("")).map_err(io::Error::other)?;
        url.set_fragment(None);
        if !matches!(url.scheme(), "http" | "https")
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return Err(io::Error::other(
                "expected HTTP(S) SSE URL without credentials",
            ));
        }
        let method = Method::from_bytes(op.method.as_deref().unwrap_or("GET").as_bytes())
            .map_err(io::Error::other)?;
        let mut request_headers = HeaderMap::new();
        for (k, v) in &op.headers {
            let key = HeaderName::from_bytes(k.as_bytes()).map_err(io::Error::other)?;
            if matches!(
                key.as_str(),
                "host"
                    | "content-length"
                    | "transfer-encoding"
                    | "connection"
                    | "proxy-authorization"
            ) {
                return Err(io::Error::other(format!("transport owns SSE header {k}")));
            }
            request_headers.insert(key, HeaderValue::from_str(v).map_err(io::Error::other)?);
        }
        let (response, driver) = client
            .event_stream(
                &url,
                method,
                request_headers,
                op.body.clone().unwrap_or_default(),
                opening.map(|_| &mut trace.request),
            )
            .await?;
        trace.status = response.status().as_u16();
        trace.headers = response.headers().clone();
        let headers = &trace.headers;
        if opening.is_some() {
            trace.response = format!(
                "{:?} {}\n{}",
                response.version(),
                response.status(),
                crate::http::fields(&[], headers)
            );
        }
        if trace.status != 200
            || !is_event_stream(
                headers
                    .get("content-type")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or(""),
            )
        {
            return Err(io::Error::other(format!(
                "expected HTTP 200 text/event-stream, received {}",
                response.status()
            )));
        }
        let count = op.count_incoming.unwrap_or(true);
        let fixed = op.incoming_sample_name.clone();
        let prefix = op.label().to_owned();
        let flow = flow.map(|(id, name)| (id.to_owned(), name.to_owned()));
        let inbox = stream.clone();
        let types = (count && fixed.is_none()).then(|| {
            recorder
                .borrow()
                .progress
                .sse_arrival_types
                .for_sampler(&prefix)
        });
        let mut known_types = HashSet::new();
        let mut decoder = Decoder::new(
            headers
                .get("content-encoding")
                .and_then(|v| v.to_str().ok())
                .unwrap_or(""),
            limit,
            move |event| {
                if count {
                    let name;
                    let label = if let Some(fixed) = &fixed {
                        fixed.as_str()
                    } else {
                        let known = known_types.contains(&event.name)
                            || (types.as_ref().unwrap().admit(&event.name)
                                && known_types.insert(event.name.clone()));
                        name = format!(
                            "{prefix} / {}",
                            if known { event.name.as_str() } else { "other" }
                        );
                        &name
                    };
                    crate::exec::socket_sample::record_arrival(
                        &mut recorder.borrow_mut(),
                        label,
                        flow.as_ref(),
                        "SSE",
                        url.as_str(),
                        event.data.as_bytes(),
                        opening,
                    );
                }
                let event = Rc::new(event);
                let mut q = inbox.queues.borrow_mut();
                q.default.push(&event);
                let Queues {
                    listeners,
                    handlers,
                    ..
                } = &mut *q;
                for (m, queue) in listeners.values_mut().chain(handlers) {
                    if m.accepts(&event) {
                        queue.push(&event);
                    }
                }
            },
        )?;
        let end = stream.clone();
        let reader = tokio::task::spawn_local(async move {
            let _driver = driver;
            let mut body = response.into_body();
            let result: io::Result<()> = async {
                while let Some(frame) = body.frame().await {
                    if let Ok(data) = frame.map_err(io::Error::other)?.into_data() {
                        decoder.feed(&data)?;
                    }
                }
                decoder.finish()
            }
            .await;
            end.end(
                result
                    .err()
                    .map_or_else(|| "end of SSE stream".into(), |e| e.to_string()),
            );
        });
        self.slots
            .borrow_mut()
            .insert(id.clone(), Some(Session { stream, reader }));
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_queue_nothing_reads_is_emptied_on_overflow_and_keeps_nothing_until_a_receive() {
        let event = |n: usize| {
            Rc::new(Event {
                name: "message".into(),
                id: String::new(),
                data: n.to_string(),
            })
        };
        let any = Matcher::default();
        let mut inbox = Inbox::default();
        for n in 0..=QUEUE_EVENTS + 10 {
            inbox.push(&event(n));
        }
        assert!(inbox.events.is_empty() && inbox.bytes == 0);
        // The receive that finds the loss fails once, and the queue keeps events again.
        assert!(inbox.take(&any).is_err());
        inbox.push(&event(7));
        assert_eq!(inbox.take(&any).unwrap().unwrap().data, "7");
        // An event larger than the byte limit is still delivered.
        inbox.push(&Rc::new(Event {
            name: "message".into(),
            id: String::new(),
            data: "x".repeat(QUEUE_BYTES + 1),
        }));
        assert_eq!(
            inbox.take(&any).unwrap().unwrap().data.len(),
            QUEUE_BYTES + 1
        );
    }
}
