//! Rate limits: `maxRate` on a workload and the `throttle` step.

use super::*;

impl User<'_> {
    /// Waits for this user's next turn under a rate limit. A validation run does not wait.
    pub(super) async fn throttle(&self, limit: &Throttle) {
        if self.verbose {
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
