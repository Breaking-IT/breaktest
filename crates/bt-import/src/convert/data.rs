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
        let names: Vec<String> = element.text("variableNames").split(',').map(|n| n.trim().to_owned()).filter(|n| !n.is_empty()).collect();
        let mut csv = Map::new();
        csv.insert("file".into(), json!(file));
        if !names.is_empty() { csv.insert("variables".into(), json!(names)); }
        if element.flag("ignoreFirstLine", false) { csv.insert("header".into(), json!(true)); }
        if !element.flag("quotedData", false) { csv.insert("quoted".into(), json!(false)); }
        if element.class == "RandomCSVDataSetConfig" {
            if element.flag("randomOrder", false) { csv.insert("order".into(), json!("random")); }
            if element.flag("independentListPerThread", false) { csv.insert("sharing".into(), json!("user")); }
            if !element.flag("rewindOnTheEndOfList", true) { csv.insert("onEnd".into(), json!("stopUser")); }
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
            "shareMode.group" => { csv.insert("sharing".into(), json!("workload")); }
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

impl Converter<'_> {
    /// JMeter data generators advance on their enclosing controller's iteration.
    pub(super) fn generator(&mut self, element: &Element) -> Option<Value> {
        let counter=element.class=="CounterConfig";
        let (name,min,max,step,format,per_user,seed)=if counter {
            (element.text("CounterConfig.name"),element.text("CounterConfig.start"),element.text("CounterConfig.end"),element.text("CounterConfig.incr"),element.text("CounterConfig.format"),element.flag("CounterConfig.per_user",false),"")
        } else {(element.text("variableName"),element.text("minimumValue"),element.text("maximumValue"),"1",element.text("outputFormat"),element.flag("perThread",false),element.text("randomSeed"))};
        let parsed=(min.parse::<i64>(),max.parse::<i64>(),step.parse::<i64>());
        if name.is_empty()||(!counter&&parsed.1.is_err())||parsed.0.is_err()||(!max.is_empty()&&parsed.1.is_err())||parsed.2.is_err()||(!format.is_empty()&&!format.chars().all(|c|c=='0'))||(!seed.is_empty()&&seed.parse::<u64>().is_err())||element.flag("CounterConfig.reset_on_tg_iteration",false) {
            self.record(element,Outcome::Review("data generator needs review: computed bounds, reset-on-iteration, or non-zero-padding format are not converted".into()));return None;
        }
        let mut value=Map::new();value.insert("variable".into(),json!(name));value.insert("perUser".into(),json!(per_user));
        if !format.is_empty(){value.insert("format".into(),json!(format));}
        if counter {
            value.insert("start".into(),json!(parsed.0.unwrap()));value.insert("step".into(),json!(parsed.2.unwrap()));
            if !max.is_empty(){value.insert("max".into(),json!(parsed.1.unwrap()));}
        } else {
            value.insert("min".into(),json!(parsed.0.unwrap()));value.insert("max".into(),json!(parsed.1.ok()?));
            if !seed.is_empty(){value.insert("seed".into(),json!(seed.parse::<u64>().unwrap()));}
        }
        self.record(element,Outcome::Converted);
        Some(json!({if counter {"counter"}else{"random"}:value}))
    }
}
