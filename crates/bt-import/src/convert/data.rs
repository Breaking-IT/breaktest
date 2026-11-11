//! Variables and data files.

use super::*;

impl Converter<'_> {
    /// User Defined Variables: values every user starts with.
    pub(super) fn arguments(&mut self, element: &Element) {
        for argument in element.elements("Arguments.arguments") {
            let name = argument.text("Argument.name").trim();
            if !name.is_empty() {
                self.variables.insert(name.to_owned(), json!(text(argument.text("Argument.value"))));
            }
        }
    }

    /// Finds a file the JMX refers to, in the archive or next to the JMX, and copies it into
    /// `folder` beside the plan. Returns the path to write in the plan.
    pub(super) fn file(&mut self, raw: &str, folder: &str, notes: &mut Vec<String>) -> String {
        let raw = raw.trim();
        if raw.contains("${") {
            notes.push(format!("the file name `{raw}` is computed; copy the files next to the plan"));
            return text(raw);
        }
        let base = raw.rsplit(['/', '\\']).next().unwrap_or(raw);
        let target = format!("{folder}/{base}");
        if self.files.iter().any(|(path, _)| *path == target) {
            return target;
        }
        let from_archive = self.archive.iter().find(|(path, _)| path == &format!("files/{raw}") || path == raw || path.rsplit('/').next() == Some(base)).map(|(_, bytes)| bytes.clone());
        let found = from_archive.or_else(|| {
            let path = Path::new(raw);
            let path = if path.is_absolute() { path.to_path_buf() } else { self.source_dir?.join(path) };
            std::fs::read(path).ok()
        });
        match found {
            Some(bytes) => {
                self.files.push((target.clone(), bytes));
                target
            }
            None => {
                notes.push(format!("the file `{raw}` was not found; put it at `{target}`"));
                target
            }
        }
    }

    /// CSV Data Set Config: becomes a `csv` step at the start of its flow.
    pub(super) fn csv(&mut self, element: &Element) {
        let mut notes: Vec<String> = Vec::new();
        let file = self.file(element.text("filename"), "data", &mut notes);
        let delimiter = match element.text("delimiter") {
            "\\t" => "\t".to_owned(),
            "" => ",".to_owned(),
            other => other.to_owned(),
        };
        let mut names: Vec<String> = element.text("variableNames").split(',').map(|n| n.trim().to_owned()).filter(|n| !n.is_empty()).collect();
        if names.is_empty() {
            // JMeter takes the names from the first line of the file.
            let header = self.files.iter().find(|(path, _)| *path == file).and_then(|(_, bytes)| String::from_utf8_lossy(bytes).lines().next().map(str::to_owned));
            match header {
                Some(line) => {
                    names = line.split(delimiter.as_str()).map(|n| n.trim().trim_matches('"').to_owned()).collect();
                    notes.push("the names come from the file's first line, which a plan reads as data until a header option exists (WP5)".into());
                }
                None => notes.push("the variable names come from the file's first line, which could not be read".into()),
            }
        } else if element.flag("ignoreFirstLine", false) {
            notes.push("\"ignore first line\" is not converted yet (WP5)".into());
        }
        let mut csv = Map::new();
        csv.insert("file".into(), json!(file));
        csv.insert("variables".into(), json!(names));
        if delimiter != "," {
            csv.insert("delimiter".into(), json!(delimiter));
        }
        match element.text("shareMode").trim() {
            "" | "shareMode.all" => {}
            "shareMode.thread" => {
                csv.insert("sharing".into(), json!("perUser"));
            }
            other => notes.push(format!("sharing `{other}` is not converted yet (WP5); the file is shared by all users")),
        }
        if !element.flag("recycle", true) {
            if element.flag("stopThread", false) {
                csv.insert("onEnd".into(), json!("stopUser"));
            } else {
                notes.push("at the end of the file JMeter keeps the last values; the plan starts again from the top".into());
            }
        }
        self.data.push(json!({ "csv": csv }));
        self.record(element, if notes.is_empty() { Outcome::Converted } else { Outcome::Review(notes.join("; ")) });
    }
}
