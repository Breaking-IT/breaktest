//! `--param` and `--param-file`, `--secret` and `--secret-file`: a JSON name/value mapping
//! with NAME=VALUE overrides.
use std::{collections::HashMap, path::Path};

/// Inputs for evaluating a project, without runtime secret bindings.
pub fn configuration(
    file: Option<&Path>,
    overrides: &[String],
) -> Result<HashMap<String, String>, String> {
    let inputs = load(file, overrides)?;
    if inputs
        .keys()
        .any(|key| key.starts_with(bt_check::SECRET_PREFIX))
    {
        return Err(
            "reserved parameter prefix; supply runtime credentials with --secret or --secret-file"
                .into(),
        );
    }
    Ok(inputs)
}

pub fn load(file: Option<&Path>, overrides: &[String]) -> Result<HashMap<String, String>, String> {
    let mut result = HashMap::new();
    if let Some(file) = file {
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

fn parse(text: &str) -> Result<HashMap<String, String>, String> {
    let mut result = HashMap::new();
    {
        let value: serde_json::Value = serde_json::from_str(text)
            .map_err(|e| format!("parameters are not valid JSON: {e}"))?;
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
