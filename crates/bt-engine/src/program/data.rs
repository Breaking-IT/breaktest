//! A profile's CSV files are loaded once. Only user-scoped sources allocate a per-user cursor.
use super::*;
use std::sync::Mutex;
pub enum Cursor {
    All(AtomicUsize),
    Workload(Mutex<std::collections::HashMap<usize, usize>>),
    User(usize),
}
pub struct CsvSource {
    pub rows: Vec<Vec<String>>,
    pub slots: Vec<usize>,
    pub cursor: Cursor,
    pub end: m::CsvEnd,
}
impl Compiler<'_> {
    fn data_slot(&mut self) -> usize {
        self.csv_sources += 1;
        self.csv_sources
    }
    fn cursor(&mut self, per_user: bool) -> Cursor {
        if per_user {
            Cursor::User(self.data_slot())
        } else {
            Cursor::All(AtomicUsize::new(0))
        }
    }
    pub(super) fn csv(&mut self, file: usize, c: &m::Csv) -> Option<CsvSource> {
        let path = self.loaded.dir_of(file).join(&c.file);
        let delimiter = c.delimiter.as_deref().unwrap_or(",").as_bytes()[0];
        let mut reader = match bt_plan::archive::reader(&path).map(|file| {
            csv::ReaderBuilder::new().delimiter(delimiter).has_headers(false).quoting(c.quoted != Some(false)).flexible(true).from_reader(file)
        }) {
            Ok(r) => r,
            Err(e) => {
                self.errors.push(format!("CSV {}: {e}", path.display()));
                return None;
            }
        };
        let mut rows = Vec::new();
        for row in reader.records() {
            match row {
                Ok(r) => rows.push(r.iter().map(str::to_owned).collect::<Vec<_>>()),
                Err(e) => {
                    self.errors.push(format!("CSV {}: {e}", path.display()));
                    return None;
                }
            }
        }
        let header = c.header.unwrap_or(c.variables.is_empty());
        let names = if header && !rows.is_empty() {
            let first = rows.remove(0);
            if c.variables.is_empty() {
                first.into_iter().map(|s| s.trim().to_string()).collect()
            } else {
                c.variables.clone()
            }
        } else {
            c.variables.clone()
        };
        if names.is_empty() || rows.is_empty() {
            self.errors.push(format!(
                "CSV {} needs column names and data rows",
                path.display()
            ));
            return None;
        }
        let explicit_names = !c.variables.is_empty();
        if rows.iter().any(|r| if explicit_names { r.len() < names.len() } else { r.len() != names.len() }) {
            self.errors.push(format!(
                "CSV {}: each record must have {}{} fields",
                path.display(),
                if explicit_names { "at least " } else { "" },
                names.len()
            ));
            return None;
        }
        // Explicit variables select the leading columns; discard unused trailing data.
        if explicit_names { for row in &mut rows { row.truncate(names.len()); } }
        if c.order == Some(m::CsvOrder::Random) {
            let mut rng = c.seed.map(fastrand::Rng::with_seed).unwrap_or_default();
            rng.shuffle(&mut rows);
        }
        let cursor = match c.sharing.unwrap_or(m::CsvSharing::Shared) {
            m::CsvSharing::Shared => self.cursor(false),
            m::CsvSharing::PerUser => self.cursor(true),
            m::CsvSharing::Workload => {
                self.csv_sources = self.csv_sources.max(1);
                Cursor::Workload(Mutex::new(Default::default()))
            }
        };
        Some(CsvSource {
            rows,
            slots: names.iter().map(|n| self.slot(n)).collect(),
            cursor,
            end: c.on_end.unwrap_or(m::CsvEnd::Recycle),
        })
    }
}
