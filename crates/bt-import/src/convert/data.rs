//! Variables and data files.

use super::*;

impl Converter<'_> {
    /// User Defined Variables: values every user starts with.
    pub(super) fn arguments(&mut self, element: &Element) {
        for argument in element.elements("Arguments.arguments") {
            let name = argument.text("Argument.name").trim();
            if !name.is_empty() {
                self.variables.insert(
                    name.to_owned(),
                    json!(text(argument.text("Argument.value"))),
                );
            }
        }
    }

    /// Finds a file the JMX refers to, in the archive or next to the JMX, and copies it into
    /// `folder` beside the plan. Returns the path to write in the plan.
    pub(super) fn file(&mut self, raw: &str, folder: &str, notes: &mut Vec<String>) -> String {
        let raw = raw.trim();
        if raw.contains("${") {
            return self.computed_file(raw, folder, notes);
        }
        let base = raw.rsplit(['/', '\\']).next().unwrap_or(raw);
        let target = format!("{folder}/{base}");
        if self.files.iter().any(|(path, _)| *path == target) {
            return target;
        }
        let from_archive = self
            .archive
            .iter()
            .find(|(path, _)| {
                path == &format!("files/{raw}")
                    || path == raw
                    || path.rsplit('/').next() == Some(base)
            })
            .map(|(_, bytes)| bytes.clone());
        let found = from_archive.or_else(|| {
            let path = Path::new(raw);
            let path = if path.is_absolute() {
                path.to_path_buf()
            } else {
                self.source_dir?.join(path)
            };
            std::fs::read(path).ok()
        });
        match found {
            Some(bytes) => {
                self.files.push((target.clone(), bytes));
                target
            }
            None => {
                notes.push(format!(
                    "the file `{raw}` was not found; put it at `{target}`"
                ));
                target
            }
        }
    }

    /// A file name with variables in it (`${size}KB.docx`): every file in the archive or next
    /// to the JMX whose name fits it is copied into `folder`, and the plan's path keeps the
    /// variables. A folder with variables in it is left for a person.
    fn computed_file(&mut self, raw: &str, folder: &str, notes: &mut Vec<String>) -> String {
        let (dir, base) = match raw.rfind(['/', '\\']) {
            Some(at) => (&raw[..at], &raw[at + 1..]),
            None => ("", raw),
        };
        let target = format!("{folder}/{base}");
        let fits = (!dir.contains("${")).then(|| name_pattern(base)).flatten();
        let Some(fits) = fits else {
            notes.push(format!(
                "the file name `{raw}` is computed; copy the files next to the plan"
            ));
            return text(raw);
        };
        let mut found: Vec<(String, Vec<u8>)> = self
            .archive
            .iter()
            .filter_map(|(path, bytes)| {
                let name = path.rsplit('/').next()?;
                fits.is_match(name)
                    .then(|| (name.to_owned(), bytes.clone()))
            })
            .collect();
        if found.is_empty() {
            let dir = Path::new(dir);
            let dir = if dir.is_absolute() {
                Some(dir.to_path_buf())
            } else {
                self.source_dir.map(|source| source.join(dir))
            };
            if let Some(Ok(entries)) = dir.map(std::fs::read_dir) {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if fits.is_match(&name)
                        && entry.file_type().is_ok_and(|kind| kind.is_file())
                        && let Ok(bytes) = std::fs::read(entry.path())
                    {
                        found.push((name, bytes));
                    }
                }
            }
        }
        if found.is_empty() {
            notes.push(format!(
                "the file name `{raw}` is computed and no file next to the JMX fits it; put the files at `{target}`"
            ));
        }
        found.sort();
        for (name, bytes) in found {
            let path = format!("{folder}/{name}");
            if !self.files.iter().any(|(known, _)| *known == path) {
                self.files.push((path, bytes));
            }
        }
        text(&target)
    }

    /// Reading options shared by profile files and flow-local CSV steps.
    pub(super) fn csv(&mut self, element: &Element) -> Value {
        let mut notes: Vec<String> = Vec::new();
        let file = self.file(element.text("filename"), "data", &mut notes);
        let delimiter = match element.text("delimiter") {
            "\\t" => "\t".to_owned(),
            "" => ",".to_owned(),
            other => other.to_owned(),
        };
        let names: Vec<String> = element
            .text("variableNames")
            .split(',')
            .map(|n| n.trim().to_owned())
            .filter(|n| !n.is_empty())
            .collect();
        let mut csv = Map::new();
        csv.insert("file".into(), json!(file));
        if !names.is_empty() {
            csv.insert("variables".into(), json!(names));
        }
        if element.flag("ignoreFirstLine", false) {
            csv.insert("header".into(), json!(true));
        }
        if !element.flag("quotedData", false) {
            csv.insert("quoted".into(), json!(false));
        }
        if element.flag("randomOrder", false) {
            csv.insert("order".into(), json!("random"));
        }
        if element.class == "RandomCSVDataSetConfig" {
            if element.flag("independentListPerThread", false) {
                csv.insert("sharing".into(), json!("user"));
            }
            if !element.flag("rewindOnTheEndOfList", true) {
                csv.insert("onEnd".into(), json!("stopUser"));
            }
            notes.push("random CSV uses a shuffle per source, reused on recycle; verify plugin-specific ordering".into());
        }
        if delimiter != "," {
            csv.insert("delimiter".into(), json!(delimiter));
        }
        match element.text("shareMode").trim() {
            "" | "shareMode.all" => {}
            "shareMode.thread" => {
                csv.insert("sharing".into(), json!("perUser"));
            }
            "shareMode.group" => {
                csv.insert("sharing".into(), json!("workload"));
            }
            // A sharing key of its own: every user of every thread group reading this element
            // shares one position, as the plan's default does.
            _ => {}
        }
        if !element.flag("recycle", true) {
            if element.flag("stopThread", false) {
                csv.insert("onEnd".into(), json!("stopUser"));
            } else {
                notes.push("at the end of the file JMeter keeps the last values; the plan starts again from the top".into());
            }
        }
        self.record(
            element,
            if notes.is_empty() {
                Outcome::Converted
            } else {
                Outcome::Review(notes.join("; "))
            },
        );
        Value::Object(csv)
    }
}

impl Converter<'_> {
    /// JMeter data generators advance on their enclosing controller's iteration.
    pub(super) fn generator(&mut self, element: &Element) -> Option<Value> {
        let counter = element.class == "CounterConfig";
        let get = |name: &str| element.text(name).trim().to_owned();
        let (name, min, max, step, format, per_user, seed) = if counter {
            (
                get("CounterConfig.name"),
                get("CounterConfig.start"),
                get("CounterConfig.end"),
                get("CounterConfig.incr"),
                get("CounterConfig.format"),
                element.flag("CounterConfig.per_user", false),
                String::new(),
            )
        } else {
            (
                get("variableName"),
                get("minimumValue"),
                get("maximumValue"),
                "1".to_owned(),
                get("outputFormat"),
                element.flag("perThread", false),
                get("randomSeed"),
            )
        };
        let mut problems: Vec<String> = Vec::new();
        let integer = |raw: &str, what: &str, problems: &mut Vec<String>| match raw.parse::<i64>() {
            Ok(n) => Some(n),
            Err(_) => {
                problems.push(format!("the {what} `{raw}` is not a whole number"));
                None
            }
        };
        if name.is_empty() {
            problems.push("the generator has no variable name".into());
        }
        let start = if counter && min.is_empty() {
            Some(0)
        } else {
            integer(
                &min,
                if counter { "start" } else { "minimum" },
                &mut problems,
            )
        };
        let end = if max.is_empty() && counter {
            None
        } else {
            integer(&max, if counter { "end" } else { "maximum" }, &mut problems)
        };
        let step = if step.is_empty() {
            Some(1)
        } else {
            integer(&step, "increment", &mut problems)
        };
        // `#` digits pad nothing; `0` digits pad to their number.
        let format = match format.as_str() {
            f if f.chars().all(|c| c == '#') => None,
            f if f.chars().all(|c| c == '0') => Some(f.to_owned()),
            f => {
                problems.push(format!("the format `{f}` is not converted"));
                None
            }
        };
        let seed = if seed.is_empty() {
            None
        } else {
            integer(&seed, "seed", &mut problems)
        };
        if !problems.is_empty() {
            self.record(
                element,
                Outcome::Review(format!(
                    "{}; the generator is not converted",
                    problems.join("; ")
                )),
            );
            return None;
        }
        let mut value = Map::new();
        value.insert("variable".into(), json!(name));
        value.insert("perUser".into(), json!(per_user));
        if let Some(format) = format {
            value.insert("format".into(), json!(format));
        }
        if counter {
            value.insert("start".into(), json!(start));
            value.insert("step".into(), json!(step));
            if let Some(end) = end {
                value.insert("max".into(), json!(end));
            }
            // JMeter only resets a counter kept per user.
            if per_user && element.flag("CounterConfig.reset_on_tg_iteration", false) {
                value.insert("resetEachIteration".into(), json!(true));
            }
        } else {
            value.insert("min".into(), json!(start));
            value.insert("max".into(), json!(end));
            if let Some(seed) = seed {
                value.insert("seed".into(), json!(seed as u64));
            }
        }
        self.record(element, Outcome::Converted);
        Some(json!({ if counter { "counter" } else { "random" }: value }))
    }

    /// User Parameters: the same values for every user become a `set` step.
    pub(super) fn user_parameters(&mut self, element: &Element) -> Option<Value> {
        let texts = |items: &[(String, crate::jmx::Prop)]| {
            items
                .iter()
                .filter_map(|(_, p)| {
                    if let crate::jmx::Prop::Text(t) = p {
                        Some(t.clone())
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>()
        };
        let names = texts(element.list("UserParameters.names"));
        let rows: Vec<Vec<String>> = element
            .list("UserParameters.thread_values")
            .iter()
            .filter_map(|(_, p)| {
                if let crate::jmx::Prop::List(items) = p {
                    Some(texts(items))
                } else {
                    None
                }
            })
            .collect();
        let distinct = rows.iter().skip(1).any(|row| *row != rows[0]);
        match rows.first() {
            Some(row) if !distinct && row.len() == names.len() && !names.is_empty() => {
                let values: Map<String, Value> = names
                    .iter()
                    .zip(row)
                    .map(|(n, v)| (n.trim().to_owned(), json!(text(v))))
                    .collect();
                self.record(element, Outcome::Converted);
                Some(json!({ "set": values }))
            }
            _ => {
                self.record(
                    element,
                    Outcome::Review("different values per user are not converted".into()),
                );
                None
            }
        }
    }
}

/// The file names a name with `${…}` in it can be: each `${…}` stands for any text.
fn name_pattern(name: &str) -> Option<regex::Regex> {
    let mut pattern = String::from("^");
    let mut literal = false;
    let mut rest = name;
    while let Some(start) = rest.find("${") {
        let mut depth = 0usize;
        let end = rest[start..].char_indices().find_map(|(i, c)| {
            match c {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(start + i + 1);
                    }
                }
                _ => {}
            }
            None
        })?;
        literal |= start > 0;
        pattern.push_str(&regex::escape(&rest[..start]));
        pattern.push_str(".+");
        rest = &rest[end..];
    }
    literal |= !rest.is_empty();
    pattern.push_str(&regex::escape(rest));
    pattern.push('$');
    // A name that is only variables would take every file.
    literal.then(|| regex::Regex::new(&pattern).ok()).flatten()
}
