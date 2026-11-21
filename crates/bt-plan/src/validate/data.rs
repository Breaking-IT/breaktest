//! Checks on data sources.

use super::*;

impl Checker<'_> {
    /// A CSV source of a profile, whose file name is written at `file_at`.
    pub(super) fn csv_at(&mut self, file: usize, here: &[String], file_at: &[String], csv: &Csv) {
        let delimiter = csv.delimiter.clone().unwrap_or_else(|| ",".to_owned());
        if delimiter.len() != 1 {
            self.error(
                file,
                &at(here, &["delimiter"]),
                "out-of-range",
                "`delimiter` must be a single ASCII byte",
            );
        }
        if csv.header == Some(false) && csv.variables.is_empty() {
            self.error(
                file,
                here,
                "csv-header",
                "header: false requires explicit variables",
            );
        }
        let found = self.file_exists(file, file_at, &csv.file, "CSV file");
        if csv.variables.is_empty() {
            // The first row names the columns.
            if let Some(path) = found
                && delimiter.len() == 1
            {
                let first = crate::archive::reader(&path).ok().and_then(|reader| {
                    csv::ReaderBuilder::new()
                        .delimiter(delimiter.as_bytes()[0])
                        .quoting(csv.quoted != Some(false))
                        .has_headers(false)
                        .from_reader(reader)
                        .records()
                        .next()
                        .and_then(Result::ok)
                });
                if let Some(first) = first {
                    for column in &first {
                        self.define(file, file_at, column.trim());
                    }
                }
            }
        } else {
            for (i, name) in csv.variables.iter().enumerate() {
                self.define(file, &at(here, &["variables", &i.to_string()]), name);
            }
        }
    }
}
