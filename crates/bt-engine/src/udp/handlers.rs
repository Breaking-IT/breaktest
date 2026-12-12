//! Fan out datagrams from one named socket. The foreground sampler and each
//! callback have independent inboxes. Without callbacks only the latest idle
//! datagram is kept for a future receive.
use super::{Connected, refusal};
use crate::websocket::Pattern;
use bytes::{Bytes, BytesMut};
use futures_util::future::LocalBoxFuture;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::future::poll_fn;
use std::io;
use std::rc::Rc;
use std::task::Poll;
use tokio::sync::Notify;
use tokio::task::JoinHandle;

enum Filter {
    Contains(Vec<u8>),
    Exact(Vec<u8>),
    Regex(regex::Regex),
}

impl Filter {
    fn new(pattern: &Pattern) -> io::Result<Self> {
        Ok(match pattern {
            Pattern::Contains(s) => Self::Contains(s.as_bytes().to_vec()),
            Pattern::Binary(b) => Self::Contains(b.clone()),
            Pattern::Exact(s) => Self::Exact(s.as_bytes().to_vec()),
            Pattern::Regex(s) => Self::Regex(regex::Regex::new(s).map_err(io::Error::other)?),
        })
    }

    fn accepts(&self, data: &[u8]) -> bool {
        match self {
            Self::Contains(bytes) => memchr::memmem::find(data, bytes).is_some(),
            Self::Exact(bytes) => bytes == data,
            Self::Regex(re) => std::str::from_utf8(data).is_ok_and(|s| re.is_match(s)),
        }
    }
}

#[derive(Default)]
struct Queue {
    #[cfg(test)]
    received: u64,
    packets: VecDeque<Bytes>,
    overflow: bool,
    closed: bool,
    error: Option<io::Error>,
}

#[derive(Default)]
struct Inbox {
    queue: RefCell<Queue>,
    ready: Notify,
    /// Behave like a full socket buffer: drop the oldest datagram instead of
    /// failing the next consumer, which may be waiting for an unrelated reply.
    lossy: bool,
}

/// 64 full UDP datagrams fit below 4 MiB.
const QUEUE_PACKETS: usize = 64;

impl Inbox {
    fn push(&self, data: &Bytes) {
        let mut q = self.queue.borrow_mut();
        if q.overflow || q.closed {
            return;
        }
        if q.packets.len() == QUEUE_PACKETS && self.lossy {
            q.packets.pop_front();
            q.packets.push_back(data.clone());
        } else if q.packets.len() == QUEUE_PACKETS {
            q.packets.clear();
            q.overflow = true;
        } else {
            q.packets.push_back(data.clone());
        }
        self.ready.notify_one();
    }

    /// Without handlers the queue is one replaceable datagram, plus the first
    /// match reserved for an active receive until its future is polled again.
    fn push_latest(&self, packet: &[u8], matcher: Option<&[u8]>) {
        let mut q = self.queue.borrow_mut();
        #[cfg(test)]
        {
            q.received += 1;
            assert!(q.packets.len() <= if matcher.is_some() { 2 } else { 1 });
        }
        if let Some(needle) = matcher
            && q.packets.is_empty()
        {
            if memchr::memmem::find(packet, needle).is_some() {
                q.packets.push_back(Bytes::copy_from_slice(packet));
                self.ready.notify_one();
            }
            return;
        }

        // Leave the reserved match at the front. Reuse the replaceable
        // packet's allocation on streams of unsolicited updates.
        let reserved = usize::from(matcher.is_some());
        let mut buffer = q
            .packets
            .remove(reserved)
            .and_then(|old| old.try_into_mut().ok())
            .filter(|buffer| buffer.capacity() >= packet.len())
            .unwrap_or_else(|| BytesMut::with_capacity(packet.len()));
        buffer.clear();
        buffer.extend_from_slice(packet);
        q.packets.push_back(buffer.freeze());
    }

    fn keep_latest(&self) {
        let mut q = self.queue.borrow_mut();
        let older = q.packets.len().saturating_sub(1);
        q.packets.drain(..older);
    }

    fn fail(&self, error: io::Error) {
        self.queue.borrow_mut().error = Some(error);
        self.ready.notify_one();
    }

    fn close(&self) {
        let mut q = self.queue.borrow_mut();
        q.packets.clear();
        q.closed = true;
        self.ready.notify_one();
    }

    // One consumer per inbox: socket operations serialize foreground receives,
    // and each handler awaits its previous callback before requesting more.
    async fn next(&self) -> io::Result<Option<Bytes>> {
        loop {
            {
                let mut q = self.queue.borrow_mut();
                if let Some(error) = q.error.take() {
                    return Err(error);
                }
                if q.closed {
                    return Ok(None);
                }
                if std::mem::take(&mut q.overflow) {
                    return Err(io::Error::other("UDP receive queue overflowed"));
                }
                if let Some(data) = q.packets.pop_front() {
                    return Ok(Some(data));
                }
            }
            self.ready.notified().await;
        }
    }
}

pub(super) struct Handlers {
    pub generation: u64,
    entries: Vec<(Filter, Inbox)>,
}

impl Handlers {
    pub fn new(patterns: &[Pattern], generation: u64) -> io::Result<Rc<Self>> {
        if patterns.len() > 16 {
            return Err(io::Error::other("at most 16 UDP Match handlers per socket"));
        }
        let entries = patterns
            .iter()
            .map(|p| Ok((Filter::new(p)?, Inbox::default())))
            .collect::<io::Result<_>>()?;
        Ok(Rc::new(Self {
            generation,
            entries,
        }))
    }

    pub async fn next_match(&self, index: usize) -> io::Result<Option<Bytes>> {
        let (_, queue) = self
            .entries
            .get(index)
            .ok_or_else(|| io::Error::other("unknown UDP Match handler"))?;
        queue.next().await
    }
}

pub(super) struct Dispatch {
    foreground: Inbox,
    waiting_for_reply: Cell<bool>,
    matcher: RefCell<Option<Vec<u8>>>,
    handlers: RefCell<Option<Rc<Handlers>>>,
}

impl Dispatch {
    pub fn handlers(&self) -> Option<Rc<Handlers>> {
        self.handlers.borrow().clone()
    }

    pub fn register(&self, handlers: Rc<Handlers>) {
        self.handlers.replace(Some(handlers));
    }

    pub fn unregister(&self) {
        if let Some(handlers) = self.handlers.take() {
            for (_, inbox) in &handlers.entries {
                inbox.close();
            }
        }
        self.foreground.keep_latest();
    }

    #[cfg(test)]
    pub fn received(&self) -> u64 {
        self.foreground.queue.borrow().received
    }

    #[cfg(test)]
    pub fn latest(&self) -> Option<Bytes> {
        self.foreground.queue.borrow().packets.back().cloned()
    }

    /// The reader stopped on a socket error, or the socket was closed.
    pub fn is_closed(&self) -> bool {
        self.foreground.queue.borrow().closed
    }

    /// Forget datagrams that arrived before a request: they cannot answer it.
    pub fn discard_pending(&self) {
        self.foreground.queue.borrow_mut().packets.clear();
    }

    pub async fn receive(&self, needle: &[u8], reply: bool) -> io::Result<Bytes> {
        // Only a refusal during this send's reply wait belongs to the send.
        struct Reset<'a>(&'a Dispatch);
        impl Drop for Reset<'_> {
            fn drop(&mut self) {
                self.0.waiting_for_reply.set(false);
                // Cancellation can leave a reserved match or a refusal behind.
                if self.0.matcher.take().is_some() {
                    self.0.foreground.keep_latest();
                }
                let mut queue = self.0.foreground.queue.borrow_mut();
                if queue.error.as_ref().is_some_and(refusal) {
                    queue.error.take();
                }
            }
        }
        self.waiting_for_reply.set(reply);
        let _reset = Reset(self);
        let finder = memchr::memmem::Finder::new(needle);
        if self.handlers.borrow().is_none() {
            if let Some(packet) = self.foreground.queue.borrow_mut().packets.pop_front()
                && finder.find(&packet).is_some()
            {
                return Ok(packet);
            }
            self.matcher.replace(Some(needle.to_vec()));
            return self
                .foreground
                .next()
                .await?
                .ok_or_else(|| io::Error::other("UDP socket closed"));
        }
        while let Some(data) = self.foreground.next().await? {
            if finder.find(&data).is_some() {
                return Ok(data);
            }
        }
        Err(io::Error::other("UDP socket closed"))
    }

    fn push(&self, packet: &[u8]) {
        if let Some(handlers) = self.handlers.borrow().as_ref() {
            let packet = Bytes::copy_from_slice(packet);
            self.foreground.push(&packet);
            for (filter, inbox) in &handlers.entries {
                if filter.accepts(&packet) {
                    inbox.push(&packet);
                }
            }
        } else {
            self.foreground
                .push_latest(packet, self.matcher.borrow().as_deref());
        }
    }

    fn close(&self) {
        self.foreground.close();
        if let Some(handlers) = self.handlers.borrow().as_ref() {
            for (_, inbox) in &handlers.entries {
                inbox.close();
            }
        }
    }

    /// The reader hit a socket error: report it to every consumer once, then close.
    fn stop(&self, error: io::Error) {
        if let Some(handlers) = self.handlers.borrow().as_ref() {
            for (_, inbox) in &handlers.entries {
                inbox.fail(io::Error::new(error.kind(), error.to_string()));
            }
        }
        self.foreground.fail(error);
        self.close();
    }
}

pub(super) struct Listening {
    pub dispatch: Rc<Dispatch>,
    reader: Option<Reader>,
}

/// The slot owns the future and thus its socket reference, even while the task
/// sleeps. Dropping it releases a fixed local port synchronously on close/fallback.
struct Reader {
    _future: Rc<RefCell<LocalBoxFuture<'static, ()>>>,
    task: JoinHandle<()>,
}

impl Drop for Reader {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Listening {
    pub fn new(connection: &Rc<Connected>) -> Self {
        let dispatch = Rc::new(Dispatch {
            foreground: Inbox {
                lossy: true,
                ..Inbox::default()
            },
            waiting_for_reply: Cell::new(false),
            matcher: RefCell::default(),
            handlers: RefCell::default(),
        });
        let mut listening = Self {
            dispatch,
            reader: None,
        };
        listening.reconnect(connection);
        listening
    }

    pub fn pause(&mut self) {
        self.reader.take();
    }

    /// Stop the reader as a receive error would.
    #[cfg(test)]
    pub fn fail_reader(&mut self, error: io::Error) {
        self.pause();
        self.dispatch.stop(error);
    }

    pub fn reconnect(&mut self, connection: &Rc<Connected>) {
        let conn = connection.clone();
        let dispatch = self.dispatch.clone();
        let future: LocalBoxFuture<'static, ()> = Box::pin(async move {
            loop {
                // A continuously readable socket must leave time for other VUs and deadlines.
                tokio::task::consume_budget().await;
                let result = conn
                    .receive(None, false, |packet| {
                        dispatch.push(packet);
                        Some(())
                    })
                    .await;
                match result {
                    Ok(()) => {}
                    Err(e) if refusal(&e) => {
                        conn.refused.set(true);
                        if dispatch.waiting_for_reply.get() {
                            dispatch.foreground.fail(e);
                        }
                    }
                    Err(e) => return dispatch.stop(e),
                }
            }
        });
        let owner = Rc::new(RefCell::new(future));
        let weak = Rc::downgrade(&owner);
        let task = tokio::task::spawn_local(poll_fn(move |cx| {
            weak.upgrade()
                .map_or(Poll::Ready(()), |f| f.borrow_mut().as_mut().poll(cx))
        }));
        self.reader = Some(Reader {
            _future: owner,
            task,
        });
    }
}

impl Drop for Listening {
    fn drop(&mut self) {
        self.dispatch.close();
    }
}
