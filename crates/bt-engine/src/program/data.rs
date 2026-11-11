//! Compiled data sources.

use super::*;

pub struct CsvSource {
    pub id: usize,
    pub rows: Vec<Vec<String>>,
    pub slots: Vec<usize>,
    pub shared: bool,
    pub recycle: bool,
    pub cursor: AtomicUsize,
}

/// Splits one CSV line; fields may be quoted, with `""` for a quote inside.
pub(super) fn split_csv(line: &str, delimiter: char) -> Vec<String> {
    let mut fields = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                field.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            c if c == delimiter && !quoted => fields.push(std::mem::take(&mut field)),
            c => field.push(c),
        }
    }
    fields.push(field);
    fields
}

impl Compiler<'_> {
    pub(super) fn csv(&mut self, file: usize, csv: &m::Csv) -> Option<CsvSource> {
        let path = self.loaded.dir_of(file).join(&csv.file);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) => {
                self.errors.push(format!("cannot read CSV file {}: {e}", path.display()));
                return None;
            }
        };
        let delimiter = csv.delimiter.as_deref().and_then(|d| d.chars().next()).unwrap_or(',');
        let mut rows: Vec<Vec<String>> = text.lines().filter(|l| !l.trim().is_empty()).map(|l| split_csv(l, delimiter)).collect();
        let names: Vec<String> = if csv.variables.is_empty() {
            if rows.is_empty() {
                Vec::new()
            } else {
                rows.remove(0).into_iter().map(|n| n.trim().to_owned()).collect()
            }
        } else {
            csv.variables.clone()
        };
        if rows.is_empty() {
            self.errors.push(format!("CSV file {} has no data rows", path.display()));
            return None;
        }
        let id = self.csv_sources;
        self.csv_sources += 1;
        Some(CsvSource {
            id,
            rows,
            slots: names.iter().map(|n| self.slot(n)).collect(),
            shared: csv.sharing != Some(m::CsvSharing::PerUser),
            recycle: csv.on_end != Some(m::CsvEnd::StopUser),
            cursor: AtomicUsize::new(0),
        })
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    #[test]
    fn csv_fields_can_be_quoted() {
        assert_eq!(split_csv(r#"a,"b,c","say ""hi""""#, ','), vec!["a", "b,c", r#"say "hi""#]);
    }
}
