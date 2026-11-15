//! Checks on data sources.

use super::*;

impl Checker<'_> {
    fn format(&mut self, file: usize, here: &[String], format: Option<&str>) {
        if let Some(format) = format {
            if format.is_empty() || format.len() > 64 || !format.chars().all(|c| c == '0') {
                self.error(
                    file,
                    here,
                    "data-format",
                    "format must contain 1 to 64 zeroes, such as 000",
                );
            }
        }
    }
    pub(super) fn counter(&mut self, file: usize, here: &[String], c: &Counter) {
        self.define(file, &at(here, &["variable"]), &c.variable);
        if c.step.unwrap_or(1) <= 0 {
            self.error(file, here, "counter-step", "counter step must be positive");
        }
        if c.max.is_some_and(|max| max < c.start.unwrap_or(1)) {
            self.error(
                file,
                here,
                "counter-range",
                "counter max must be at least start",
            );
        }
        self.format(file, &at(here, &["format"]), c.format.as_deref());
        if c.reset_each_iteration == Some(true) && c.per_user == Some(false) {
            self.error(
                file,
                &at(here, &["resetEachIteration"]),
                "counter-reset",
                "a shared counter cannot begin again each iteration; drop `resetEachIteration` or `perUser: false`",
            );
        }
    }
    pub(super) fn random(&mut self, file: usize, here: &[String], r: &RandomVariable) {
        self.define(file, &at(here, &["variable"]), &r.variable);
        if r.max < r.min {
            self.error(
                file,
                here,
                "random-range",
                "random max must be at least min",
            );
        }
        self.format(file, &at(here, &["format"]), r.format.as_deref());
    }

    pub(super) fn csv(&mut self, file: usize, here: &[String], csv: &Csv) {
        self.csv_at(file, here, &at(here, &["file"]), csv);
    }

    /// As `csv`, for a source whose file name is written at `file_at`.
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
            if let Some(path) = found {
                if delimiter.len() == 1 {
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
            }
        } else {
            for (i, name) in csv.variables.iter().enumerate() {
                self.define(file, &at(here, &["variables", &i.to_string()]), name);
            }
        }
    }
}
