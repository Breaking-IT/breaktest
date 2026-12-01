//! Reconstruct one VU snapshot per UTC second even when the reporter wakes late.
//! Workers close elapsed buckets before changing counters. Only rows awaiting
//! delivery and one subsecond peak are retained, regardless of iteration rate.
use bt_sink::Users;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub(crate) struct UserSamples {
    origin: Instant,
    wall: SystemTime,
    next: Duration,
    current: Users,
    peak: Option<Users>,
    bucket_start_active: i32,
    ready: Vec<Users>,
}

impl UserSamples {
    pub fn new(origin: Instant, wall: SystemTime) -> Self {
        let fraction = wall
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .subsec_nanos();
        Self {
            origin,
            wall,
            next: Duration::from_secs(1) - Duration::from_nanos(fraction.into()),
            current: Users {
                at: wall,
                active: 0,
                started: 0,
                finished: 0,
            },
            peak: None,
            bucket_start_active: 0,
            ready: Vec::new(),
        }
    }

    fn close_elapsed(&mut self, elapsed: Duration) {
        while self.next <= elapsed {
            if let Some(peak) = self.peak.take() {
                self.ready.push(peak);
            }
            self.ready.push(Users {
                at: self.wall + self.next,
                ..self.current
            });
            self.bucket_start_active = self.current.active;
            self.next += Duration::from_secs(1);
        }
    }

    pub fn changed(&mut self, now: Instant, active: i32, started: i32, finished: i32) {
        let elapsed = now.duration_since(self.origin);
        self.close_elapsed(elapsed);
        let first = self.current.started == 0 && started == 1;
        self.current = Users {
            at: self.wall + elapsed,
            active,
            started,
            finished,
        };
        if first {
            self.ready.push(self.current);
            self.bucket_start_active = active;
        } else if active > self.peak.map_or(self.bucket_start_active, |p| p.active) {
            self.peak = Some(self.current);
        }
    }

    pub fn drain(&mut self, now: Instant, finished: bool) -> (Instant, Vec<Users>) {
        let elapsed = now.duration_since(self.origin);
        self.close_elapsed(elapsed);
        if finished {
            self.ready.extend(self.peak.take());
            self.ready.push(Users {
                at: self.wall + elapsed,
                ..self.current
            });
        }
        (self.origin + self.next, std::mem::take(&mut self.ready))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn late_delivery_preserves_each_boundary_and_its_counts() {
        let origin = Instant::now();
        let ms = Duration::from_millis;
        let mut samples = UserSamples::new(origin, UNIX_EPOCH + ms(750));
        samples.changed(origin + ms(100), 1, 1, 0);
        samples.changed(origin + ms(1180), 2, 2, 0);
        samples.changed(origin + ms(1200), 1, 2, 1);
        samples.changed(origin + ms(2300), 0, 2, 2);
        let (next, rows) = samples.drain(origin + ms(3500), false);
        assert_eq!(next, origin + ms(4250));
        let values: Vec<_> = rows
            .iter()
            .map(|r| {
                (
                    r.at.duration_since(UNIX_EPOCH).unwrap().as_millis(),
                    r.active,
                    r.started,
                    r.finished,
                )
            })
            .collect();
        assert_eq!(
            values,
            [
                (850, 1, 1, 0),
                (1000, 1, 1, 0),
                (1930, 2, 2, 0),
                (2000, 1, 2, 1),
                (3000, 1, 2, 1),
                (4000, 0, 2, 2)
            ]
        );
        assert!(samples.drain(origin + ms(3510), false).1.is_empty());
    }
}
