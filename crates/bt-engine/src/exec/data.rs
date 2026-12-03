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
    /// The next row of every CSV file of the user's profile. A returning user (a later
    /// iteration) keeps the row of the files that advance per user.
    pub fn profile_rows(&self) -> Result<(), Abort> {
        let returning = self.iteration.get() > 0;
        for source in self.profile_data {
            if !(returning && source.per_user) {
                self.csv(source)?;
            }
        }
        Ok(())
    }
    pub(super) fn csv(&self, s: &CsvSource) -> Result<(), Abort> {
        let n = self.next(&s.cursor);
        if n >= s.rows.len() {
            match s.end {
                bt_plan::model::CsvEnd::StopUser => {
                    self.data_ended.set(true);
                    return Err(Abort::StopUser);
                }
                bt_plan::model::CsvEnd::StopTest => return Err(Abort::StopTest),
                _ => {}
            }
        }
        for (slot, value) in s.slots.iter().zip(&s.rows[n % s.rows.len()]) {
            self.set(*slot, value.clone());
        }
        Ok(())
    }
}
