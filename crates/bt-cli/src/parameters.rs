use std::{
    collections::{BTreeSet, HashMap},
    path::Path,
};
pub fn load(file: Option<&Path>, overrides: &[String]) -> Result<HashMap<String, String>, String> {
    let mut result = HashMap::new();
    if let Some(file) = file {
        let text = std::fs::read_to_string(file)
            .map_err(|e| format!("cannot read parameters {}: {e}", file.display()))?;
        result = parse(&text)?;
    }
    for arg in overrides {
        let (k, v) = arg.split_once('=').ok_or("--param expects NAME=VALUE")?;
        if k.is_empty() {
            return Err("parameter name cannot be empty".into());
        }
        result.insert(k.into(), v.into());
    }
    Ok(result)
}

/// The parameter file packed in the archive a plan was loaded from (`bt pack --params`).
pub fn packed(loaded: &bt_plan::load::Loaded) -> Result<HashMap<String, String>, String> {
    let Some(archive) = loaded.files.first().and_then(|f| bt_plan::archive::of(&f.path)) else { return Ok(HashMap::new()) };
    let Some(name) = &archive.manifest.params else { return Ok(HashMap::new()) };
    let bytes = archive.get(name).ok_or_else(|| format!("the archive has no parameter file {name}"))?;
    parse(&String::from_utf8_lossy(bytes)).map_err(|e| format!("{name} in the archive: {e}"))
}

fn parse(text: &str) -> Result<HashMap<String, String>, String> {
    let mut result = HashMap::new();
    {
        let source = bt_plan::source::Source::parse(text)
            .map_err(|e| format!("parameters line {}: {}", e.line, e.message))?;
        let values = source
            .value
            .as_object()
            .ok_or("parameters file must be a name/value mapping")?;
        for (k, v) in values {
            let v = match v {
                serde_json::Value::String(s) => s.clone(),
                serde_json::Value::Bool(_) | serde_json::Value::Number(_) => v.to_string(),
                _ => return Err(format!("parameter `{k}` must be text, number or boolean")),
            };
            if k.is_empty() {
                return Err("parameter name cannot be empty".into());
            }
            result.insert(k.clone(), v);
        }
    }
    Ok(result)
}
pub fn used(loaded: &bt_plan::load::Loaded) -> Vec<String> {
    use bt_plan::template::{Segment, parse};
    fn segments(items: &[Segment], out: &mut BTreeSet<String>) {
        for s in items {
            if let Segment::Call { name, arguments } = s {
                if name == "param" {
                    if let Some(a) = arguments.first() {
                        out.insert(match a.as_slice() {
                            [Segment::Text(s)] => s.clone(),
                            _ => "<computed name>".into(),
                        });
                    }
                }
                for a in arguments {
                    segments(a, out);
                }
            }
        }
    }
    fn walk(v: &serde_json::Value, out: &mut BTreeSet<String>) {
        match v {
            serde_json::Value::String(s) => {
                if let Ok(parts) = parse(s) {
                    segments(&parts, out);
                }
            }
            serde_json::Value::Array(a) => {
                for v in a {
                    walk(v, out)
                }
            }
            serde_json::Value::Object(m) => {
                for v in m.values() {
                    walk(v, out)
                }
            }
            _ => {}
        }
    }
    let mut out = BTreeSet::new();
    for f in &loaded.files {
        if let Some(s) = &f.source {
            walk(&s.value, &mut out);
        }
    }
    out.into_iter().collect()
}
