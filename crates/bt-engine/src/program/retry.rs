//! A compiled `retry` step.

use super::*;

pub struct Retry {
    /// Attempts after the first.
    pub times: u32,
    pub wait: Option<Delay>,
    pub backoff: f64,
    pub report: m::RetryReport,
    pub steps: Vec<Node>,
}

impl Retry {
    pub(super) fn compile(retry: &m::Retry, steps: Vec<Node>) -> Retry {
        Retry {
            times: retry.times,
            wait: retry.wait.as_ref().map(|wait| match wait {
                m::RetryWait::Fixed(d) => Delay::Fixed(d.0),
                m::RetryWait::Random(range) => Delay::Random(range.min.0, range.max.0),
            }),
            backoff: retry.backoff.unwrap_or(1.0),
            report: retry.report.unwrap_or_default(),
            steps,
        }
    }
}
