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
    /// The user takes its row as it starts and keeps it (`advance: "user"`).
    pub per_user: bool,
}
/// How a data file's rows are drawn.
pub(super) struct RowOptions {
    pub order: Option<m::CsvOrder>,
    pub seed: Option<u64>,
    pub sharing: Option<m::CsvSharing>,
    pub end: Option<m::CsvEnd>,
    pub advance: Option<m::CsvAdvance>,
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
        let bytes = match bt_plan::archive::read(&path) {
            Ok(b) => b,
            Err(e) => {
                self.errors.push(format!("CSV {}: {e}", path.display()));
                return None;
            }
        };
        let mut reader = csv::ReaderBuilder::new()
            .delimiter(delimiter)
            .has_headers(false)
            .quoting(c.quoted != Some(false))
            .flexible(true)
            .from_reader(bytes.as_slice());
        let mut lines = crate::csvrows::Lines::new(&bytes);
        let mut rows: Vec<(u64, Vec<String>)> = Vec::new();
        for row in reader.records() {
            match row {
                Ok(r) => rows.push((
                    lines.of(r.position().map_or(0, |p| p.byte())),
                    r.iter().map(str::to_owned).collect::<Vec<_>>(),
                )),
                Err(e) => {
                    self.errors.push(format!("CSV {}: {e}", path.display()));
                    return None;
                }
            }
        }
        let header = c.header.unwrap_or(c.variables.is_empty());
        let mut header_len = None;
        let names = if header && !rows.is_empty() {
            let first = rows.remove(0).1;
            header_len = Some(first.len());
            if c.variables.is_empty() {
                first.into_iter().map(|s| s.trim().to_string()).collect()
            } else {
                c.variables.clone()
            }
        } else {
            c.variables.clone()
        };
        let numbered = rows;
        if names.is_empty() || numbered.is_empty() {
            self.errors.push(format!(
                "CSV {} needs column names and data rows",
                path.display()
            ));
            return None;
        }
        // A header line sets the declared width; explicit names select the leading columns.
        let expected = header_len.unwrap_or(names.len());
        let (rows, warnings) = crate::csvrows::fit(&c.file, expected, names.len(), numbered);
        for warning in warnings {
            crate::run_log::stderr(format_args!("warning: {warning}"));
        }
        Some(self.row_source(
            names,
            rows,
            RowOptions {
                order: c.order,
                seed: c.seed,
                sharing: c.sharing,
                end: c.on_end,
                advance: c.advance,
            },
        ))
    }

    pub(super) fn row_source(
        &mut self,
        names: Vec<String>,
        mut rows: Vec<Vec<String>>,
        RowOptions {
            order,
            seed,
            sharing,
            end,
            advance,
        }: RowOptions,
    ) -> CsvSource {
        if order == Some(m::CsvOrder::Random) {
            let mut rng = seed.map(fastrand::Rng::with_seed).unwrap_or_default();
            rng.shuffle(&mut rows);
        }
        let cursor = match sharing.unwrap_or(m::CsvSharing::Shared) {
            m::CsvSharing::Shared => self.cursor(false),
            m::CsvSharing::PerUser => self.cursor(true),
            m::CsvSharing::Workload => {
                self.csv_sources = self.csv_sources.max(1);
                Cursor::Workload(Mutex::new(Default::default()))
            }
        };
        CsvSource {
            rows,
            slots: names.iter().map(|n| self.slot(n)).collect(),
            cursor,
            end: end.unwrap_or(m::CsvEnd::Recycle),
            per_user: advance == Some(m::CsvAdvance::User),
        }
    }
}
