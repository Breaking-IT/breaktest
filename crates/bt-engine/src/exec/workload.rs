//! Rate limits: `maxRate` on a workload and the `throttle` step.

use super::*;

impl User<'_> {
    /// Waits for this user's next turn under a rate limit. A validation run does not wait,
    /// unless it waits for pauses (`bt validate --think-time`). A workload's `maxRate` never
    /// reaches a validation run: its users carry none.
    pub(super) async fn throttle(&self, limit: &Throttle) {
        if self.skips_pauses() {
            return;
        }
        let now = clock();
        let turn = match limit {
            Throttle::Shared(limiter) => limiter.turn(now),
            Throttle::PerUser { interval, slot } => {
                let next = &self.turns[*slot];
                let turn = next.get().max(now);
                next.set(turn + interval);
                turn
            }
        };
        if turn > now {
            tokio::time::sleep(Duration::from_nanos(turn - now)).await;
        }
    }
}
