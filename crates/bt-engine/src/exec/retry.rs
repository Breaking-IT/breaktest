//! `retry` and `endIfFailed`.
//!
//! An attempt is known to the steps it runs through the `ATTEMPT` task-local, as a background
//! branch is through `BRANCH`: a failure inside it ends the attempt instead of applying the
//! workload's `onError`, and the results it records carry its number. Nothing is kept per user;
//! the attempt lives on the stack of the running `retry` step. A background branch started
//! inside an attempt is polled outside it, so its results and failures are its own.

use super::*;
use crate::metrics::Kept;
use bt_plan::model::{EndIfFailed, RetryReport};

tokio::task_local! {
    static ATTEMPT: Rc<Attempt>;
}

/// One attempt of a running `retry`.
pub struct Attempt {
    /// 1-based.
    pub number: u32,
    /// Results wait here until the attempt is known to count: `report: last`, not the final
    /// attempt.
    hold: bool,
    held: RefCell<Vec<Kept>>,
    /// The attempt of an enclosing `retry`, if any.
    parent: Option<Rc<Attempt>>,
}

impl Attempt {
    pub(super) fn flow(number:u32,hold:bool,parent:Option<Rc<Attempt>>)->Rc<Self>{Rc::new(Self{number,hold,held:RefCell::new(Vec::new()),parent})}
    pub(super) async fn scope<F:Future>(self:Rc<Self>,future:F)->F::Output{ATTEMPT.scope(self,future).await}
    pub(super) fn sync_scope<T>(self:Rc<Self>,body:impl FnOnce()->T)->T{ATTEMPT.sync_scope(self,body)}
    /// The innermost attempt the running step is in.
    pub fn current() -> Option<Rc<Attempt>> {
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
        if !self.program.retry {
            return None;
        }
        ATTEMPT.try_with(|_| Abort::FailedAttempt).ok()
    }

    pub(super) async fn retry(&self, retry: &'p crate::program::Retry, tx: Option<&Tx>) -> Result<(), Abort> {
        let parent = Attempt::current();
        // A transaction around the retry takes the outcome of the last attempt.
        let before = tx.map(|t| (t.failed.get(), t.sent.get(), t.received.get()));
        let attempts = u64::from(retry.times) + 1;
        let mut factor = 1.0;
        for number in 1..=attempts {
            let last = number == attempts;
            let attempt = Rc::new(Attempt {
                number: number.min(u64::from(u32::MAX)) as u32,
                hold: retry.report == RetryReport::Last && !last,
                held: RefCell::new(Vec::new()),
                parent: parent.clone(),
            });
            let result = ATTEMPT.scope(attempt.clone(), self.run(&retry.steps, tx)).await;
            if result != Err(Abort::FailedAttempt) || last {
                attempt.release(&self.recorder);
                return match result {
                    // All attempts failed: now the workload's `onError` (or an enclosing
                    // attempt, or the background's `onError`) applies.
                    Err(Abort::FailedAttempt) => self.error_abort(),
                    other => other,
                };
            }
            // Another attempt: this one's results are dropped with `report: last`.
            drop(attempt);
            if let (Some(tx), Some((failed, sent, received))) = (tx, before) {
                tx.failed.set(failed);
                if retry.report == RetryReport::Last {
                    tx.sent.set(sent);
                    tx.received.set(received);
                }
            }
            if let Some(wait) = &retry.wait {
                let pause = wait.pick(&mut self.rng.borrow_mut());
                let pause = Duration::try_from_secs_f64(pause.as_secs_f64() * factor).unwrap_or(Duration::MAX);
                factor *= retry.backoff;
                if !self.skips_pauses() && !pause.is_zero() {
                    self.sleep(pause).await;
                }
            }
            if let Some(abort) = self.interrupted() {
                return Err(abort);
            }
        }
        Ok(())
    }

    /// `endIfFailed`: ends the iteration, user or test when something failed in it.
    pub(super) fn end_if_failed(&self, level: EndIfFailed) -> Result<(), Abort> {
        if !self.failed.get() {
            return Ok(());
        }
        Err(match level {
            EndIfFailed::Iteration => Abort::NextIteration,
            EndIfFailed::User => Abort::StopUser,
            EndIfFailed::Test => Abort::StopTest,
        })
    }
}
