//! One worker thread's share of the load: closed-model users, open-model arrivals, and the
//! setup and teardown flows.

use super::*;
use bt_live::println;
use std::cell::Cell;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

// The controller may hold a generator at a barrier for the full duration
// of a peer's flow. Keep the current-thread runtime available for telemetry.
async fn wait_for_step(wait: &StepBarrier, group: &'static str, index: usize) {
    let wait = wait.clone();
    tokio::task::spawn_blocking(move || wait(group, index))
        .await
        .expect("step barrier failed");
}

/// Why a virtual-user task ended without finishing.
fn user_failure(error: tokio::task::JoinError) -> String {
    if error.is_panic() {
        let panic = error.into_panic();
        format!("a virtual user failed: {}", panic_message(panic.as_ref()))
    } else {
        format!("a virtual user was cancelled: {error}")
    }
}

/// Reap completed arrivals even while the next scheduled arrival is far in the future.
async fn wait_for_arrival(
    running: &mut tokio::task::JoinSet<()>,
    wait: impl std::future::Future<Output = bool>,
) -> Result<bool, tokio::task::JoinError> {
    tokio::pin!(wait);
    loop {
        tokio::select! {
            biased;
            Some(result) = running.join_next(), if !running.is_empty() => result?,
            arrived = &mut wait => return Ok(arrived),
        }
    }
}

pub(super) fn user_limit(max: u32) -> Arc<Semaphore> {
    Arc::new(Semaphore::new(max as usize))
}

/// One counter per workload, shared across every local scheduler thread.
/// Closing admission must wake ramp, capacity and pacing waits, but never
/// cancel an iteration that already owns a place.
pub(super) struct IterationLimit {
    left: std::sync::atomic::AtomicU32,
    exhausted: tokio::sync::Notify,
}

impl IterationLimit {
    pub(super) fn new(max: u32) -> Self {
        Self {
            left: max.into(),
            exhausted: tokio::sync::Notify::new(),
        }
    }

    fn claim(&self) -> bool {
        match self
            .left
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1))
        {
            Ok(1) => {
                self.exhausted.notify_waiters();
                true
            }
            Ok(_) => true,
            Err(_) => false,
        }
    }
}

pub(super) struct UserLimits {
    pub(super) iterations: Option<IterationLimit>,
    pub(super) flow: Option<Arc<Semaphore>>,
    pub(super) test: Option<Arc<Semaphore>>,
}

type Permits = [Option<OwnedSemaphorePermit>; 2];

impl UserLimits {
    fn claim(&self) -> bool {
        self.iterations.as_ref().is_none_or(IterationLimit::claim)
    }

    async fn while_available<T>(&self, wait: impl std::future::Future<Output = T>) -> Option<T> {
        let Some(limit) = &self.iterations else {
            return Some(wait.await);
        };
        let exhausted = limit.exhausted.notified();
        if limit.left.load(Ordering::Relaxed) == 0 {
            return None;
        }
        tokio::select! {
            biased;
            _ = exhausted => None,
            result = wait => Some(result),
        }
    }

    fn try_acquire(&self) -> Option<Permits> {
        let take = |limit: &Option<Arc<Semaphore>>| {
            limit
                .as_ref()
                .map(|s| s.clone().try_acquire_owned())
                .transpose()
                .ok()
        };
        Some([take(&self.flow)?, take(&self.test)?])
    }

    async fn acquire(&self) -> Permits {
        async fn take(limit: &Option<Arc<Semaphore>>) -> Option<OwnedSemaphorePermit> {
            Some(
                limit
                    .as_ref()?
                    .clone()
                    .acquire_owned()
                    .await
                    .expect("user limits stay open"),
            )
        }
        // A user waiting for its flow must leave test capacity available to other flows.
        [take(&self.flow).await, take(&self.test).await]
    }
}

/// The slot numbers of one workload (`vu.slot`), shared by the worker threads: a slot that
/// starts takes the lowest free number, so they stay low and dense, and one that ends gives
/// it back with the iterations run under it (`vu.slotIteration` goes on counting from there).
#[derive(Default)]
pub(super) struct SlotNumbers(std::sync::Mutex<SlotTable>);

#[derive(Default)]
struct SlotTable {
    /// Per number (index + 1), the iterations run under it.
    iterations: Vec<u64>,
    /// Numbers given back, lowest first.
    free: std::collections::BinaryHeap<std::cmp::Reverse<usize>>,
}

impl SlotNumbers {
    fn take(numbers: &Arc<[SlotNumbers]>, workload: usize) -> SlotLease {
        let mut table = numbers[workload]
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let index = match table.free.pop() {
            Some(std::cmp::Reverse(index)) => index,
            None => {
                table.iterations.push(0);
                table.iterations.len() - 1
            }
        };
        let iterations = table.iterations[index];
        drop(table);
        SlotLease {
            numbers: numbers.clone(),
            workload,
            index,
            iterations,
            ran: Cell::new(0),
        }
    }
}

/// A slot's number, held until the slot ends.
pub(super) struct SlotLease {
    numbers: Arc<[SlotNumbers]>,
    workload: usize,
    index: usize,
    /// The iterations run under the number before this slot took it.
    iterations: u64,
    /// The iterations this slot ran.
    ran: Cell<u64>,
}

impl SlotLease {
    /// Gives a user of the slot its number and the slot's iteration count.
    fn enter(&self, user: &User<'_>, done: u64) {
        self.ran.set(done);
        if let Some(state) = user.script.as_deref() {
            state.slot_iteration.set(self.iterations + done);
        }
    }

    fn number(&self) -> u32 {
        self.index as u32 + 1
    }
}

impl Drop for SlotLease {
    fn drop(&mut self) {
        let mut table = self.numbers[self.workload]
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        table.iterations[self.index] = self.iterations + self.ran.get();
        table.free.push(std::cmp::Reverse(self.index));
    }
}

/// Counts an admitted arrival until its task finishes, unwinds or is cancelled.
struct ArrivalSlot {
    _permits: Permits,
    progress: Arc<Progress>,
}

impl ArrivalSlot {
    fn reserve(limits: &UserLimits, progress: Arc<Progress>) -> Option<Self> {
        let Some(permits) = limits.try_acquire() else {
            progress.dropped_arrivals.fetch_add(1, Ordering::Relaxed);
            return None;
        };
        if !limits.claim() {
            return None;
        }
        progress.start_user();
        Some(Self {
            _permits: permits,
            progress,
        })
    }
}

impl Drop for ArrivalSlot {
    fn drop(&mut self) {
        self.progress.change_users(-1, 0, 1);
    }
}

pub(super) struct Worker {
    pub(super) script_stop: Arc<AtomicBool>,
    pub(super) run_stop: crate::exec::RunStop,
    pub(super) schedule_stop: crate::exec::RunStop,
    /// Holds the workload timeline, or step boundaries during validation.
    pub(super) pause: Option<Arc<crate::Pause>>,
    pub(super) schedule: Option<Arc<schedule::Schedule>>,
    /// Per-worker local mirror of `schedule.hard_stop.end`, so tasks never contend on the
    /// global cross-worker `Notify` waiter mutex or atomic state.
    pub(super) local_hard_stop: Option<crate::exec::LocalSignal>,
    pub(super) program: Arc<Program>,
    /// The TLS configuration of each flow's users, by flow id.
    pub(super) tls: Arc<std::collections::HashMap<String, Arc<Tls>>>,
    pub(super) dns: Dns,
    pub(super) recorder: Rc<RefCell<Recorder>>,
    pub(super) stop: Arc<AtomicBool>,
    pub(super) started: Instant,
    pub(super) validate: bool,
    pub(super) test: String,
    pub(super) validation_test: Option<Arc<LoadTest>>,
    pub(super) scripts: Option<Rc<RefCell<crate::script::Engine>>>,
    /// Where browser flows connect, in a run with one: each user gets a session.
    pub(super) browser: Option<Arc<crate::browser::Config>>,
    /// Numbers users across all workers, starting at 1.
    pub(super) users: Arc<std::sync::atomic::AtomicU64>,
    /// Per workload, when the test runs them in sequence.
    pub(super) step_barrier: Option<super::StepBarrier>,
    pub(super) gates: Option<Arc<[Gate]>>,
    pub(super) limits: Arc<[UserLimits]>,
    /// Per workload, the numbers of its running slots.
    pub(super) slots: Arc<[SlotNumbers]>,
    /// The first virtual user that failed (panicked) on this worker.
    pub(super) failure: RefCell<Option<String>>,
    /// Browser sessions of users that ended, for the next new users of this worker.
    pub(super) browsers: crate::browser::Pool,
}

impl Worker {
    /// A virtual-user task has ended. One that panicked ends the run: the others stop, and
    /// what was measured is kept.
    pub(super) fn joined(&self, outcome: Result<(), tokio::task::JoinError>) {
        if let Err(error) = outcome {
            self.stop.store(true, Ordering::Release);
            self.failure
                .borrow_mut()
                .get_or_insert_with(|| user_failure(error));
        }
    }

    pub(super) fn stopping(&self) -> bool {
        self.stop.load(Ordering::Relaxed) || self.script_stop.load(Ordering::Relaxed)
    }

    fn test(&self) -> &LoadTest {
        self.validation_test
            .as_deref()
            .unwrap_or_else(|| &self.program.tests[&self.test])
    }

    fn workload(&self, index: usize) -> &Workload {
        &self.test().workloads[index]
    }

    /// A user of `slot`; `done`: the iterations the slot ran before it.
    fn user(&self, workload: &Workload, index: usize, slot: &SlotLease, done: u64) -> User<'_> {
        let mut user = self.create_user(&workload.flow, None, index);
        user.fresh_iteration = workload.new_user_each_iteration;
        if let Some(session) = user.browser.as_mut() {
            session.single_iteration = workload.new_user_each_iteration
                || matches!(
                    workload.shape,
                    Shape::Open { .. } | Shape::Closed { loops: Some(1), .. }
                );
        }
        if let Some(state) = user.script.as_mut() {
            state.workload = workload.name.clone();
            state.slot = slot.number();
        }
        slot.enter(&user, done);
        user
    }

    /// When the load must have stopped; none in a validation run.
    fn deadline(&self) -> Option<tokio::time::Instant> {
        (!self.validate)
            .then(|| tokio::time::Instant::from_std(self.started + self.test().duration))
    }

    /// A user of `flow`, under the flow's profile and overrides. `on_error` replaces the flow's.
    fn create_user(&self, flow: &str, on_error: Option<OnError>, index: usize) -> User<'_> {
        let (flow_id, flow) = self
            .program
            .flows
            .get_key_value(flow)
            .expect("compiled flow");
        let mut client = Client::new(
            self.tls[flow_id].clone(),
            self.dns.clone(),
            flow.route.clone(),
            flow.cookies,
            self.program.connect_timeout,
        );
        client.generator_source = fastrand::choice(&self.program.source_ips).copied();
        // A validation run for the Studio shows each exchange as it went over the wire, and so
        // does a Studio load run that shows failures live. DB error details are put together
        // only for requests that fail, so a load run without the Studio keeps capture off.
        client.capture.set(
            (self.validate && self.recorder.borrow().json) || self.recorder.borrow().studio_details,
        );
        let id = self.users.fetch_add(1, Ordering::Relaxed) + 1;
        let mut user = User::new(
            &self.program,
            client,
            self.recorder.clone(),
            on_error.unwrap_or(flow.on_error),
            self.scripts.clone(),
            id,
            self.validate,
        );
        if !self.validate {
            user.run_stop = Some(&self.run_stop);
        }
        if let Some(config) = &self.browser {
            let session = Box::new(crate::browser::Session::new(config.clone()));
            // A browser flow's user takes over the session of a user that ended before it on
            // this worker, when that one's context was made with the same settings.
            if flow.browser {
                session.use_settings(&flow.steps.browser);
                let recorder = self.recorder.borrow();
                session.set_details(
                    self.validate && recorder.json,
                    self.validate,
                    recorder.studio_details || recorder.wants.error_details,
                    recorder.wants.error_details,
                );
                drop(recorder);
                if let Some(idle) = session.reuse_key().and_then(|key| self.browsers.take(&key)) {
                    session.adopt(idle);
                }
            }
            user.browser = Some(session);
        }
        if self.validate {
            user.validation_flow = Some((flow_id, &flow.name));
            user.pause = self.pause.clone();
        }
        if !user.csv_cursors.borrow().is_empty() {
            user.csv_cursors.borrow_mut()[0] = index;
        }
        if let Some(profile) = flow
            .profile
            .as_deref()
            .and_then(|name| self.program.profiles.get(name))
        {
            for (slot, value) in &profile.values {
                user.set(*slot, user.render(value));
            }
            user.profile_data = &profile.data;
        }
        // The flow's own variables win from the profile's.
        for (slot, value) in &flow.variables {
            user.set(*slot, user.render(value));
        }
        user
    }

    pub(super) async fn lifecycle(&self, flows: &[String], teardown: bool) {
        // One flow after the other: each can take over the browser session of the one before.
        let _browsers = self.browsers.slot();
        for (i, name) in flows.iter().enumerate() {
            if (self.validate || !teardown) && self.stopping() {
                break;
            }
            if let Some(wait) = &self.step_barrier {
                wait_for_step(wait, if teardown { "teardown" } else { "setup" }, i).await;
                if !teardown && self.stopping() {
                    break;
                }
            }
            let test = self.test();
            let index = test.workloads.len() + i + if teardown { test.setup.len() } else { 0 };
            let mut user = self.create_user(name, Some(OnError::StopTest), index);
            // Graceful stop ends workload requests, but test-level cleanup
            // must still issue its own requests. Validation cancels separately.
            if teardown {
                user.run_stop = None;
            }
            let user = crate::exec::Held::new(user);
            let flow = &self.program.flows[name];
            if self.validate && self.recorder.borrow().trace && !self.recorder.borrow().json {
                let phase = if teardown { "teardown" } else { "setup" };
                println!("\nFlow `{}` ({phase})", flow.name);
            }
            let progress = self.recorder.borrow().progress.clone();
            progress.start_user();
            let setup = match user.profile_rows() {
                Ok(()) => self.iteration(&user, &flow.setup).await,
                ended => ended,
            };
            let result = if setup.is_ok() {
                self.iteration(&user, &flow.steps).await
            } else {
                setup
            };
            let stopped = self.validate && self.stopping();
            end_background(&user, stopped, stopped).await;
            let cleanup = self.iteration(&user, &flow.teardown).await;
            if matches!(result, Err(Abort::StopTest)) || matches!(cleanup, Err(Abort::StopTest)) {
                self.script_stop.store(true, Ordering::Relaxed);
            }
            if result.is_ok() && cleanup.is_ok() && !self.stopping() {
                self.hand_over_browser(&user);
            }
            drop(user);
            progress.change_users(-1, 0, 1);
        }
    }

    /// Validation cancellation drops the active flow future, including all parallel requests.
    /// Load runs observe Stop at request boundaries and during pauses.
    async fn iteration<'p>(
        &self,
        user: &User<'p>,
        steps: &'p crate::program::JsFlow,
    ) -> Result<(), Abort> {
        if !self.validate {
            return user.iteration(steps).await;
        }
        tokio::select! {
            biased;
            _ = async {
                while !self.stopping() {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                // Set before the flow is dropped: what it has in flight is interrupted.
                user.ending.set(true);
            } => Err(Abort::StopTest),
            result = user.iteration(steps) => result,
        }
    }

    /// Scheduling delays must not hold up an externally requested stop.
    async fn wait_until(&self, deadline: tokio::time::Instant) -> bool {
        if self.stopping() {
            return false;
        }
        if tokio::time::Instant::now() >= deadline {
            return !self.stopping();
        }
        tokio::select! {
            _ = self.schedule_stop.wait() => false,
            _ = tokio::time::sleep_until(deadline) => !self.stopping(),
        }
    }

    fn schedule_clock(&self) -> Option<&crate::Pause> {
        self.pause.as_deref().filter(|_| !self.validate)
    }

    fn schedule_now(&self) -> tokio::time::Instant {
        self.schedule_clock()
            .map_or_else(tokio::time::Instant::now, |p| p.schedule_now().into())
    }

    async fn wait_schedule(&self, deadline: tokio::time::Instant) -> bool {
        let Some(clock) = self.schedule_clock() else {
            return self.wait_until(deadline).await;
        };
        tokio::select! {
            _ = self.schedule_stop.wait() => false,
            _ = clock.wait_until(deadline) => !self.stopping(),
        }
    }

    /// When workload `index` starts: the run start, or in a sequence the end of the workload
    /// before it. `None` when the run is stopped while waiting.
    async fn start_of(&self, index: usize) -> Option<tokio::time::Instant> {
        let mut base = self.started;
        if let Some(gates) = &self.gates
            && let Some(before) = (0..index).rev().find(|&j| gates[j].tasks > 0)
        {
            let gate = &gates[before];
            loop {
                let notified = gate.notify.notified();
                if let Some(ended) = gate.ended.get() {
                    base = *ended;
                    break;
                }
                if self.stopping() {
                    return None;
                }
                tokio::select! {
                    _ = notified => {}
                    _ = self.schedule_stop.wait() => return None,
                }
            }
        }
        Some(tokio::time::Instant::from_std(base))
    }

    pub(super) async fn task_ended(&self, index: usize) {
        if let Some(gate) = self.gates.as_ref().map(|gates| &gates[index])
            && gate.left.fetch_sub(1, Ordering::AcqRel) == 1
        {
            if let Some(wait) = &self.step_barrier
                && index + 1 < self.test().workloads.len()
                && !self.stopping()
            {
                wait_for_step(wait, "flows", index + 1).await;
            }
            let _ = gate.ended.set(self.schedule_now().into_std());
            gate.notify.notify_waiters();
        }
    }

    /// The ramp and permit waits only live until the slot starts. Return the
    /// permits to the slot so it keeps them through sleeps and pacing.
    async fn start_slot(
        &self,
        index: usize,
        after: Duration,
        until: Option<Duration>,
    ) -> Option<(Option<Permits>, Option<tokio::time::Instant>)> {
        let workload = self.workload(index);
        let base = if self.validate {
            tokio::time::Instant::now()
        } else {
            self.start_of(index).await?
        };
        // The test's duration is the hard stop; a stage that removes this user, or the user's
        // own duration, ends it after its iteration.
        let (deadline, stage_end) = if self.validate {
            (None, None)
        } else {
            (self.deadline(), until.map(|u| base + u))
        };
        if deadline.is_some_and(|d| base + after >= d) {
            return None;
        }
        if self.validate {
            if self.recorder.borrow().json {
                println!(
                    "{}",
                    serde_json::json!({ "type": "flow", "name": self.program.flows[&workload.flow].name })
                );
            } else if self.recorder.borrow().trace {
                println!("\nFlow `{}`", self.program.flows[&workload.flow].name);
            }
        }
        if !self.wait_schedule(base + after).await {
            return None;
        }
        let limits = &self.limits[index];
        let permits = if let Some(end) = deadline
            && (limits.flow.is_some() || limits.test.is_some())
        {
            let expires = stage_end.map_or(end, |u| end.min(u));
            tokio::select! {
                biased;
                _ = self.wait_schedule(expires) => return None,
                permits = limits.acquire() => Some(permits),
            }
        } else {
            None
        };
        let schedule_end = stage_end.into_iter().chain(deadline).min();
        // A permit can become available while the schedule is held.
        if permits.is_some()
            && (!self.wait_schedule(base + after).await
                || schedule_end.is_some_and(|end| self.schedule_now() >= end))
        {
            return None;
        }
        Some((
            permits,
            stage_end.filter(|end| deadline.is_none_or(|hard| *end < hard)),
        ))
    }

    pub(super) async fn closed_user(&self, index: usize, after: Duration, until: Option<Duration>) {
        let limits = &self.limits[index];
        let Some(Some((_permits, retire_at))) = limits
            .while_available(Box::pin(self.start_slot(index, after, until)))
            .await
        else {
            return;
        };
        if !limits.claim() {
            return;
        }
        let workload = self.workload(index);
        let steps = &self.program.flows[&workload.flow].steps;
        let (user_duration, iterations, pacing) = match &workload.shape {
            Shape::Closed { .. } if self.validate => (None, Some(1), None),
            Shape::Closed {
                loops,
                user_duration,
                pacing,
                ..
            } => (*user_duration, *loops, *pacing),
            Shape::Open { .. } => (None, Some(1), None),
        };
        let hard_stop = self.schedule.as_ref().map(|s| s.hard_stop.end.as_ref());
        let local_hard_stop = self.local_hard_stop.as_ref();
        let retire = self
            .schedule
            .as_ref()
            .and_then(|s| retire_at.map(|end| s.retire_at(end)));
        let leaving = retire.as_ref().map(|a| a.end.as_ref()).or(hard_stop);
        let mut interrupted = std::pin::pin!(wait_for_local_or_end(local_hard_stop, hard_stop));
        let mut leave_pacing = pacing.map(|_| {
            Box::pin(wait_for_leaving(
                retire.as_ref().map(|a| a.end.as_ref()),
                local_hard_stop,
                hard_stop,
            ))
        });
        let own_end = user_duration
            .filter(|_| !self.validate)
            .map(|d| tokio::time::Instant::now() + d);
        let progress = self.recorder.borrow().progress.clone();
        let flow = &self.program.flows[&workload.flow];
        let mut done = 0u64;
        let can_continue = |done: u64| {
            !self.stopping()
                && iterations.is_none_or(|n| done < n)
                && own_end.is_none_or(|end| tokio::time::Instant::now() < end)
                && !leaving.is_some_and(schedule::End::reached)
                && !(retire.is_some() && hard_stop.is_some_and(schedule::End::reached))
        };
        // The slot is one active user from here until it ends, through the pacing waits
        // between the new users of `newUserEachIteration`; each of those users is counted as
        // started and finished.
        progress.start_user();
        let _browsers = self.browsers.slot();
        let slot = SlotNumbers::take(&self.slots, index);
        let mut first = true;
        loop {
            // The slot outlives each fresh user. Release its execution future,
            // including the setup, iteration and teardown state, before parking
            // on a final sleep or pacing timer.
            let (next_user_at, wait) =
                Box::pin(async {
                    let user = crate::exec::Held::new(self.user(workload, index, &slot, done));
                    if let Some(background) = &user.background {
                        background.keep.set(!workload.new_user_each_iteration);
                    }
                    if !std::mem::take(&mut first) {
                        progress.change_users(0, 1, 0);
                    }
                    // When the next iteration may start: after the pacing, within the test and stage.
                    let next_at = |began: tokio::time::Instant| {
                        pacing
                            .map(|p| began + p.pick(&mut user.rng.borrow_mut()))
                            .unwrap_or(began)
                    };
                    // A stopped user (a failed setup, `stopUser`, `vu.stop("user")`) ends only itself
                    // when every iteration has a new user anyway: the slot starts the next user after
                    // the pacing. A data file that ran out ends the slot, as every new user would stop
                    // on it too; so does a stopped returning user.
                    let slot_goes_on = |outcome: &Result<(), Abort>| {
                        matches!(outcome, Err(Abort::StopUser))
                            && workload.new_user_each_iteration
                            && !user.data_ended.get()
                    };
                    let setup_began = tokio::time::Instant::now();
                    let mut outcome = match user.profile_rows() {
                        Ok(()) => self.iteration(&user, &flow.setup).await,
                        error => error,
                    };
                    let mut next_user_at = None;
                    if slot_goes_on(&outcome) {
                        // The failed setup counts as this user's iteration, so an iteration limit ends
                        // a slot whose setup keeps failing.
                        done += 1;
                        next_user_at = Some(next_at(setup_began));
                    }
                    while outcome.is_ok() && can_continue(done) {
                        // Pacing is measured from the start of the iteration.
                        let began = (pacing.is_some() || workload.new_user_each_iteration)
                            .then(tokio::time::Instant::now);
                        outcome = if hard_stop.is_some() {
                            until_deadline(
                                &user,
                                interrupted.as_mut(),
                                std::pin::pin!(self.iteration(&user, steps)),
                            )
                            .await
                        } else {
                            self.iteration(&user, steps).await
                        };
                        done += 1;
                        if matches!(outcome, Err(Abort::StopTest)) || !can_continue(done) {
                            break;
                        }
                        if matches!(outcome, Err(Abort::StopUser)) && !slot_goes_on(&outcome) {
                            break;
                        }
                        if let Some(began) = began {
                            let next = next_at(began);
                            if workload.new_user_each_iteration {
                                next_user_at = Some(next);
                                break;
                            }
                            if let Some(leaving) = &mut leave_pacing
                                && !user
                                    .drive(std::pin::pin!(limits.while_available(
                                        self.wait_pacing(next, own_end, leaving.as_mut())
                                    )))
                                    .await
                                    .unwrap_or(false)
                            {
                                break;
                            }
                        }
                        if !can_continue(done) || !limits.claim() {
                            break;
                        }
                        user.iteration.set(done);
                        slot.enter(&user, done);
                        outcome = user.profile_rows();
                    }
                    slot.ran.set(done);
                    if matches!(outcome, Err(Abort::StopTest)) {
                        self.script_stop.store(true, Ordering::Relaxed);
                    }
                    let stopped = self.stopping();
                    let ending = stopped || hard_stop.is_some_and(schedule::End::reached);
                    end_background(&user, self.validate && stopped, ending).await;
                    let cleanup = self.iteration(&user, &flow.teardown).await;
                    if matches!(cleanup, Err(Abort::StopTest)) {
                        self.script_stop.store(true, Ordering::Relaxed);
                    }
                    // A user that ended normally hands its browser session to the slot's next user, or
                    // another's of this worker.
                    if next_user_at.is_some() && outcome.is_ok() && cleanup.is_ok() && !ending {
                        self.hand_over_browser(&user);
                    }
                    (next_user_at, user.terminal_wait.take())
                })
                .await;
            if let Some(until) = wait {
                // Like an ordinary vu.sleep, drain past stage retirement but
                // interrupt on Stop or the test deadline. Keep the permit and VU.
                tokio::select! {
                    _ = tokio::time::sleep_until(until) => {},
                    _ = self.run_stop.wait() => {},
                    _ = interrupted.as_mut() => {},
                }
            }
            progress.change_users(0, 0, 1);
            let Some(next) = next_user_at else { break };
            if let Some(leaving) = &mut leave_pacing
                && !limits
                    .while_available(Box::pin(self.wait_pacing(next, own_end, leaving.as_mut())))
                    .await
                    .unwrap_or(false)
            {
                break;
            }
            if !can_continue(done) || !limits.claim() {
                break;
            }
        }
        progress.change_users(-1, 0, 0);
    }

    async fn wait_pacing(
        &self,
        next: tokio::time::Instant,
        own_end: Option<tokio::time::Instant>,
        leaving: std::pin::Pin<&mut impl std::future::Future<Output = ()>>,
    ) -> bool {
        tokio::select! {
            biased;
            _ = leaving => false,
            ready = self.wait_until(own_end.map_or(next, |end| next.min(end))) => ready,
        }
    }

    /// The user ended normally: its browser session waits for the next new user of this worker,
    /// when it can be reset to a new user's state.
    fn hand_over_browser(&self, user: &User<'_>) {
        if let Some(idle) = user.browser_handover() {
            self.browsers.put(idle);
        }
    }

    /// Open model: users arrive at a rate, each runs the flow once.
    pub(super) async fn arrivals(self: &Rc<Self>, index: usize, share: u32) {
        let workload = self.workload(index);
        let Shape::Open { rate, random } = &workload.shape else {
            return;
        };
        let Some(base) = self.start_of(index).await else {
            return;
        };
        let deadline = self.deadline();
        let mut rng = fastrand::Rng::new();
        // Arrivals are counted over the whole workload; this worker takes one in `share`.
        let share = share as f64;
        let gap = |rng: &mut fastrand::Rng| {
            if *random {
                -(1.0 - rng.f64()).ln() * share
            } else {
                share
            }
        };
        let mut due = if *random {
            gap(&mut rng)
        } else {
            rng.f64() * share
        };
        let mut cursor = 0;
        let mut running = tokio::task::JoinSet::new();
        // The arrivals to come, and each one running, can take over a browser session.
        let _browsers = self.browsers.slot();
        while !self.stopping() {
            let Some(at) = rate.time_of(due, &mut cursor) else {
                break;
            };
            let arrival = base + Duration::from_secs_f64(at);
            if deadline.is_some_and(|d| arrival >= d) {
                break;
            }
            let limits = &self.limits[index];
            let Some(result) = limits
                .while_available(wait_for_arrival(&mut running, self.wait_schedule(arrival)))
                .await
            else {
                break;
            };
            match result {
                Ok(true) => {}
                Ok(false) => break,
                Err(error) => {
                    self.joined(Err(error));
                    break;
                }
            }
            due += gap(&mut rng);
            let progress = self.recorder.borrow().progress.clone();
            let Some(slot) = ArrivalSlot::reserve(&self.limits[index], progress) else {
                continue;
            };
            let worker = self.clone();
            // An arrival is a slot of one user and one iteration.
            let number = SlotNumbers::take(&self.slots, index);
            running.spawn_local(async move {
                let _slot = slot;
                let _browsers = worker.browsers.slot();
                let workload = worker.workload(index);
                let steps = &worker.program.flows[&workload.flow].steps;
                let user = crate::exec::Held::new(worker.user(workload, index, &number, 0));
                number.ran.set(1);
                let flow = &worker.program.flows[&workload.flow];
                let setup = match user.profile_rows() {
                    Ok(()) => user.iteration(&flow.setup).await,
                    other => other,
                };
                let hard_stop = worker.schedule.as_ref().map(|s| s.hard_stop.end.as_ref());
                let local_hard_stop = worker.local_hard_stop.as_ref();
                let result = match (setup, local_hard_stop, hard_stop) {
                    // At the end of the test, a user stops where it is.
                    (Ok(()), Some(local), _) => {
                        until_deadline(
                            &user,
                            std::pin::pin!(local.wait()),
                            std::pin::pin!(user.iteration(steps)),
                        )
                        .await
                    }
                    (Ok(()), None, Some(end)) => {
                        until_deadline(
                            &user,
                            std::pin::pin!(end.wait()),
                            std::pin::pin!(user.iteration(steps)),
                        )
                        .await
                    }
                    (Ok(()), None, None) => user.iteration(steps).await,
                    (failed, _, _) => failed,
                };
                let ending = worker.stopping()
                    || local_hard_stop.is_some_and(crate::exec::LocalSignal::is_triggered)
                    || hard_stop.is_some_and(schedule::End::reached);
                end_background(&user, false, ending).await;
                let cleanup = user.iteration(&flow.teardown).await;
                if matches!(result, Err(Abort::StopTest)) || matches!(cleanup, Err(Abort::StopTest))
                {
                    worker.script_stop.store(true, Ordering::Relaxed);
                }
                if result.is_ok() && cleanup.is_ok() && !ending {
                    worker.hand_over_browser(&user);
                }
            });
        }
        // Users that already arrived finish their flow, or stop at the end of the test.
        while let Some(result) = running.join_next().await {
            self.joined(result);
        }
    }
}

async fn wait_for_local_or_end(
    local: Option<&crate::exec::LocalSignal>,
    end: Option<&schedule::End>,
) {
    match (local, end) {
        (Some(local), _) => local.wait().await,
        (None, Some(end)) => end.wait().await,
        (None, None) => std::future::pending().await,
    }
}

async fn wait_for_leaving(
    retire: Option<&schedule::End>,
    local_hard_stop: Option<&crate::exec::LocalSignal>,
    hard_stop: Option<&schedule::End>,
) {
    match retire {
        Some(retire) => retire.wait().await,
        None => wait_for_local_or_end(local_hard_stop, hard_stop).await,
    }
}

/// Runs `iteration` until the test's hard stop. At the deadline the user stops where it is:
/// [`User::ending`] is set before the iteration is dropped, so a request it has in flight is
/// counted as interrupted rather than failed. Once per iteration, not per request.
/// Borrow the pinned iteration so the deadline future stays small for every live user.
async fn until_deadline<'p>(
    user: &User<'p>,
    expires: std::pin::Pin<&mut impl std::future::Future<Output = ()>>,
    mut iteration: std::pin::Pin<&mut impl std::future::Future<Output = Result<(), Abort>>>,
) -> Result<(), Abort> {
    tokio::select! {
        biased;
        result = &mut iteration => result,
        _ = expires => {
            if user.run_stopped() {
                // An explicit Stop is already draining in-flight requests.
                iteration.await
            } else {
                user.ending.set(true);
                Ok(())
            }
        }
    }
}

/// Ends the user's background branches (at once, or as their `onTestEnd` says). `ending`: the
/// test is over (its hard stop or a stop), so a branch's request cut off now is interrupted,
/// not failed. Cleared afterwards: the user's teardown is judged as usual.
async fn end_background(user: &User<'_>, at_once: bool, ending: bool) {
    if ending {
        user.ending.set(true);
    }
    user.end_background(at_once).await;
    user.ending.set(false);
}

#[cfg(test)]
mod failure_tests {
    use super::*;

    #[tokio::test(flavor = "current_thread")]
    async fn a_delayed_peer_does_not_block_the_worker_runtime() {
        let (ready, started) = tokio::sync::oneshot::channel();
        let ready = std::sync::Mutex::new(Some(ready));
        let (release, continue_step) = std::sync::mpsc::channel();
        let continue_step = std::sync::Mutex::new(continue_step);
        let barrier: StepBarrier = Arc::new(move |_, _| {
            ready.lock().unwrap().take().unwrap().send(()).unwrap();
            continue_step
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(3))
                .unwrap();
            Duration::ZERO
        });
        tokio::join!(wait_for_step(&barrier, "flows", 1), async {
            started.await.unwrap();
            release.send(()).unwrap();
        });
    }

    #[tokio::test(flavor = "current_thread")]
    async fn an_arrival_panic_is_observed_before_the_next_arrival_and_releases_its_slot() {
        let limits = UserLimits {
            iterations: None,
            test: Some(user_limit(1)),
            flow: Some(user_limit(1)),
        };
        let progress = Arc::new(Progress::default());
        let slot = ArrivalSlot::reserve(&limits, progress.clone()).unwrap();
        let mut running = tokio::task::JoinSet::new();
        running.spawn(async move {
            let _slot = slot;
            panic!("arrival failed");
        });
        tokio::task::yield_now().await;
        let result = wait_for_arrival(&mut running, std::future::ready(true)).await;
        assert!(result.unwrap_err().is_panic());
        assert!(limits.try_acquire().is_some());
        assert_eq!(progress.users.load(Ordering::Relaxed), 0);
        assert_eq!(progress.users_finished.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn an_ended_slot_gives_its_number_to_the_next_with_its_iteration_count() {
        let numbers: Arc<[SlotNumbers]> = (0..2).map(|_| SlotNumbers::default()).collect();
        let take = |workload| SlotNumbers::take(&numbers, workload);
        let (a, b, c) = (take(0), take(0), take(0));
        assert_eq!((a.number(), b.number(), c.number()), (1, 2, 3));
        // Each workload numbers its own slots.
        assert_eq!(take(1).number(), 1);
        c.ran.set(4);
        a.ran.set(2);
        drop(c);
        drop(a);
        // The lowest free number first, counting on from the iterations run under it.
        let next = take(0);
        assert_eq!((next.number(), next.iterations), (1, 2));
        let after = take(0);
        assert_eq!((after.number(), after.iterations), (3, 4));
        assert_eq!(take(0).number(), 4);
    }

    #[test]
    fn a_panicking_virtual_user_becomes_a_message() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let local = tokio::task::LocalSet::new();
        let (panicked, formatted) = local.block_on(&runtime, async {
            let panicked = tokio::task::spawn_local(async { panic!("index out of bounds") }).await;
            let id = 7;
            let formatted =
                tokio::task::spawn_local(async move { panic!("user {id} broke") }).await;
            (panicked, formatted)
        });
        assert_eq!(
            user_failure(panicked.unwrap_err()),
            "a virtual user failed: index out of bounds"
        );
        assert_eq!(
            user_failure(formatted.unwrap_err()),
            "a virtual user failed: user 7 broke"
        );
    }
}
