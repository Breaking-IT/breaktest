//! `vu.retry` attempts.
//!
//! An attempt is known to the requests it runs through the `ATTEMPT` task-local, as a
//! background branch is through `BRANCH`: a failure inside it ends the attempt instead of
//! applying the flow's `onError`, and the results it records carry its number. A background
//! branch started inside an attempt is polled outside it, so its results and failures are its
//! own.

use super::*;
use crate::metrics::Kept;

tokio::task_local! {
    static ATTEMPT: Rc<Attempt>;
}

thread_local! {
    static ACTIVE_ATTEMPTS: Cell<usize> = const { Cell::new(0) };
}

/// One attempt of a running `vu.retry`.
pub struct Attempt {
    /// 1-based.
    pub number: u32,
    /// Results wait here until the attempt is known to count: `report: last`, not the final
    /// attempt.
    hold: bool,
    held: RefCell<Vec<Kept>>,
    /// The attempt of an enclosing `vu.retry`, if any.
    parent: Option<Rc<Attempt>>,
}

impl Drop for Attempt {
    fn drop(&mut self) {
        ACTIVE_ATTEMPTS.with(|count| count.set(count.get().saturating_sub(1)));
    }
}

impl Attempt {
    pub(super) fn flow(number: u32, hold: bool, parent: Option<Rc<Attempt>>) -> Rc<Self> {
        ACTIVE_ATTEMPTS.with(|count| count.set(count.get() + 1));
        Rc::new(Self {
            number,
            hold,
            held: RefCell::new(Vec::new()),
            parent,
        })
    }
    // Returning the task-local future directly keeps a second request-sized slot out of the caller.
    pub(super) fn scope<F: Future>(self: Rc<Self>, future: F) -> impl Future<Output = F::Output> {
        ATTEMPT.scope(self, future)
    }
    pub(super) fn sync_scope<T>(self: Rc<Self>, body: impl FnOnce() -> T) -> T {
        ATTEMPT.sync_scope(self, body)
    }
    /// The innermost attempt the running step is in.
    #[inline]
    pub fn current() -> Option<Rc<Attempt>> {
        if ACTIVE_ATTEMPTS.with(Cell::get) == 0 {
            return None;
        }
        ATTEMPT.try_with(Rc::clone).ok()
    }

    /// The nearest attempt, this one or an enclosing one, that holds its results.
    pub fn holder(self: &Rc<Self>) -> Option<Rc<Attempt>> {
        let mut at = Some(self.clone());
        while let Some(attempt) = at {
            if attempt.hold {
                return Some(attempt);
            }
            at = attempt.parent.clone();
        }
        None
    }

    pub fn hold(&self, kept: Kept) {
        self.held.borrow_mut().push(kept);
    }

    /// The attempt counts: what it held goes to an enclosing attempt that holds, or is recorded.
    pub(super) fn release(&self, recorder: &RefCell<crate::metrics::Recorder>) {
        let held = std::mem::take(&mut *self.held.borrow_mut());
        if held.is_empty() {
            return;
        }
        match self.parent.as_ref().and_then(|p| p.holder()) {
            Some(holder) => holder.held.borrow_mut().extend(held),
            None => {
                let mut recorder = recorder.borrow_mut();
                for kept in &held {
                    recorder.write_kept(kept);
                }
            }
        }
    }
}

impl<'p> User<'p> {
    /// Inside an attempt, a failure ends the attempt (`None` outside one).
    #[inline]
    pub(super) fn attempt_failed(&self) -> Option<Abort> {
        if ACTIVE_ATTEMPTS.with(Cell::get) == 0 {
            return None;
        }
        ATTEMPT.try_with(|_| Abort::FailedAttempt).ok()
    }
}
