//! Checks on data sources.

use super::*;

impl Checker<'_> {
    pub(super) fn csv(&mut self, file: usize, here: &[String], csv: &Csv) {
        let delimiter = csv.delimiter.clone().unwrap_or_else(|| ",".to_owned());
        if delimiter.chars().count() != 1 {
            self.error(file, &at(here, &["delimiter"]), "out-of-range", "`delimiter` must be a single character");
        }
        let found = self.file_exists(file, &at(here, &["file"]), &csv.file, "CSV file");
        if csv.variables.is_empty() {
            // The first row names the columns.
            if let Some(path) = found {
                let first = std::fs::read_to_string(&path).ok().and_then(|text| text.lines().next().map(str::to_owned)).unwrap_or_default();
                for column in first.split(delimiter.as_str()) {
                    let column = column.trim().trim_matches('"');
                    self.define(file, &at(here, &["file"]), column);
                }
            }
        } else {
            for (i, name) in csv.variables.iter().enumerate() {
                self.define(file, &at(here, &["variables", &i.to_string()]), name);
            }
        }
    }
}
