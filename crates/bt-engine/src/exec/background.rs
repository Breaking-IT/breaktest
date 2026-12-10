//! `vu.background`: branches that run beside the user's flow, for the same user and its
//! variables (JMeter's fork controller).
//!
//! A branch is a future kept in the user's [`Backgrounds`]. Whatever is running for the user
//! (an iteration, a pause between iterations, the end of the user) is wrapped in
//! [`User::drive`], which polls the branches alongside it, so a branch can outlive the call and
//! even the iteration that started it. A branch knows it is one through the `BRANCH` task-local:
//! a graceful stop ends the branch's flow, after the request in flight.

use super::*;
use bt_plan::model::{BackgroundEnd, BackgroundError, BackgroundFinal, IfRunning};
use std::rc::Rc;
use std::task::{Context, Poll, Waker};
use tokio::sync::Notify;

/// One started branch: how it is told to end, and whether it has.
pub struct Branch {
    /// The `vu.background` key it was started with.
    key: Option<usize>,
    on_iteration_end: BackgroundEnd,
    on_test_end: BackgroundFinal,
    on_error: BackgroundError,
    /// Finish the step in flight, then end.
    stop: Cell<bool>,
    /// End at once: the driver drops the branch.
    cancel: Cell<bool>,
    /// A request or sample failed under an `onError` that ends something.
    failed: Cell<bool>,
    done: Cell<bool>,
    ended: Notify,
    /// Wakes the branch's pauses when it is told to stop.
    interrupt: Notify,
}

impl Branch {
    fn finish(&self) {
        self.done.set(true);
        self.ended.notify_waiters();
    }
    async fn ended(&self) {
        loop {
            let notified = self.ended.notified();
            let mut notified = std::pin::pin!(notified);
            notified.as_mut().enable();
            if self.done.get() {
                return;
            }
            notified.await;
        }
    }
}

tokio::task_local! {
    static BRANCH: Rc<Branch>;
}

type Future<'p> = Pin<Box<dyn std::future::Future<Output = ()> + 'p>>;

/// A user's background branches.
#[derive(Default)]
pub struct Backgrounds<'p> {
    branches: RefCell<Vec<Rc<Branch>>>,
    futures: RefCell<Vec<(Rc<Branch>, Future<'p>)>>,
    waker: RefCell<Option<Waker>>,
    /// A branch ended the iteration: 1 before the main flow's next step, 2 at once.
    end_iteration: Cell<u8>,
}

impl<'p> Backgrounds<'p> {
    pub fn new() -> Self {
        Self::default()
    }

    fn wake(&self) {
        if let Some(waker) = self.waker.borrow().as_ref() {
            waker.wake_by_ref();
        }
    }

    fn stop(&self, branch: &Branch, at_once: bool) {
        if at_once {
            branch.cancel.set(true);
        }
        branch.stop.set(true);
        branch.interrupt.notify_waiters();
        self.wake();
    }

    /// Polls every branch once; branches started meanwhile are polled too.
    fn poll(&self, cx: &mut Context<'_>) {
        if self.futures.borrow().is_empty() && self.branches.borrow().is_empty() {
            return;
        }
        {
            let mut waker = self.waker.borrow_mut();
            if !waker.as_ref().is_some_and(|w| w.will_wake(cx.waker())) {
                *waker = Some(cx.waker().clone());
            }
        }
        loop {
            let mut list = std::mem::take(&mut *self.futures.borrow_mut());
            if list.is_empty() {
                break;
            }
            let mut finished = Vec::new();
            list.retain_mut(|(branch, future)| {
                if branch.cancel.get() || future.as_mut().poll(cx).is_ready() {
                    finished.push(branch.clone());
                    return false;
                }
                true
            });
            let started = std::mem::take(&mut *self.futures.borrow_mut());
            let again = !started.is_empty();
            list.extend(started);
            *self.futures.borrow_mut() = list;
            // `retain_mut` dropped them outside any borrow: a cancelled branch drops its request.
            for branch in finished {
                branch.finish();
            }
            if !again {
                break;
            }
        }
        self.branches.borrow_mut().retain(|b| !b.done.get());
    }

    async fn wait(&self, branches: &[Rc<Branch>]) {
        for branch in branches {
            branch.ended().await;
        }
    }

    /// Drops every branch without waiting; the last resort when a user goes away.
    pub fn clear(&self) {
        let futures = std::mem::take(&mut *self.futures.borrow_mut());
        let branches = std::mem::take(&mut *self.branches.borrow_mut());
        drop(futures);
        for branch in branches {
            branch.finish();
        }
    }
}

/// A user that background branches can hold on to. Dropping it drops the branches, which hold
/// the user too.
pub struct Held<'p>(Rc<User<'p>>);

impl<'p> Held<'p> {
    pub fn new(user: User<'p>) -> Self {
        Held(Rc::new_cyclic(|me| {
            let mut user = user;
            user.me = me.clone();
            user
        }))
    }
}

impl<'p> std::ops::Deref for Held<'p> {
    type Target = User<'p>;
    fn deref(&self) -> &User<'p> {
        &self.0
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        if let Some(background) = self.0.background.get() {
            background.clear();
        }
    }
}

impl<'p> User<'p> {
    /// Runs `main` while this user's background branches run beside it.
    /// The caller owns the pinned flow, so this driver only stores a reference across polls.
    pub async fn drive<F: std::future::Future>(&self, mut main: Pin<&mut F>) -> F::Output {
        let Some(background) = self.background.get() else {
            return main.await;
        };
        if background.futures.borrow().is_empty() && background.branches.borrow().is_empty() {
            return main.await;
        }
        std::future::poll_fn(|cx| {
            if let Poll::Ready(value) = main.as_mut().poll(cx) {
                return Poll::Ready(value);
            }
            background.poll(cx);
            Poll::Pending
        })
        .await
    }

    /// A branch told to stop ends here, and so does a main flow whose iteration a branch
    /// ended.
    #[inline]
    pub(super) fn interrupted(&self) -> Option<Abort> {
        let background = self.background.get()?;
        match BRANCH.try_with(|branch| branch.stop.get()) {
            Ok(true) => Some(Abort::StopUser),
            Ok(false) => None,
            Err(_) => (background.end_iteration.get() != 0).then_some(Abort::NextIteration),
        }
    }

    /// What a failed request or sample does: the workload's `onError`, or in a branch the
    /// branch's own.
    pub(super) fn error_abort(&self) -> Result<(), Abort> {
        if let Some(abort) = self.attempt_failed() {
            return Err(abort);
        }
        if self.background.get().is_some()
            && let Ok(branch) = BRANCH.try_with(Rc::clone)
        {
            if branch.on_error == BackgroundError::Continue {
                return Ok(());
            }
            branch.failed.set(true);
            return Err(Abort::StopUser);
        }
        self.on_error.abort().map_or(Ok(()), Err)
    }

    /// Sleeps, or in a branch until the branch is told to stop.
    pub(super) async fn sleep(&self, duration: Duration) {
        if self.background.get().is_some()
            && let Ok(branch) = BRANCH.try_with(Rc::clone)
        {
            let notified = branch.interrupt.notified();
            let mut notified = std::pin::pin!(notified);
            notified.as_mut().enable();
            if branch.stop.get() {
                return;
            }
            tokio::select! {
                _ = tokio::time::sleep(duration) => {}
                _ = notified => {}
            }
            return;
        }
        tokio::time::sleep(duration).await;
    }

    pub(super) async fn next_socket_match(
        &self,
        id: &str,
        generation: u64,
        handler: usize,
        protocol: crate::script::MatchProtocol,
    ) -> std::io::Result<Option<crate::script::NativeResponse>> {
        use crate::script::{Extracted, MatchProtocol, NativeResponse};
        let Ok(branch) = BRANCH.try_with(Rc::clone) else {
            return Ok(None);
        };
        let interrupt = branch.interrupt.notified();
        let mut interrupt = std::pin::pin!(interrupt);
        interrupt.as_mut().enable();
        if branch.stop.get() || self.run_stopped() {
            return Ok(None);
        }
        let next = async {
            let mut extracted = std::collections::HashMap::new();
            let body = match protocol {
                MatchProtocol::WebSocket => {
                    self.websockets.next_match(id, generation, handler).await?
                }
                MatchProtocol::Udp => self.udp.next_match(id, generation, handler).await?,
                MatchProtocol::Sse => {
                    self.sse
                        .next_match(id, generation, handler)
                        .await?
                        .map(|event| {
                            extracted.insert("eventName".into(), Extracted::Text(event.name));
                            extracted.insert("eventId".into(), Extracted::Text(event.id));
                            bytes::Bytes::from(event.data)
                        })
                }
            };
            Ok(body.map(|body| NativeResponse {
                request: None,
                body_unavailable: None,
                ok: true,
                status: 200,
                latency: 0.0,
                duration: 0.0,
                size: body.len() as u64,
                headers: Default::default(),
                body: Some(body),
                read_once: false,
                extracted,
            }))
        };
        tokio::select! {
            message = next => message,
            _ = &mut interrupt => Ok(None),
            _ = async {
                match self.run_stop {
                    Some(stop) => stop.wait().await,
                    None => std::future::pending().await,
                }
            } => Ok(None),
        }
    }

    /// One iteration (or setup, or teardown) with its background branches: they run beside it,
    /// may end it, and end with it as their `onIterationEnd` says.
    pub(super) async fn with_branches(
        &self,
        main: impl std::future::Future<Output = Result<(), Abort>>,
    ) -> Result<(), Abort> {
        if let Some(background) = self.background.get() {
            background.end_iteration.set(0);
        }
        let result = {
            let mut main = std::pin::pin!(main);
            std::future::poll_fn(|cx| {
                if let Some(background) = self.background.get()
                    && background.end_iteration.get() == 2
                {
                    return Poll::Ready(Err(Abort::NextIteration));
                }
                if let Poll::Ready(value) = main.as_mut().poll(cx) {
                    return Poll::Ready(value);
                }
                if let Some(background) = self.background.get() {
                    background.poll(cx);
                    if background.end_iteration.get() == 2 {
                        return Poll::Ready(Err(Abort::NextIteration));
                    }
                }
                Poll::Pending
            })
            .await
        };
        let Some(background) = self.background.get() else {
            return result;
        };
        if background.branches.borrow().is_empty() {
            background.end_iteration.set(0);
            return result;
        }
        let keep = self.keep_background.get();
        let branches: Vec<Rc<Branch>> = background
            .branches
            .borrow()
            .iter()
            .filter(|b| !b.done.get())
            .cloned()
            .collect();
        let mut waits = Vec::new();
        for branch in branches {
            let end = if self.run_stopped() {
                BackgroundEnd::Wait
            } else {
                match branch.on_iteration_end {
                    BackgroundEnd::Keep if keep => continue,
                    BackgroundEnd::Keep if branch.on_test_end == BackgroundFinal::Cancel => {
                        BackgroundEnd::Cancel
                    }
                    BackgroundEnd::Keep => BackgroundEnd::Stop,
                    end => end,
                }
            };
            match end {
                BackgroundEnd::Stop => background.stop(&branch, false),
                BackgroundEnd::Cancel => background.stop(&branch, true),
                BackgroundEnd::Wait | BackgroundEnd::Keep => {}
            }
            waits.push(branch);
        }
        if !waits.is_empty() {
            self.drive(std::pin::pin!(background.wait(&waits))).await;
        }
        background.end_iteration.set(0);
        result
    }

    /// Ends every branch as its `onTestEnd` says, or at once.
    pub async fn end_background(&self, at_once: bool) {
        let Some(background) = self.background.get() else {
            return;
        };
        if background.branches.borrow().is_empty() {
            background.clear();
            return;
        }
        let branches: Vec<Rc<Branch>> = background
            .branches
            .borrow()
            .iter()
            .filter(|b| !b.done.get())
            .cloned()
            .collect();
        for branch in &branches {
            background.stop(
                branch,
                at_once || (!self.run_stopped() && branch.on_test_end == BackgroundFinal::Cancel),
            );
        }
        if !branches.is_empty() {
            self.drive(std::pin::pin!(background.wait(&branches))).await;
        }
        background.clear();
    }
}

impl<'p> User<'p> {
    pub(super) async fn start_js_background(
        &self,
        flow: &'p crate::program::JsFlow,
        options: serde_json::Value,
        callback: v8::Global<v8::Function>,
        child: v8::Global<v8::Object>,
    ) -> Result<String, String> {
        let background = self
            .background
            .get_or_init(|| Box::new(Backgrounds::new()));
        let me = self.me.upgrade().ok_or("background user unavailable")?;
        let key_text = options.get("key").and_then(serde_json::Value::as_str);
        let key = key_text.map(|name| {
            let mut keys = self.js_background_keys.borrow_mut();
            let next = keys.len() + 1;
            *keys.entry(name.to_owned()).or_insert(next)
        });
        let previous = key.and_then(|key| {
            background
                .branches
                .borrow()
                .iter()
                .find(|b| b.key == Some(key) && !b.done.get())
                .cloned()
        });
        let if_running: IfRunning = js_option(&options, "ifRunning")?.unwrap_or_default();
        if let Some(previous) = previous {
            match if_running {
                IfRunning::Skip => return Ok(key_text.unwrap_or_default().to_owned()),
                IfRunning::Restart => {
                    background.stop(&previous, false);
                    previous.ended().await;
                }
                IfRunning::Wait => previous.ended().await,
            }
        }
        let branch = Rc::new(Branch {
            key,
            on_iteration_end: js_option(&options, "onIterationEnd")?.unwrap_or_default(),
            on_test_end: js_option(&options, "onTestEnd")?.unwrap_or_default(),
            on_error: js_option(&options, "onError")?.unwrap_or_default(),
            stop: Cell::new(false),
            cancel: Cell::new(false),
            failed: Cell::new(false),
            done: Cell::new(false),
            ended: Notify::new(),
            interrupt: Notify::new(),
        });
        let own = branch.clone();
        let future = BRANCH.scope(branch.clone(), async move {
            let result = Box::pin(me.js_flow_inner(flow, None, Some(callback), Some(child))).await;
            if result.is_err() {
                own.failed.set(true);
            }
            if own.failed.get()
                && !own.stop.get()
                && let Some(background) = me.background.get()
            {
                match own.on_error {
                    BackgroundError::EndIteration => background
                        .end_iteration
                        .set(background.end_iteration.get().max(1)),
                    BackgroundError::EndIterationNow => {
                        background.end_iteration.set(2);
                        background.wake();
                    }
                    _ => {}
                }
            }
        });
        background.branches.borrow_mut().push(branch.clone());
        background
            .futures
            .borrow_mut()
            .push((branch, Box::pin(future)));
        background.wake();
        Ok(key_text.unwrap_or_default().to_owned())
    }
    pub(super) async fn control_js_background(
        &self,
        key: &str,
        action: &str,
    ) -> Result<(), String> {
        let background = self
            .background
            .get()
            .ok_or("unknown background key")?;
        let key = self
            .js_background_keys
            .borrow()
            .get(key)
            .copied()
            .ok_or("unknown background key")?;
        let branch = background
            .branches
            .borrow()
            .iter()
            .find(|b| b.key == Some(key) && !b.done.get())
            .cloned();
        if let Some(branch) = branch {
            match action {
                "join" => {}
                "drain" => background.stop(&branch, false),
                "cancel" => background.stop(&branch, true),
                _ => return Err("background stop mode must be drain or cancel".into()),
            }
            tokio::time::timeout(Duration::from_secs(5), branch.ended())
                .await
                .map_err(|_| "background cleanup exceeded 5s".to_owned())?;
        }
        Ok(())
    }
}

fn js_option<T: serde::de::DeserializeOwned>(
    options: &serde_json::Value,
    name: &str,
) -> Result<Option<T>, String> {
    options
        .get(name)
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map_err(|e| format!("invalid {name}: {e}"))
}
