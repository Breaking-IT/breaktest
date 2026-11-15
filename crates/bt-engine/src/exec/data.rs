use super::*;
impl User<'_> {
    fn next(&self, c: &Cursor) -> usize {
        match c {
            Cursor::All(c) => c.fetch_add(1, Ordering::Relaxed),
            Cursor::User(slot) => {
                let mut cursors = self.csv_cursors.borrow_mut();
                let n = cursors[*slot];
                cursors[*slot] = n.wrapping_add(1);
                n
            }
            Cursor::Workload(c) => {
                let mut cursors = c.lock().unwrap();
                let n = cursors.entry(self.csv_cursors.borrow()[0]).or_default();
                let previous = *n;
                *n = n.wrapping_add(1);
                previous
            }
        }
    }
    /// The next row of every CSV file of the user's profile, as a `csv` step would read it.
    pub fn profile_rows(&self) -> Result<(), Abort> {
        for source in self.profile_data {
            self.csv(source)?;
        }
        Ok(())
    }
    pub(super) fn csv(&self, s: &CsvSource) -> Result<(), Abort> {
        let n = self.next(&s.cursor);
        if n >= s.rows.len() {
            match s.end {
                bt_plan::model::CsvEnd::StopUser => return Err(Abort::StopUser),
                bt_plan::model::CsvEnd::StopTest => return Err(Abort::StopTest),
                _ => {}
            }
        }
        for (slot, value) in s.slots.iter().zip(&s.rows[n % s.rows.len()]) {
            self.set(*slot, value.clone());
        }
        Ok(())
    }
    pub(super) fn counter(&self, s: &CounterSource) -> Result<(), Abort> {
        if let (Some(stamp), Cursor::User(slot)) = (s.reset, &s.cursor) {
            let iteration = self.iteration.get() as usize + 1;
            let mut cursors = self.csv_cursors.borrow_mut();
            if cursors[stamp] != iteration {
                cursors[stamp] = iteration;
                cursors[*slot] = 0;
            }
        }
        let mut n = self.next(&s.cursor) as i128;
        if let Some(max) = s.max {
            n %= ((max as i128 - s.start as i128) / s.step as i128) + 1;
        }
        let value = s.start as i128 + n * s.step as i128;
        let value = match i64::try_from(value) {
            Ok(value) => value,
            Err(_) => {
                let _ = self.execution_failed(
                    "Counter",
                    "counter overflow; give max to wrap the sequence",
                    None,
                );
                return Err(Abort::StopTest);
            }
        };
        self.set(s.slot, format!("{value:0width$}", width = s.width));
        Ok(())
    }
    pub(super) fn random(&self, s: &RandomSource) {
        let index = self.next(&s.cursor) as u64;
        // SplitMix64 separates each stream and draw; no RNG state per virtual user.
        let mut seed = s.seed.wrapping_add(index.wrapping_mul(0x9e3779b97f4a7c15));
        if s.per_user {
            seed ^= self.id.wrapping_mul(0xbf58476d1ce4e5b9);
        }
        seed = (seed ^ (seed >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        seed = (seed ^ (seed >> 27)).wrapping_mul(0x94d049bb133111eb);
        seed ^= seed >> 31;
        let value = fastrand::Rng::with_seed(seed).i64(s.min..=s.max);
        self.set(s.slot, format!("{value:0width$}", width = s.width));
    }
}
