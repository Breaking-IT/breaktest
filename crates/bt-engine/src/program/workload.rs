//! Compiled scenarios and workloads.

use super::*;

pub struct Scenario {
    pub setup: Vec<String>,
    pub teardown: Vec<String>,
    pub enabled: bool,
    pub workloads: Vec<Workload>,
}

pub struct Workload {
    pub name: String,
    pub flow: String,
    pub shape: Shape,
    pub profile: Option<String>,
    pub on_error: m::OnError,
    pub new_user_each_iteration: bool,
}

pub enum Shape {
    Closed { users: u32, ramp_up: Duration, duration: Option<Duration>, iterations: Option<u64>, pacing: Option<Delay> },
    Open { per_second: f64, random: bool, duration: Duration, max_users: u32 },
}

impl Compiler<'_> {
    pub(super) fn workload(&mut self, w: &m::Workload) -> Workload {
        let open = w.model == Some(m::WorkloadModel::Open) || (w.model.is_none() && w.rate.is_some());
        let shape = if open {
            Shape::Open {
                per_second: w.rate.as_deref().and_then(|r| bt_plan::duration::parse_rate(r).ok()).unwrap_or(1.0),
                random: w.arrivals == Some(m::Arrivals::Random),
                duration: w.duration.map(|d| d.0).unwrap_or_default(),
                max_users: w.max_users.unwrap_or(u32::MAX),
            }
        } else {
            Shape::Closed {
                users: w.users.unwrap_or(1),
                ramp_up: w.ramp_up.map(|d| d.0).unwrap_or_default(),
                duration: w.duration.map(|d| d.0),
                iterations: w.iterations,
                pacing: w.pacing.as_ref().map(delay),
            }
        };
        let flow_name = self.plan.flows.get(&w.flow).and_then(|f| f.name.clone()).unwrap_or_else(|| w.flow.clone());
        Workload {
            name: w.name.clone().unwrap_or(flow_name),
            flow: w.flow.clone(),
            shape,
            profile: w.profile.clone(),
            on_error: w.on_error.unwrap_or(m::OnError::Continue),
            new_user_each_iteration: w.new_user_each_iteration.unwrap_or(false),
        }
    }
}
