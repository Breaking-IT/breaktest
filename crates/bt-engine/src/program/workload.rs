//! Compiled tests and workloads. Schedules are worked out here, once: a closed workload
//! becomes the list of its users' start and stop times, an open one a piecewise-linear rate.

use super::*;

pub struct LoadTest {
    pub max_users: Option<u32>,
    /// The hard stop, counted from the start of the load (after the test's setup flows).
    pub duration: Duration,
    /// The profile the test names.
    pub profile: Option<String>,
    pub thresholds: Vec<bt_plan::model::Threshold>,
    /// The first part of the load that the thresholds leave out, when there is one.
    pub threshold_warmup: Option<Duration>,
    pub metrics_precision: bt_plan::model::MetricsPrecision,
    /// Keep the response body of failed requests in the results, unless the run says otherwise.
    pub save_failed_response_bodies: bool,
    pub setup: Vec<String>,
    pub teardown: Vec<String>,
    /// Each workload starts when the one before it has finished.
    pub sequence: bool,
    pub workloads: Vec<Workload>,
}

/// One flow of a test with its load.
pub struct Workload {
    pub max_iterations: Option<u32>,
    pub max_users: Option<u32>,
    pub name: String,
    pub flow: String,
    pub shape: Shape,
    pub new_user_each_iteration: bool,
}

/// What a failed request does to the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnError {
    Continue,
    NextIteration,
    StopUser,
    StopTest,
}

impl OnError {
    /// What a failure does to the user, `None` to go on.
    pub(crate) fn abort(self) -> Option<crate::exec::Abort> {
        match self {
            Self::Continue => None,
            Self::NextIteration => Some(crate::exec::Abort::NextIteration),
            Self::StopUser => Some(crate::exec::Abort::StopUser),
            Self::StopTest => Some(crate::exec::Abort::StopTest),
        }
    }
}

pub enum Shape {
    /// `loops`: iterations per user. `user_duration`: a user starts no new iteration once it
    /// has run this long.
    Closed {
        users: Vec<Slot>,
        loops: Option<u64>,
        user_duration: Option<Duration>,
        pacing: Option<Delay>,
    },
    Open {
        rate: RateSchedule,
        random: bool,
    },
}

/// One closed-model user: when it starts, and from when it leaves at the end of an iteration.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slot {
    pub start: Duration,
    pub stop: Option<Duration>,
}

/// Users started evenly over `ramp_up`, as JMeter's thread group does: the first at once.
pub fn ramp(users: u32, ramp_up: Duration) -> Vec<Slot> {
    (0..users)
        .map(|user| Slot {
            start: if users > 1 {
                ramp_up.mul_f64(user as f64 / users as f64)
            } else {
                Duration::ZERO
            },
            stop: None,
        })
        .collect()
}

/// Most users running at once.
pub fn peak(users: &[Slot]) -> u32 {
    let mut changes: Vec<(Duration, i32)> = users
        .iter()
        .flat_map(|slot| std::iter::once((slot.start, 1)).chain(slot.stop.map(|stop| (stop, -1))))
        .collect();
    // A stop before a start at the same moment.
    changes.sort();
    let (mut now, mut most) = (0i32, 0i32);
    for (_, change) in changes {
        now += change;
        most = most.max(now);
    }
    most as u32
}

/// Closed-model stages to user slots: each stage changes the number of users to `users`
/// evenly over `ramp`, the next starts after its `hold`, the last holds for good. Ramping down
/// stops the latest-started users first, at the end of their iteration. No stages: one user.
pub fn closed_stages(stages: &[m::Stage]) -> Vec<Slot> {
    if stages.is_empty() {
        return ramp(1, Duration::ZERO);
    }
    let mut done = Vec::new();
    let mut active: Vec<Duration> = Vec::new();
    let mut at = Duration::ZERO;
    for stage in stages {
        let over = stage.ramp.map(|d| d.0).unwrap_or_default();
        let (from, to) = (active.len() as u32, stage.users.unwrap_or(0));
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
                    done.push(Slot {
                        start,
                        stop: Some(stop),
                    });
                }
            }
        }
        at += stage.length();
    }
    done.extend(active.into_iter().map(|start| Slot { start, stop: None }));
    done.sort_by_key(|slot| slot.start);
    done
}

/// Arrivals per second over time, as straight pieces.
#[derive(Clone, Debug, Default)]
pub struct RateSchedule {
    pieces: Vec<Piece>,
    peak: f64,
    /// The rate the last piece ends on.
    last: f64,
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
        let (start, before) = self.pieces.last().map_or((0.0, 0.0), |p| {
            (
                p.start + p.length,
                p.before + (p.from + p.to) / 2.0 * p.length,
            )
        });
        self.peak = self.peak.max(from).max(to);
        self.last = to;
        if length > 0.0 {
            self.pieces.push(Piece {
                start,
                length,
                from,
                to,
                before,
            });
        }
    }

    /// Open-model stages: each goes from `rate` (default: where the one before ended) to
    /// `rampTo` (default: `rate`) over `ramp`, then stays there for `hold`. After the last
    /// stage its end rate goes on until `total`, the test's duration; stages that end on a
    /// rate of 0 end there, so the entry finishes (and the next one of a sequence starts).
    pub fn stages(stages: &[m::Stage], total: Duration) -> RateSchedule {
        let mut schedule = RateSchedule::default();
        for (index, stage) in stages.iter().enumerate() {
            let from = stage
                .rate
                .as_ref()
                .and_then(|r| r.per_second().ok())
                .unwrap_or(schedule.last);
            let to = stage
                .ramp_to
                .as_ref()
                .and_then(|r| r.per_second().ok())
                .unwrap_or(from);
            schedule.push(
                stage.ramp.map(|d| d.0.as_secs_f64()).unwrap_or(0.0),
                from,
                to,
            );
            if let Some(hold) = stage.hold.filter(|_| index + 1 < stages.len()) {
                schedule.push(hold.0.as_secs_f64(), to, to);
            }
        }
        schedule.extend_to(total);
        schedule
    }

    /// Keeps the last rate until `total` from the start. A schedule that ended on 0 stays
    /// as long as it is: no arrival would come in the added time.
    pub fn extend_to(&mut self, total: Duration) {
        let left = total.as_secs_f64() - self.length().as_secs_f64();
        if left > 0.0 && self.last > 0.0 {
            self.push(left, self.last, self.last);
        }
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
                let root = (piece.from * piece.from + 4.0 * slope * within)
                    .max(0.0)
                    .sqrt();
                let t = if piece.from + root > 0.0 {
                    2.0 * within / (piece.from + root)
                } else {
                    0.0
                };
                return Some(piece.start + t.min(piece.length));
            }
            *cursor += 1;
        }
        None
    }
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
    // Both compiled standalone workloads and the distributed planner use the
    // original slots when deriving a missing target or ramp duration.
    fn closed_target(&self, users: &[Slot]) -> Option<(u32, Duration)> {
        if self.users.is_none() && self.ramp_up.is_none() {
            return None;
        }
        let ramp_up = self.ramp_up.unwrap_or_else(|| match users {
            [.., last] if users.len() > 1 && users.iter().all(|s| s.stop.is_none()) => last
                .start
                .mul_f64(users.len() as f64 / (users.len() - 1) as f64),
            _ => Duration::ZERO,
        });
        Some((self.users.unwrap_or_else(|| peak(users)).max(1), ramp_up))
    }

    /// Resolve a global closed schedule before distributing users across generators.
    pub fn closed_stage(&self, stages: &[m::Stage]) -> Option<m::Stage> {
        if self.users.is_none() && self.ramp_up.is_none() {
            return None;
        }
        // Avoid allocating the original schedule when both values are explicit.
        let slots = if self.users.is_some() && self.ramp_up.is_some() {
            Vec::new()
        } else {
            closed_stages(stages)
        };
        let (users, duration) = self.closed_target(&slots)?;
        Some(m::Stage {
            users: Some(users),
            ramp: (!duration.is_zero()).then_some(bt_plan::duration::Dur(duration)),
            ..Default::default()
        })
    }

    pub fn is_empty(&self) -> bool {
        self.users.is_none()
            && self.ramp_up.is_none()
            && self.duration.is_none()
            && self.rate.is_none()
    }
}

impl Program {
    /// Whether the plan has a flow. Any flow can use `vu.background` and `vu.retry`, so
    /// then users carry background branches and results carry their retry attempt.
    pub fn has_flows(&self) -> bool {
        !self.flows.is_empty()
    }

    /// Applies `--users`, `--ramp-up`, `--duration` and `--rate` to `test`, the test that will
    /// run; other tests stay as they are. `--duration` replaces the test's duration. A closed
    /// workload given users or ramp-up gets one stage of that many users; an open one given a
    /// rate gets that constant rate. `--workload` limits users, ramp-up and rate to the entry
    /// of the test with that name.
    pub fn apply(&mut self, test: &str, overrides: &Overrides) -> Result<(), crate::EngineError> {
        self.apply_overrides(test, overrides)
            .map_err(crate::EngineError::Plan)
    }

    fn apply_overrides(&mut self, test: &str, overrides: &Overrides) -> Result<(), String> {
        if overrides.is_empty() && overrides.workload.is_none() {
            return Ok(());
        }
        let known = self
            .tests
            .keys()
            .map(|k| format!("`{k}`"))
            .collect::<Vec<_>>()
            .join(", ");
        let Some(selected) = self.tests.get_mut(test) else {
            return Err(format!("test `{test}` does not exist; defined: {known}"));
        };
        if let Some(name) = &overrides.workload
            && !selected
                .workloads
                .iter()
                .any(|workload| workload.name == *name)
        {
            let names = selected
                .workloads
                .iter()
                .map(|w| format!("`{}`", w.name))
                .collect::<Vec<_>>()
                .join(", ");
            return Err(format!(
                "--workload: test `{test}` has no flow called `{name}`; it has: {names}"
            ));
        }
        if let Some(d) = overrides.duration {
            selected.duration = d;
        }
        let duration = selected.duration;
        let (mut closed, mut open) = (false, false);
        for workload in &mut selected.workloads {
            if overrides
                .workload
                .as_ref()
                .is_some_and(|name| *name != workload.name)
            {
                // Arrivals still go on until the new end of the test.
                if let Shape::Open { rate, .. } = &mut workload.shape {
                    rate.extend_to(duration);
                }
                continue;
            }
            match &mut workload.shape {
                Shape::Closed { users, .. } => {
                    closed = true;
                    if let Some((count, ramp_up)) = overrides.closed_target(users) {
                        *users = ramp(count, ramp_up);
                    }
                }
                Shape::Open { rate, .. } => {
                    open = true;
                    match overrides.rate {
                        Some(per_second) => *rate = RateSchedule::constant(per_second, duration),
                        None => rate.extend_to(duration),
                    }
                }
            }
        }
        let which = if overrides.workload.is_some() {
            "the flow --workload names is not one".to_owned()
        } else {
            format!("test `{test}` has none")
        };
        if (overrides.users.is_some() || overrides.ramp_up.is_some()) && !closed {
            return Err(format!(
                "--users and --ramp-up apply to closed flows, and {which}"
            ));
        }
        if overrides.rate.is_some() && !open {
            return Err(format!("--rate applies to open flows, and {which}"));
        }
        Ok(())
    }
}

impl Compiler<'_> {
    pub(super) fn workload(&mut self, w: &m::Workload, test_duration: Duration) -> Workload {
        let shape = if w.is_open() {
            Shape::Open {
                rate: RateSchedule::stages(&w.stages, test_duration),
                random: w.arrivals == Some(m::Arrivals::Random),
            }
        } else {
            Shape::Closed {
                users: closed_stages(&w.stages),
                loops: w.loops,
                user_duration: w.duration.map(|d| d.0),
                pacing: w.pacing.as_ref().map(|p| delay(&p.shape())),
            }
        };
        let flow_name = self
            .plan
            .flows
            .get(&w.flow)
            .and_then(|f| f.name.clone())
            .unwrap_or_else(|| w.flow.clone());
        Workload {
            max_users: w.max_users,
            max_iterations: w.max_iterations,
            name: w.name.clone().unwrap_or(flow_name),
            flow: w.flow.clone(),
            shape,
            new_user_each_iteration: !w.is_open()
                && w.new_user_each_iteration
                    .or_else(|| self.plan.flows.get(&w.flow)?.new_user_each_iteration)
                    .unwrap_or(true),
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
    fn users(users: u32, ramp: f64, hold: f64) -> m::Stage {
        m::Stage {
            users: Some(users),
            ramp: secs(ramp).filter(|_| ramp > 0.0),
            hold: secs(hold).filter(|_| hold > 0.0),
            ..Default::default()
        }
    }
    fn rate(from: Option<f64>, to: Option<f64>, ramp: f64, hold: f64) -> m::Stage {
        m::Stage {
            rate: from.map(m::Rate::PerSecond),
            ramp_to: to.map(m::Rate::PerSecond),
            ramp: secs(ramp).filter(|_| ramp > 0.0),
            hold: secs(hold).filter(|_| hold > 0.0),
            ..Default::default()
        }
    }

    #[test]
    fn distributed_stage_matches_standalone_override() {
        let stages = [users(50, 60., 0.), users(100, 60., 0.)];
        let overrides = Overrides {
            users: Some(100),
            ..Default::default()
        };
        let standalone = overrides.closed_target(&closed_stages(&stages)).unwrap();
        let stage = overrides.closed_stage(&stages).unwrap();
        assert_eq!(standalone, (100, Duration::from_secs(120)));
        assert_eq!((stage.users.unwrap(), stage.ramp.unwrap().0), standalone);
        let down = [users(50, 60., 0.), users(10, 60., 0.)];
        assert!(overrides.closed_stage(&down).unwrap().ramp.is_none());
    }

    #[test]
    fn closed_stages_ramp_hold_and_ramp_down() {
        let secs = Duration::from_secs;
        // 4 users over 4s, held 10s; down to 2 over 2s; at once to 3, which holds for good.
        let slots = closed_stages(&[users(4, 4.0, 10.0), users(2, 2.0, 0.0), users(3, 0.0, 0.0)]);
        let starts: Vec<_> = slots.iter().map(|s| s.start).collect();
        assert_eq!(starts, [secs(0), secs(1), secs(2), secs(3), secs(16)]);
        // The two latest users leave first, one a second over the ramp down.
        assert_eq!(slots[3].stop, Some(secs(15)));
        assert_eq!(slots[2].stop, Some(secs(16)));
        assert_eq!(slots[0].stop, None);
        assert_eq!(
            slots[4].stop, None,
            "the last stage holds until the test ends"
        );
        // A stage without `hold` hands over as soon as its ramp is done.
        let slots = closed_stages(&[users(3, 1.0, 0.0), users(0, 1.0, 0.0), users(2, 1.0, 0.0)]);
        assert_eq!((slots.len(), peak(&slots)), (5, 3));
        assert_eq!(slots[3].start, secs(2));
        // Down to nobody: every user gets a stop time, so the run can end before its duration.
        let slots = closed_stages(&[users(2, 0.0, 1.0), users(0, 0.0, 0.0)]);
        assert!(slots.iter().all(|s| s.stop == Some(secs(1))));
        assert_eq!(
            closed_stages(&[]),
            ramp(1, Duration::ZERO),
            "no stages: one user"
        );
    }

    #[test]
    fn rate_schedule_inverts_ramps_and_holds_the_last_rate() {
        // 0 to 10/s over 2s, held 1s; a pause of 1s; then 4/s, which goes on to the end at 10s.
        let schedule = RateSchedule::stages(
            &[
                rate(Some(0.0), Some(10.0), 2.0, 1.0),
                rate(Some(0.0), None, 1.0, 0.0),
                rate(Some(4.0), None, 0.0, 0.0),
            ],
            Duration::from_secs(10),
        );
        assert_eq!(schedule.peak(), 10.0);
        assert_eq!(schedule.length(), Duration::from_secs(10));
        let mut cursor = 0;
        // Ramp 0 to 10/s over 2s brings 10 arrivals; the 5th is due at the square root of 2.
        assert!((schedule.time_of(5.0, &mut cursor).unwrap() - 2f64.sqrt()).abs() < 1e-9);
        assert!((schedule.time_of(15.0, &mut cursor).unwrap() - 2.5).abs() < 1e-9);
        // 20 arrivals by 3s, none during the pause, then 4 a second from 4s.
        assert!((schedule.time_of(24.0, &mut cursor).unwrap() - 5.0).abs() < 1e-9);
        assert_eq!(
            schedule.time_of(44.0, &mut cursor),
            None,
            "past the test's duration"
        );
        // A stage without `rate` starts where the one before ended.
        let schedule = RateSchedule::stages(
            &[
                rate(Some(2.0), None, 1.0, 0.0),
                rate(None, Some(4.0), 2.0, 0.0),
            ],
            Duration::from_secs(3),
        );
        let mut cursor = 0;
        assert!((schedule.time_of(2.0, &mut cursor).unwrap() - 1.0).abs() < 1e-9);
        assert_eq!(schedule.peak(), 4.0);
        // Stages that end on 0 are not stretched to the test's duration: the entry ends with
        // them, also when `--duration` moves the end of the test.
        for stages in [
            vec![
                rate(Some(5.0), None, 2.0, 0.0),
                rate(Some(0.0), None, 0.0, 0.0),
            ],
            vec![rate(Some(5.0), Some(0.0), 2.0, 0.0)],
        ] {
            let mut schedule = RateSchedule::stages(&stages, Duration::from_secs(60));
            assert_eq!(schedule.length(), Duration::from_secs(2));
            schedule.extend_to(Duration::from_secs(120));
            assert_eq!(schedule.length(), Duration::from_secs(2));
        }
        assert_eq!(
            RateSchedule::stages(&[rate(Some(5.0), None, 2.0, 0.0)], Duration::from_secs(60))
                .length(),
            Duration::from_secs(60)
        );
    }
}
