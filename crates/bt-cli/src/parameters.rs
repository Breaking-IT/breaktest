use std::{
    collections::{BTreeSet, HashMap},
    path::Path,
};
pub fn load(file: Option<&Path>, overrides: &[String]) -> Result<HashMap<String, String>, String> {
    let mut result = HashMap::new();
    if let Some(file) = file {
        if file.extension().and_then(|x| x.to_str()).is_some_and(|x| x.eq_ignore_ascii_case("yaml") || x.eq_ignore_ascii_case("yml")) {
            return Err(format!("{} is a YAML file; YAML is no longer supported: write the name/value mapping as JSON", file.display()));
        }
        let text = std::fs::read_to_string(file)
            .map_err(|e| format!("cannot read parameters {}: {e}", file.display()))?;
        result = parse(&text).map_err(|e| format!("{}: {e}", file.display()))?;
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
        let value: serde_json::Value = serde_json::from_str(text).map_err(|e| format!("parameters are not valid JSON: {e}"))?;
        let values = value
            .as_object()
            .ok_or("parameters file must be a JSON name/value mapping")?;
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
/// The names `${param(...)}` reads in the plan.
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
    if let Some(plan) = loaded.plan.as_ref().and_then(|plan| serde_json::to_value(plan).ok()) {
        walk(&plan, &mut out);
    }
    out.into_iter().collect()
}
