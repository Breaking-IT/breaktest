//! Compiled scenarios and workloads. Schedules are worked out here, once: a closed workload
//! becomes the list of its users' start and stop times, an open one a piecewise-linear rate.

use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

pub struct Scenario {
    pub setup: Vec<String>,
    pub teardown: Vec<String>,
    pub enabled: bool,
    /// Each workload starts when the one before it has finished.
    pub sequence: bool,
    pub workloads: Vec<Workload>,
}

pub struct Workload {
    pub name: String,
    pub flow: String,
    pub shape: Shape,
    pub profile: Option<String>,
    pub on_error: m::OnError,
    pub new_user_each_iteration: bool,
    /// Delay from the run start, or from the end of the workload before it in a sequence.
    pub start_after: Duration,
    /// Limit on the requests of this workload.
    pub max_rate: Option<Throttle>,
}

pub enum Shape {
    /// `duration` is the hard end, counted from the workload's start; users still running then
    /// stop where they are.
    Closed { users: Vec<Slot>, duration: Option<Duration>, iterations: Option<u64>, pacing: Option<Delay> },
    Open { rate: RateSchedule, random: bool, max_users: u32 },
}

/// One closed-model user: when it starts, and from when it leaves at the end of an iteration.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slot {
    pub start: Duration,
    pub stop: Option<Duration>,
}

/// Users started evenly over `ramp_up`, as JMeter's thread group does: the first at once.
pub fn ramp(users: u32, ramp_up: Duration) -> Vec<Slot> {
    (0..users).map(|user| Slot { start: if users > 1 { ramp_up.mul_f64(user as f64 / users as f64) } else { Duration::ZERO }, stop: None }).collect()
}

/// Most users running at once.
pub fn peak(users: &[Slot]) -> u32 {
    let mut changes: Vec<(Duration, i32)> = users.iter().flat_map(|slot| std::iter::once((slot.start, 1)).chain(slot.stop.map(|stop| (stop, -1)))).collect();
    // A stop before a start at the same moment.
    changes.sort();
    let (mut now, mut most) = (0i32, 0i32);
    for (_, change) in changes {
        now += change;
        most = most.max(now);
    }
    most as u32
}

/// Closed-model stages to user slots and the hard end. Ramping down stops the latest-started
/// users first. The hard end is the end of the stages, unless they end with no users: then
/// the last ones finish their iteration.
pub fn closed_stages(stages: &[m::Stage]) -> (Vec<Slot>, Option<Duration>) {
    let mut done = Vec::new();
    let mut active: Vec<Duration> = Vec::new();
    let mut at = Duration::ZERO;
    for stage in stages {
        if let Some(to) = stage.ramp_to {
            let over = stage.over.map(|d| d.0).unwrap_or_default();
            let from = active.len() as u32;
            if to > from {
                let added = to - from;
                for j in 0..added {
                    active.push(at + over.mul_f64(j as f64 / added as f64));
                }
            } else if to < from {
                let removed = from - to;
                for j in 0..removed {
                    let stop = at + over.mul_f64((j + 1) as f64 / removed as f64);
                    let start = active.pop().expect("counted");
                    if stop > start {
                        done.push(Slot { start, stop: Some(stop) });
                    }
                }
            }
            at += over;
        }
        if let Some(hold) = stage.hold {
            at += hold.0;
        }
    }
    let end = if active.is_empty() { None } else { Some(at) };
    done.extend(active.into_iter().map(|start| Slot { start, stop: None }));
    done.sort_by_key(|slot| slot.start);
    (done, end)
}

/// Arrivals per second over time, as straight pieces.
#[derive(Clone, Debug, Default)]
pub struct RateSchedule {
    pieces: Vec<Piece>,
    peak: f64,
}

#[derive(Clone, Copy, Debug)]
struct Piece {
    /// Seconds from the workload start.
    start: f64,
    length: f64,
    from: f64,
    to: f64,
    /// Arrivals before this piece.
    before: f64,
}

impl RateSchedule {
    pub fn constant(per_second: f64, length: Duration) -> RateSchedule {
        let mut schedule = RateSchedule::default();
        schedule.push(length.as_secs_f64(), per_second, per_second);
        schedule
    }

    fn push(&mut self, length: f64, from: f64, to: f64) {
        let (start, before) = self.pieces.last().map_or((0.0, 0.0), |p| (p.start + p.length, p.before + (p.from + p.to) / 2.0 * p.length));
        self.peak = self.peak.max(from).max(to);
        if length > 0.0 {
            self.pieces.push(Piece { start, length, from, to, before });
        }
    }

    pub fn stages(stages: &[m::Stage]) -> RateSchedule {
        let mut schedule = RateSchedule::default();
        let mut rate = 0.0;
        for stage in stages {
            if let Some(next) = stage.rate.as_deref().and_then(|r| m::stage_rate(r).ok()) {
                schedule.push(stage.for_.map(|d| d.0.as_secs_f64()).unwrap_or(0.0), next, next);
                rate = next;
            }
            if let Some(next) = stage.ramp_rate.as_deref().and_then(|r| m::stage_rate(r).ok()) {
                let over = stage.over.map(|d| d.0.as_secs_f64()).unwrap_or(0.0);
                schedule.push(over, rate, next);
                rate = next;
            }
            if let Some(hold) = stage.hold {
                schedule.push(hold.0.as_secs_f64(), rate, rate);
            }
        }
        schedule
    }

    /// Highest rate anywhere, arrivals per second.
    pub fn peak(&self) -> f64 {
        self.peak
    }

    pub fn length(&self) -> Duration {
        Duration::from_secs_f64(self.pieces.last().map_or(0.0, |p| p.start + p.length))
    }

    /// The time, in seconds from the start, by which `arrivals` arrivals are due; `None` past
    /// the end. `cursor` remembers the piece, so a rising series of calls is a short scan.
    pub fn time_of(&self, arrivals: f64, cursor: &mut usize) -> Option<f64> {
        while let Some(piece) = self.pieces.get(*cursor) {
            let within = arrivals - piece.before;
            let area = (piece.from + piece.to) / 2.0 * piece.length;
            if within < area {
                // Arrivals into the piece after t seconds: from*t + (to-from)/(2*length)*t².
                let slope = (piece.to - piece.from) / (2.0 * piece.length);
                let root = (piece.from * piece.from + 4.0 * slope * within).max(0.0).sqrt();
                let t = if piece.from + root > 0.0 { 2.0 * within / (piece.from + root) } else { 0.0 };
                return Some(piece.start + t.min(piece.length));
            }
            *cursor += 1;
        }
        None
    }
}

/// Clock for limiters: nanoseconds since the first use in this process.
pub fn clock() -> u64 {
    static EPOCH: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    EPOCH.get_or_init(std::time::Instant::now).elapsed().as_nanos() as u64
}

/// Hands out evenly spaced turns to everyone sharing it: a turn is never earlier than now, and
/// never closer than `interval` to the one before.
pub struct Limiter {
    interval: u64,
    next: AtomicU64,
}

impl Limiter {
    pub fn new(per_second: f64) -> Limiter {
        Limiter { interval: (1e9 / per_second) as u64, next: AtomicU64::new(0) }
    }

    /// The clock time of the caller's turn.
    pub fn turn(&self, now: u64) -> u64 {
        let mut current = self.next.load(Ordering::Relaxed);
        loop {
            let turn = current.max(now);
            match self.next.compare_exchange_weak(current, turn + self.interval, Ordering::Relaxed, Ordering::Relaxed) {
                Ok(_) => return turn,
                Err(seen) => current = seen,
            }
        }
    }
}

/// A rate limit as the engine applies it.
#[derive(Clone)]
pub enum Throttle {
    Shared(Arc<Limiter>),
    /// Each user keeps its own next turn, in `User::turns[slot]`.
    PerUser { interval: u64, slot: usize },
}

/// Run-time changes from the command line, applied to the compiled program.
#[derive(Default)]
pub struct Overrides {
    pub users: Option<u32>,
    pub ramp_up: Option<Duration>,
    pub duration: Option<Duration>,
    /// Arrivals per second.
    pub rate: Option<f64>,
    /// Only this workload (by name); every workload when absent.
    pub workload: Option<String>,
}

impl Overrides {
    pub fn is_empty(&self) -> bool {
        self.users.is_none() && self.ramp_up.is_none() && self.duration.is_none() && self.rate.is_none()
    }
}

impl Program {
    /// Applies `--users`, `--ramp-up`, `--duration` and `--rate`. A closed workload given
    /// users, ramp-up or duration becomes a plain `users`/`rampUp`/`duration` one (stages are
    /// dropped); an open one given rate or duration gets a constant rate.
    pub fn apply(&mut self, overrides: &Overrides) -> Result<(), String> {
        if overrides.is_empty() {
            return Ok(());
        }
        let (mut closed, mut open, mut named) = (false, false, false);
        for scenario in self.scenarios.values_mut() {
            for workload in &mut scenario.workloads {
                if overrides.workload.as_ref().is_some_and(|name| *name != workload.name) {
                    continue;
                }
                named = true;
                match &mut workload.shape {
                    Shape::Closed { users, duration, .. } => {
                        closed = true;
                        if overrides.users.is_none() && overrides.ramp_up.is_none() && overrides.duration.is_none() {
                            continue;
                        }
                        let ramp_up = overrides.ramp_up.unwrap_or_else(|| match users.as_slice() {
                            // The old ramp, if the users were a plain ramp.
                            [.., last] if users.iter().all(|s| s.stop.is_none()) && users.len() > 1 => last.start.mul_f64(users.len() as f64 / (users.len() - 1) as f64),
                            _ => Duration::ZERO,
                        });
                        let count = overrides.users.unwrap_or_else(|| peak(users)).max(1);
                        *users = ramp(count, ramp_up);
                        if let Some(d) = overrides.duration {
                            *duration = Some(d);
                        }
                    }
                    Shape::Open { rate, .. } => {
                        open = true;
                        if overrides.rate.is_none() && overrides.duration.is_none() {
                            continue;
                        }
                        let per_second = overrides.rate.unwrap_or(rate.peak());
                        *rate = RateSchedule::constant(per_second, overrides.duration.unwrap_or(rate.length()));
                    }
                }
            }
        }
        if let Some(name) = overrides.workload.as_ref().filter(|_| !named) {
            return Err(format!("no workload is called `{name}`"));
        }
        if (overrides.users.is_some() || overrides.ramp_up.is_some()) && !closed {
            return Err("--users and --ramp-up apply to closed workloads, and none was selected".into());
        }
        if overrides.rate.is_some() && !open {
            return Err("--rate applies to open workloads, and none was selected".into());
        }
        Ok(())
    }
}

impl Compiler<'_> {
    pub(super) fn workload(&mut self, w: &m::Workload) -> Workload {
        let open_stages = w.stages.as_ref().is_some_and(|stages| stages.iter().any(m::Stage::is_open));
        let open = w.model == Some(m::WorkloadModel::Open) || (w.model.is_none() && (w.rate.is_some() || open_stages));
        let shape = if open {
            let rate = match &w.stages {
                Some(stages) => RateSchedule::stages(stages),
                None => RateSchedule::constant(w.rate.as_deref().and_then(|r| bt_plan::duration::parse_rate(r).ok()).unwrap_or(1.0), w.duration.map(|d| d.0).unwrap_or_default()),
            };
            Shape::Open { rate, random: w.arrivals == Some(m::Arrivals::Random), max_users: w.max_users.unwrap_or(u32::MAX) }
        } else {
            let (users, duration) = match &w.stages {
                Some(stages) => closed_stages(stages),
                None => (ramp(w.users.unwrap_or(1), w.ramp_up.map(|d| d.0).unwrap_or_default()), w.duration.map(|d| d.0)),
            };
            Shape::Closed { users, duration, iterations: w.iterations, pacing: w.pacing.as_ref().map(delay) }
        };
        let flow_name = self.plan.flows.get(&w.flow).and_then(|f| f.name.clone()).unwrap_or_else(|| w.flow.clone());
        let max_rate = w.max_rate.as_deref().and_then(|r| bt_plan::duration::parse_rate(r).ok()).map(|per_second| self.throttle(per_second, w.rate_scope == Some(m::RateScope::User)));
        Workload {
            name: w.name.clone().unwrap_or(flow_name),
            flow: w.flow.clone(),
            shape,
            profile: w.profile.clone(),
            on_error: w.on_error.unwrap_or(m::OnError::Continue),
            new_user_each_iteration: w.new_user_each_iteration.unwrap_or(false),
            start_after: w.start_after.map(|d| d.0).unwrap_or_default(),
            max_rate,
        }
    }

    /// A limiter; a per-user one takes the next per-user turn slot.
    pub(super) fn throttle(&mut self, per_second: f64, per_user: bool) -> Throttle {
        if per_user {
            self.user_turns += 1;
            Throttle::PerUser { interval: (1e9 / per_second) as u64, slot: self.user_turns - 1 }
        } else {
            Throttle::Shared(Arc::new(Limiter::new(per_second)))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use bt_plan::duration::Dur;

    fn secs(n: f64) -> Option<Dur> {
        Some(Dur(Duration::from_secs_f64(n)))
    }
    fn ramp_to(users: u32, over: f64) -> m::Stage {
        m::Stage { ramp_to: Some(users), over: secs(over), ..Default::default() }
    }
    fn hold(length: f64) -> m::Stage {
        m::Stage { hold: secs(length), ..Default::default() }
    }
    fn rate(rate: &str, length: f64) -> m::Stage {
        m::Stage { rate: Some(rate.into()), for_: secs(length), ..Default::default() }
    }
    fn ramp_rate(rate: &str, over: f64) -> m::Stage {
        m::Stage { ramp_rate: Some(rate.into()), over: secs(over), ..Default::default() }
    }

    #[test]
    fn closed_stages_ramp_hold_and_ramp_down() {
        let secs = Duration::from_secs;
        let (slots, end) = closed_stages(&[ramp_to(4, 4.0), hold(10.0), ramp_to(2, 2.0), ramp_to(3, 0.0), hold(1.0)]);
        let starts: Vec<_> = slots.iter().map(|s| s.start).collect();
        assert_eq!(starts, [secs(0), secs(1), secs(2), secs(3), secs(16)]);
        // The two latest users leave first, one a second over the ramp down.
        assert_eq!(slots[3].stop, Some(secs(15)));
        assert_eq!(slots[2].stop, Some(secs(16)));
        assert_eq!(slots[0].stop, None);
        assert_eq!(end, Some(secs(17)));
        let (_, end) = closed_stages(&[ramp_to(2, 0.0), hold(1.0), ramp_to(0, 0.0)]);
        assert_eq!(end, None, "no users left: the last ones finish their iteration");
        let (slots, _) = closed_stages(&[ramp_to(3, 1.0), ramp_to(0, 1.0), ramp_to(2, 1.0), hold(1.0)]);
        assert_eq!((slots.len(), peak(&slots)), (5, 3));
    }

    #[test]
    fn rate_schedule_inverts_ramps() {
        let schedule = RateSchedule::stages(&[ramp_rate("10/s", 2.0), hold(1.0), rate("0/s", 1.0), ramp_rate("0/s", 1.0)]);
        assert_eq!(schedule.peak(), 10.0);
        assert_eq!(schedule.length(), Duration::from_secs(5));
        let mut cursor = 0;
        // Ramp 0→10/s over 2s brings 10 arrivals; the 5th is due at √2 s.
        assert!((schedule.time_of(5.0, &mut cursor).unwrap() - 2f64.sqrt()).abs() < 1e-9);
        assert!((schedule.time_of(15.0, &mut cursor).unwrap() - 2.5).abs() < 1e-9);
        assert_eq!(schedule.time_of(20.0, &mut cursor), None);
    }

    #[test]
    fn limiter_spaces_turns() {
        let limiter = Limiter::new(10.0);
        assert_eq!(limiter.turn(1_000), 1_000);
        assert_eq!(limiter.turn(1_000), 100_001_000);
        assert_eq!(limiter.turn(500_000_000), 500_000_000);
    }
}
