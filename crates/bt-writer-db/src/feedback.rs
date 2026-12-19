//! Optional DB pressure hints. Control messages and fixed-width writers bypass
//! this limiter. Missing hints keep older servers compatible.
use std::sync::Mutex;
use std::time::{Duration, Instant};

// Compare sustained requests acknowledged per second at the CPU ceiling
// and at half that width. Ignore partial flushes and in-flight work from
// the previous width. No producer waits for the measurement to finish.
#[derive(Default)]
struct Throughput {
    ceiling: usize,
    width: usize,
    start: Option<Instant>,
    rows: usize,
    flushes: usize,
    wide_rate: Option<f64>,
    settled: Option<Instant>,
}

impl Throughput {
    fn reset(&mut self, ceiling: usize) {
        *self = Self {
            ceiling,
            width: ceiling,
            ..Self::default()
        };
    }

    fn completed(&mut self, width: usize, rows: usize, now: Instant) {
        if self.ceiling <= 1 || rows == 0 {
            return;
        }
        if let Some(since) = self.settled {
            if now.duration_since(since) >= Duration::from_secs(8) {
                self.reset(self.ceiling);
            }
            return;
        }
        if width != self.width {
            return;
        }
        let Some(start) = self.start else {
            // The first acknowledgement establishes the time origin.
            self.start = Some(now);
            return;
        };
        let elapsed = now.duration_since(start);
        if elapsed > Duration::from_secs(2) {
            // Sparse traffic cannot establish a saturated rate.
            self.reset(self.ceiling);
            return;
        }
        self.rows += rows;
        self.flushes += 1;
        if elapsed < Duration::from_millis(400) || self.flushes < 8 {
            return;
        }
        let rate = self.rows as f64 / elapsed.as_secs_f64();
        self.start = None;
        self.rows = 0;
        self.flushes = 0;
        if let Some(wide) = self.wide_rate.take() {
            // Require a material gain to justify extra concurrent payloads.
            if wide > rate * 1.05 {
                self.width = self.ceiling;
            }
            self.settled = Some(now);
        } else {
            self.wide_rate = Some(rate);
            self.width = self.ceiling.div_ceil(2);
        }
    }
}

pub(super) struct Control {
    inner: Mutex<Window>,
    pub(super) probing: bool,
}

impl Default for Control {
    fn default() -> Self {
        // Trial narrowing can slow a sustained producer. Preserve the existing
        // pressure-only policy unless the operator opts in for this writer.
        Self {
            inner: Mutex::default(),
            probing: std::env::var("BT_DB_WRITER_PROBE").as_deref() == Ok("1"),
        }
    }
}

struct Window {
    throughput: Throughput,
    cap: usize,
    slow: usize,
    healthy: usize,
}

impl Default for Window {
    fn default() -> Self {
        Self {
            throughput: Throughput::default(),
            cap: 4,
            slow: 0,
            healthy: 0,
        }
    }
}

impl Control {
    pub(super) fn cap(&self, ceiling: usize) -> usize {
        let mut w = self.inner.lock().unwrap();
        if !self.probing {
            return w.cap;
        }
        if w.throughput.ceiling != ceiling {
            w.throughput.reset(ceiling);
        }
        w.cap.min(w.throughput.width)
    }

    pub(super) fn completed(&self, width: usize, rows: usize) {
        if !self.probing {
            return;
        }
        let mut w = self.inner.lock().unwrap();
        let ceiling = w.throughput.ceiling;
        if w.cap < ceiling {
            // Server pressure takes priority. Discard mixed-width samples.
            w.throughput.reset(ceiling);
        } else {
            w.throughput.completed(width, rows, Instant::now());
        }
    }

    pub(super) fn busy(&self) {
        let mut w = self.inner.lock().unwrap();
        w.cap = (w.cap / 2).max(1);
        w.healthy = 0;
        w.slow = 0;
    }

    pub(super) fn observe(&self, ack: &serde_json::Value) {
        let Some(hint) = ack.get("ingest_pressure") else {
            return;
        };
        let (Some(wait), Some(pct)) = (hint["wait_us"].as_u64(), hint["memory_pct"].as_u64())
        else {
            return;
        };
        let mut w = self.inner.lock().unwrap();
        // Queue and lock wait exclude client/network round-trip time. Require
        // repeated slow ACKs so isolated long commits do not halve throughput.
        if pct >= 90 || wait >= 10_000 {
            w.healthy = 0;
            w.slow += 1;
            if pct >= 90 || w.slow >= 3 {
                w.cap = if pct >= 90 { 1 } else { (w.cap / 2).max(1) };
                w.slow = 0;
            }
        } else {
            w.slow = 0;
            if pct < 80 && wait < 3_000 {
                w.healthy += 1;
                if w.healthy >= 12 {
                    w.cap = (w.cap + 1).min(4);
                    w.healthy = 0;
                }
            } else {
                w.healthy = 0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn disabled_probe_obeys_only_pressure() {
        let c = Control {
            inner: Mutex::default(),
            probing: false,
        };
        assert_eq!(c.cap(4), 4);
        c.completed(4, 1000);
        assert_eq!(c.inner.lock().unwrap().throughput.ceiling, 0);
        c.busy();
        assert_eq!(c.cap(4), 2);
    }

    #[test]
    fn extra_lanes_must_earn_their_cost_and_are_retested() {
        for (rows, expected) in [(100, 2), (104, 2), (110, 4)] {
            let mut t = Throughput::default();
            t.reset(4);
            let start = Instant::now();
            let at = |i: u64| start + Duration::from_millis(i * 50u64);
            for i in 0..=8 {
                t.completed(4, rows, at(i));
            }
            assert_eq!(t.width, 2);
            t.completed(4, 100000, at(9));
            for i in 10..=18 {
                t.completed(2, 100, at(i));
            }
            assert_eq!(t.width, expected);
            t.completed(expected, 100, at(200));
            assert_eq!(t.width, 4);
            assert!(t.settled.is_none());
        }
    }

    #[test]
    fn sparse_and_partial_flushes_do_not_lower_the_ceiling() {
        let mut t = Throughput::default();
        t.reset(4);
        for i in 0..20 {
            let now = Instant::now() + Duration::from_secs(i);
            t.completed(2, 500, now);
            t.completed(4, 0, now);
            t.completed(4, 100, now);
        }
        assert_eq!(t.width, 4);
        assert!(t.wide_rate.is_none());
    }

    #[test]
    fn native_feedback_requires_sustained_pressure_and_recovers_gradually() {
        let c = Control::default();
        let ack = |wait, pct| {
            c.observe(&serde_json::json!({"ingest_pressure":{"wait_us":wait,"memory_pct":pct}}))
        };
        c.observe(&serde_json::json!({}));
        ack(10_000, 25);
        ack(10_000, 25);
        assert_eq!(c.cap(4), 4);
        ack(10_000, 25);
        assert_eq!(c.cap(4), 2);
        ack(200, 93);
        assert_eq!(c.cap(4), 1);
        for _ in 0..50 {
            ack(500, 85);
        }
        assert_eq!(c.cap(4), 1);
        for _ in 0..12 {
            ack(300, 54);
        }
        assert_eq!(c.cap(4), 2);
        for _ in 0..40 {
            ack(300, 54);
        }
        assert_eq!(c.cap(4), 4);
        c.busy();
        assert_eq!(c.cap(4), 2);
    }
}
