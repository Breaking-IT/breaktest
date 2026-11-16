//! Structured TypeScript output shared by recorder/HAR/JMX producers.
//! Unsupported semantics are errors, never silently dropped requests.
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

pub fn from_yaml(yaml: &str) -> Result<String, String> {
    let loaded = bt_plan::load_text(std::path::Path::new("recorded.yaml"), Some(yaml));
    let plan = loaded.plan.ok_or_else(|| {
        loaded
            .diagnostics
            .iter()
            .map(|d| d.message.as_str())
            .collect::<Vec<_>>()
            .join("; ")
    })?;
    emit(&plan)
}

pub fn emit(plan: &bt_plan::model::Plan) -> Result<String, String> {
    let root = serde_json::to_value(plan).map_err(|e| e.to_string())?;
    let flows = root["flows"].as_object().ok_or("Plan has no flows")?;
    let names: BTreeMap<String, String> = flows
        .keys()
        .enumerate()
        .map(|(i, key)| (key.clone(), format!("flow{i}")))
        .collect();
    let mut out = String::from("import { flow, defineProject } from \"breaktest\";\n\n");
    let mut variable_names = BTreeSet::new();
    collect_variables(&root, &mut variable_names);
    let seed = if variable_names.is_empty() {
        String::new()
    } else {
        format!(
            "for (const key of {}) {{ if (!Object.hasOwn(vu.state, key)) vu.state[key] = (globalThis as any).vars.get(key); }}\n",
            serde_json::to_string(&variable_names).map_err(|e| e.to_string())?
        )
    };
    let headers = root["shared"]["headers"].as_object();
    for (id, flow) in flows {
        let mut options = flow.as_object().cloned().ok_or("Invalid flow")?;
        let steps = options.remove("steps").unwrap_or(Value::Array(vec![]));
        let setup = options.remove("setup");
        let teardown = options.remove("teardown");
        options
            .entry("name".to_string())
            .or_insert(Value::String(id.clone()));
        let mut option_text = data(&Value::Object(options))?;
        option_text.pop();
        for (key, lifecycle) in [("setup", setup), ("teardown", teardown)] {
            if let Some(steps) = lifecycle.filter(|v| v.as_array().is_some_and(|a| !a.is_empty())) {
                option_text.push_str(&format!(", {key}: async (vu) => {{\n"));
                option_text.push_str(&seed);
                steps_to_ts(
                    &steps,
                    &mut option_text,
                    1,
                    headers,
                    &root["shared"]["transactions"],
                    0,
                )?;
                option_text.push_str("}");
            }
        }
        option_text.push('}');
        out.push_str(&format!(
            "export const {} = flow({}, async (vu) => {{\n",
            names[id], option_text
        ));
        out.push_str(&seed);
        steps_to_ts(
            &steps,
            &mut out,
            1,
            headers,
            &root["shared"]["transactions"],
            0,
        )?;
        out.push_str("});\n\n");
    }
    let mut config = root.as_object().cloned().unwrap();
    for key in ["version", "flows", "shared", "include"] {
        config.remove(key);
    }
    let mut serialized =
        serde_json::to_string_pretty(&Value::Object(config)).map_err(|e| e.to_string())?;
    // Replace only structural flow reference fields, not arbitrary matching string values.
    for (id, symbol) in &names {
        serialized = serialized.replace(
            &format!("\"flow\": {}", quote(id)),
            &format!("\"flow\": {symbol}"),
        );
    }
    out.push_str(&format!("export default defineProject({serialized});\n"));
    Ok(out)
}
// Local state serves TS templates; native variables remain visible to native checks/scripts.
const VARS: &str = "const nativeVars = (globalThis as any).vars; const put = (key: string, value: any) => { vu.state[key] = value; nativeVars.put(key, value); }; const vars = { get: (key: string): any => Object.hasOwn(vu.state, key) ? vu.state[key] : nativeVars.get(key), set: put, put, remove: (key: string) => { delete vu.state[key]; nativeVars.remove(key); }, contains: (key: string) => Object.hasOwn(vu.state, key) || nativeVars.has(key), has: (key: string) => Object.hasOwn(vu.state, key) || nativeVars.has(key) }; const log = vu.log;";
fn collect_variables(value: &Value, names: &mut BTreeSet<String>) {
    match value {
        Value::Object(fields) => {
            if let Some(variables) = fields.get("variables").and_then(Value::as_object) {
                names.extend(variables.keys().cloned());
            }
            for value in fields.values() {
                collect_variables(value, names);
            }
        }
        Value::Array(values) => {
            for value in values {
                collect_variables(value, names);
            }
        }
        Value::String(text) => {
            for tail in text.split("${").skip(1) {
                if let Some((name, _)) = tail.split_once('}') {
                    if !name.is_empty()
                        && name
                            .chars()
                            .all(|c| c.is_alphanumeric() || "_.-".contains(c))
                    {
                        names.insert(name.to_owned());
                    }
                }
            }
        }
        _ => {}
    }
}

fn inline_script(script: &Value) -> Result<&str, String> {
    script.get("inline").and_then(Value::as_str).ok_or_else(|| {
        "External script file needs manual conversion to a TypeScript import".to_string()
    })
}
fn quote(s: &str) -> String {
    serde_json::to_string(s).unwrap()
}
fn data(v: &Value) -> Result<String, String> {
    match v {
        Value::String(s) if s.contains("${") => {
            let mut parts = Vec::new();
            let mut rest = s.as_str();
            while let Some((before, tail)) = rest.split_once("${") {
                if !before.is_empty() {
                    parts.push(quote(before));
                }
                let (key, after) = tail.split_once('}').ok_or("Unclosed variable template")?;
                if key.is_empty()
                    || !key
                        .chars()
                        .all(|c| c.is_alphanumeric() || "_.-".contains(c))
                {
                    return Err(format!("Template ${{{key}}} needs manual conversion"));
                }
                parts.push(format!("String(vu.state[{}] ?? \"\")", quote(key)));
                rest = after;
            }
            if !rest.is_empty() {
                parts.push(quote(rest));
            }
            Ok(parts.join(" + "))
        }
        Value::Array(a) => Ok(format!(
            "[{}]",
            a.iter()
                .map(data)
                .collect::<Result<Vec<_>, _>>()?
                .join(", ")
        )),
        Value::Object(m) => Ok(format!(
            "{{ {} }}",
            m.iter()
                .map(|(k, v)| Ok(format!("{}: {}", quote(k), data(v)?)))
                .collect::<Result<Vec<_>, String>>()?
                .join(", ")
        )),
        _ => Ok(v.to_string()),
    }
}
fn line(out: &mut String, indent: usize, s: &str) {
    out.push_str(&"    ".repeat(indent));
    out.push_str(s);
    out.push('\n');
}
fn steps_to_ts(
    steps: &Value,
    out: &mut String,
    indent: usize,
    headers: Option<&Map<String, Value>>,
    shared: &Value,
    depth: usize,
) -> Result<(), String> {
    if depth > 32 {
        return Err("Recursive shared transaction exceeds conversion depth".into());
    }
    for step in steps.as_array().ok_or("Expected steps array")? {
        let map = step.as_object().ok_or("Invalid step")?;
        if map.get("enabled") == Some(&Value::Bool(false)) {
            return Err("Disabled steps need manual TypeScript conversion".into());
        }
        let (kind, value) = map
            .iter()
            .find(|(k, _)| k.as_str() != "enabled")
            .ok_or("Empty step")?;
        match kind.as_str() {
            "request" => {
                let mut req = value.as_object().cloned().ok_or("Invalid request")?;
                let before = req.remove("before").unwrap_or(Value::Array(vec![]));
                let after = req.remove("after").unwrap_or(Value::Array(vec![]));
                let mut after_code = String::new();
                for hook in before.as_array().ok_or("Invalid before hooks")? {
                    let code = inline_script(&hook["script"])?;
                    if code.contains("request") {
                        return Err(
                            "A before hook using the mutable request needs manual conversion"
                                .into(),
                        );
                    }
                    line(out, indent, "{");
                    line(out, indent + 1, VARS);
                    line(out, indent + 1, code);
                    line(out, indent, "}");
                }
                for hook in after.as_array().ok_or("Invalid after hooks")? {
                    let code = inline_script(&hook["script"])?;
                    if regex::Regex::new(r"response\s*\.\s*ok\s*=\s*true")
                        .unwrap()
                        .is_match(code)
                    {
                        return Err(
                            "After script forces success; sample.fail cannot clear native failures"
                                .into(),
                        );
                    }
                    after_code.push_str(code);
                    after_code.push('\n');
                }
                if !after_code.is_empty() {
                    req.insert("response".into(), Value::String("keep".into()));
                }
                for key in ["auth", "hosts", "proxy", "sourceAddress", "encoding"] {
                    if req.contains_key(key) {
                        return Err(format!(
                            "Request option {key} requires manual TypeScript conversion"
                        ));
                    }
                }
                let method = req.remove("method").unwrap_or(Value::String("GET".into()));
                let url = req
                    .remove("url")
                    .or_else(|| req.remove("path"))
                    .ok_or("Request has no URL/path")?;
                if let Some(assertions) = req.remove("assert") {
                    req.insert("check".into(), assertions);
                }
                let mut merged = Map::new();
                if let Some(sets) = req.remove("useHeaders") {
                    for set in sets.as_array().ok_or("Invalid useHeaders")? {
                        let key = set.as_str().ok_or("Invalid header set")?;
                        let set = headers
                            .and_then(|m| m.get(key))
                            .and_then(Value::as_object)
                            .ok_or_else(|| format!("Unknown header set {key}"))?;
                        merged.extend(set.clone());
                    }
                }
                if let Some(Value::Object(own)) = req.remove("headers") {
                    merged.extend(own);
                }
                if !merged.is_empty() {
                    req.insert("headers".into(), Value::Object(merged));
                }
                let extracts: Vec<String> = req
                    .get("extract")
                    .and_then(Value::as_object)
                    .map(|m| m.keys().cloned().collect())
                    .unwrap_or_default();
                let mut options = data(&Value::Object(req))?;
                if !after_code.is_empty() {
                    options.pop();
                    options.push_str(", after(received, sample) {\n");
                    options.push_str(VARS);
                    options.push_str(
                        "\nlet failed = false, message = \"After script marked request failed\";\n",
                    );
                    options.push_str("const response: any = new Proxy({}, {get(_, key) { const target = received; if (key === 'body') return target.text(); if (key === 'time') return target.duration; if (key === 'ok') return !failed && target.ok; if (key === 'message') return failed ? message : ''; if (key === 'headers') return new Proxy({}, {get(_, name) { return target.header(String(name)); }}); const value = Reflect.get(target, key); return typeof value === 'function' ? value.bind(target) : value; }, set(_, key, value) { if (key === 'ok') { if (value !== false) throw new Error('Success overrides require manual conversion'); failed = true; return true; } if (key === 'message') { message = String(value); return true; } throw new Error('Unsupported response mutation'); }});\n");
                    options.push_str("try {\n");
                    options.push_str(&after_code);
                    options.push_str("} finally { if (failed) sample.fail(message); }\n} }");
                }
                let expression = format!(
                    "vu.request({}, {}, {})",
                    data(&method)?,
                    data(&url)?,
                    options
                );
                if extracts.is_empty() {
                    line(out, indent, &format!("await {expression};"));
                } else {
                    line(out, indent, "{");
                    line(
                        out,
                        indent + 1,
                        &format!("const response = await {expression};"),
                    );
                    for key in extracts {
                        line(
                            out,
                            indent + 1,
                            &format!(
                                "vu.state[{}] = response.extracted[{}];",
                                quote(&key),
                                quote(&key)
                            ),
                        );
                    }
                    line(out, indent, "}");
                }
            }
            "think" => {
                line(out, indent, &format!("await vu.sleep({});", data(value)?));
            }
            "transaction" => {
                if value.get("delay").is_some() || value.get("pacing").is_some() {
                    return Err("Transaction delay/pacing needs manual conversion".into());
                }
                line(
                    out,
                    indent,
                    &format!(
                        "await vu.transaction({}, async () => {{",
                        data(&value["name"])?
                    ),
                );
                steps_to_ts(&value["steps"], out, indent + 1, headers, shared, depth)?;
                line(out, indent, "});");
            }
            "parallel" => {
                line(out, indent, "await vu.parallel([");
                for child in value["steps"].as_array().ok_or("Invalid parallel steps")? {
                    line(out, indent + 1, "async () => {");
                    steps_to_ts(
                        &Value::Array(vec![child.clone()]),
                        out,
                        indent + 2,
                        headers,
                        shared,
                        depth,
                    )?;
                    line(out, indent + 1, "},");
                }
                let limit = value
                    .get("maxConcurrency")
                    .cloned()
                    .unwrap_or(Value::from(100));
                line(
                    out,
                    indent,
                    &format!("], {{ concurrency: {} }});", data(&limit)?),
                );
            }
            "set" => {
                for (key, v) in value.as_object().ok_or("Invalid set")? {
                    line(
                        out,
                        indent,
                        &format!("vu.state[{}] = {};", quote(key), data(v)?),
                    );
                }
            }
            "script" => {
                line(out, indent, "{");
                line(out, indent + 1, VARS);
                line(out, indent + 1, inline_script(value)?);
                line(out, indent, "}");
            }
            "repeat" => {
                line(
                    out,
                    indent,
                    &format!(
                        "for (let repeatIndex = 0; repeatIndex < Number({}); repeatIndex++) {{",
                        data(&value["count"])?
                    ),
                );
                if let Some(index) = value.get("index") {
                    line(
                        out,
                        indent + 1,
                        &format!("vu.state[{}] = repeatIndex;", data(index)?),
                    );
                }
                steps_to_ts(&value["steps"], out, indent + 1, headers, shared, depth)?;
                line(out, indent, "}");
            }
            "if" => {
                let condition = value["condition"].as_str().ok_or("Invalid if condition")?;
                line(out, indent, "{");
                line(out, indent + 1, VARS);
                line(out, indent + 1, &format!("if ({condition}) {{"));
                steps_to_ts(&value["then"], out, indent + 2, headers, shared, depth)?;
                if let Some(otherwise) = value.get("else") {
                    line(out, indent + 1, "} else {");
                    steps_to_ts(otherwise, out, indent + 2, headers, shared, depth)?;
                }
                line(out, indent + 1, "}");
                line(out, indent, "}");
            }
            "group" => {
                line(
                    out,
                    indent,
                    &format!(
                        "// {}",
                        value["name"]
                            .as_str()
                            .unwrap_or("Group")
                            .replace(['\n', '\r'], " ")
                    ),
                );
                steps_to_ts(&value["steps"], out, indent, headers, shared, depth)?;
            }
            "call" => {
                let key = value.as_str().ok_or("Invalid shared call")?;
                let fragment = shared
                    .get(key)
                    .ok_or_else(|| format!("Unknown shared transaction {key}"))?;
                steps_to_ts(&fragment["steps"], out, indent, headers, shared, depth + 1)?;
            }
            _ => {
                return Err(format!(
                    "Step `{kind}` needs manual TypeScript conversion; nothing was written"
                ));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn emits_recording_ids_parallel_and_native_checks() {
        let source = "version: 3\nname: Recorded\nflows:\n  browse:\n    name: Browse\n    steps:\n      - parallel:\n          maxConcurrency: 2\n          steps:\n            - request: {path: /one, rec: a123, assert: [{status: 200}]}\n            - request: {path: /two}\n";
        let output = from_yaml(source).unwrap();
        assert!(output.contains("vu.parallel"));
        assert!(output.contains("\"rec\": \"a123\""));
        assert!(output.contains("\"check\""));
        assert!(output.contains("concurrency: 2"));
    }
    #[test]
    fn rejects_after_scripts_instead_of_silently_changing_verdict() {
        let source = "version: 3\nname: X\nflows:\n  x:\n    steps:\n      - request:\n          path: /\n          after: [{code: 'response.ok = true;'}]\n";
        assert!(from_yaml(source).is_err());
    }
}
