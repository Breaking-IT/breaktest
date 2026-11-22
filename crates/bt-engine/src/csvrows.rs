//! The width rules shared by profile `files` CSVs and `vu.csv` / `csv()` in flows.
//!
//! A row with fewer fields than the columns gets `""` for the missing trailing ones (JMeter
//! keeps the previous value; one fixed answer is easier to reason about). A row with more
//! fields keeps only the columns. Both are reported once per file, never per row. Blank lines
//! are skipped by the reader. The work is done when the file loads, so the per-row path is
//! unchanged: every stored row already has exactly one field per column.

/// Records of one file as `(line, fields)`; returns rows of exactly `keep` fields and the
/// warnings (at most one for short rows and one for long rows).
///
/// `expected` is the width the file declares (its header line, else the column names);
/// `keep` is the number of columns read.
pub fn fit(
    file: &str,
    expected: usize,
    keep: usize,
    records: Vec<(u64, Vec<String>)>,
) -> (Vec<Vec<String>>, Vec<String>) {
    let want = expected.max(keep);
    let (mut short, mut long) = (None::<(u64, usize, usize)>, None::<(u64, usize, usize)>);
    let rows = records
        .into_iter()
        .map(|(line, mut fields)| {
            let n = fields.len();
            if n < want {
                short.get_or_insert((line, n, 0)).2 += 1;
            } else if n > expected {
                long.get_or_insert((line, n, 0)).2 += 1;
            }
            fields.resize(keep, String::new());
            fields
        })
        .collect();
    let mut warnings = Vec::new();
    if let Some((line, n, count)) = short {
        warnings.push(format!(
            "CSV {file}: line {line} has {n} of {want} fields; the missing columns are empty (\"\") in {count} row(s)"
        ));
    }
    if let Some((line, n, count)) = long {
        warnings.push(format!(
            "CSV {file}: line {line} has {n} fields, more than the {expected} columns; the extra fields are ignored in {count} row(s)"
        ));
    }
    (rows, warnings)
}

/// Line numbers of records read in order. The `csv` reader's own line count skips blank lines,
/// so the line is counted from the record's byte offset instead.
pub struct Lines<'a> {
    bytes: &'a [u8],
    at: usize,
    line: u64,
}
impl<'a> Lines<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Lines {
            bytes,
            at: 0,
            line: 1,
        }
    }
    /// The 1-based line on which a record starting at byte `offset` begins.
    pub fn of(&mut self, offset: u64) -> u64 {
        // The offset may point at blank lines the reader skipped before the record.
        let mut offset = (offset as usize).min(self.bytes.len());
        while self
            .bytes
            .get(offset)
            .is_some_and(|b| matches!(b, b'\n' | b'\r'))
        {
            offset += 1;
        }
        if offset >= self.at {
            self.line += self.bytes[self.at..offset]
                .iter()
                .filter(|b| **b == b'\n')
                .count() as u64;
            self.at = offset;
        }
        self.line
    }
}
