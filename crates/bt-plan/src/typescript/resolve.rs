//! The evaluated configuration as a validated native plan.
use super::{Project, diagnostic};
use crate::{Diagnostic, load::Loaded, ts_syntax::quote as q};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;

impl Project {
    /// Materialize a validated native plan from evaluated JSON; functions stay in bundled JS.
    pub fn resolve(&self, evaluated: &str) -> Result<Loaded, Vec<Diagnostic>> {
        let mut loaded = self.resolve_inner(evaluated).map_err(|message| {
            let (path, detail) = message.split_once(" :: ").unwrap_or(("", &message));
            let mut d = diagnostic(&self.root.join(&self.entry), "ts-config", detail);
            d.path = path.to_owned();
            self.locate(&mut d);
            vec![d]
        })?;
        for d in &mut loaded.diagnostics {
            self.locate(d);
        }
        if loaded.has_errors() {
            return Err(loaded.diagnostics);
        }
        Ok(loaded)
    }
    fn resolve_inner(&self, evaluated: &str) -> Result<Loaded, String> {
        let mut value: Value = serde_json::from_str(evaluated)
            .map_err(|e| format!("configuration must return JSON: {e}"))?;
        let secret_references: Vec<String> = serde_json::from_value(
            value
                .get("__btSecretReferences")
                .cloned()
                .unwrap_or(json!([])),
        )
        .map_err(|e| format!("invalid secret references: {e}"))?;
        let inputs = if value.get("__btProject").is_some() {
            let inputs = value.get("__btInputs").cloned().unwrap_or(json!({}));
            let _: BTreeMap<String, String> = serde_json::from_value(inputs.clone())
                .map_err(|e| format!("invalid explicit configuration inputs: {e}"))?;
            value = value.get("__btProject").cloned().unwrap();
            inputs
        } else {
            json!({})
        };
        let object = value
            .as_object_mut()
            .ok_or("configuration must be an object")?;
        let required_secrets: Vec<String> =
            serde_json::from_value(object.remove("secrets").unwrap_or(json!([])))
                .map_err(|e| format!("secrets must contain binding names: {e}"))?;
        for name in &required_secrets {
            if name.is_empty()
                || !name.bytes().enumerate().all(|(i, c)| {
                    c == b'_' || c.is_ascii_alphabetic() || (i > 0 && c.is_ascii_digit())
                })
            {
                return Err(format!("invalid secret binding name: {name}"));
            }
        }
        for name in secret_references {
            if !required_secrets.contains(&name) {
                return Err(format!(
                    "secret({name:?}) must be declared in project.secrets"
                ));
            }
        }
        let assets = object.remove("assets").unwrap_or(json!([]));
        let assets: Vec<String> = serde_json::from_value(assets)
            .map_err(|e| format!("assets must be a list of project-relative paths: {e}"))?;
        for asset in &assets {
            let path = crate::load::normalise(&self.root.join(asset));
            if !path.starts_with(&self.root) || Path::new(asset).is_absolute() {
                return Err(format!("asset {asset} must stay within the project folder"));
            }
            let real = path
                .canonicalize()
                .map_err(|e| format!("cannot read asset {asset}: {e}"))?;
            if !real.is_file()
                || !real.starts_with(self.root.canonicalize().map_err(|e| e.to_string())?)
            {
                return Err(format!("asset {asset} is not a project file"));
            }
        }
        object.entry("version").or_insert(json!(3));
        object.entry("name").or_insert(json!(self.entry));
        object.entry("profiles").or_insert(json!({}));
        object.entry("tests").or_insert(json!({}));
        share_profile(object)?;
        let mut definitions: BTreeMap<String, Value> = BTreeMap::new();
        if let Some(flows) = object.remove("flows") {
            for (id, flow) in flows.as_object().ok_or("flows must be an object")? {
                definitions.insert(id.clone(), flow.clone());
            }
        }
        // Replace imported function descriptors with stable IDs in tests.
        if let Some(tests) = object.get_mut("tests").and_then(Value::as_object_mut) {
            for (id, test) in tests.iter_mut() {
                if let Some(rules) = test.get_mut("thresholds").and_then(Value::as_array_mut) {
                    for (index, rule) in rules.iter_mut().enumerate() {
                        if let Some(fields) = rule.as_object_mut() {
                            for (key, op) in [
                                ("lt", "<"),
                                ("lte", "<="),
                                ("gt", ">"),
                                ("gte", ">="),
                                ("eq", "=="),
                                ("neq", "!="),
                            ] {
                                if let Some(limit) = fields.remove(key) {
                                    if fields.contains_key("condition")
                                        || fields.contains_key("limit")
                                    {
                                        return Err(format!(
                                            "tests.{id}.thresholds[{index}]: specify exactly one comparison"
                                        ));
                                    }
                                    fields.insert("condition".into(), json!(op));
                                    fields.insert("limit".into(), limit);
                                }
                            }
                        }
                    }
                }
                for key in ["setup", "teardown"] {
                    if let Some(flows) = test.get_mut(key).and_then(Value::as_array_mut) {
                        for flow in flows {
                            lower_ref(flow, &mut definitions)?;
                        }
                    }
                }
                if let Some(flows) = test.get_mut("flows").and_then(Value::as_array_mut) {
                    for workload in flows {
                        if let Some(flow) = workload.get_mut("flow") {
                            lower_ref(flow, &mut definitions)?;
                        }
                    }
                }
            }
        }
        let mut flows = serde_json::Map::new();
        let mut flow_sources = BTreeMap::new();
        for (id, definition) in definitions {
            let reference = definition
                .get("__btFlow")
                .ok_or_else(|| format!("flow {id} must be imported from a flow module"))?;
            let module = reference
                .get("module")
                .and_then(Value::as_str)
                .ok_or("flow module missing")?;
            let export = reference
                .get("exportName")
                .and_then(Value::as_str)
                .ok_or("flow export missing")?;
            if !self.files.iter().any(|f| f.path == module) {
                return Err(format!("flow module {module} is not in the project"));
            }
            let script = format!(
                "\"use flow\";\nconst __btProvidedInputs = Object.freeze({});\n{}\nconst __btSelected = __btModules.require({})[{}];\nfunction main(vu) {{ return __btSelected(vu); }}\nmain.__options = __btSelected.__options;\n{}",
                inputs,
                self.cached_bundle(&inputs),
                q(module),
                q(export),
                // Two lines come before the bundle; an error names its source line by them.
                super::lines::comment(2, &self.lines)
            );
            let options = definition.get("options").cloned().unwrap_or(json!({}));
            let mut flow = json!({"name":options.get("name").and_then(Value::as_str).unwrap_or(&id),"script":{"inline":script}});
            if let Some(policy) = options.get("onError").and_then(Value::as_str) {
                if !["continue", "stop", "stopUser", "stopTest"].contains(&policy) {
                    return Err(format!("unsupported onError {policy}"));
                }
                flow["onError"] = json!(policy);
            }
            for key in ["profile", "overrides", "newUserEachIteration", "browser"] {
                if let Some(value) = options.get(key) {
                    flow[key] = value.clone();
                }
            }
            // Written in the options, `browser` stands; else the code decides.
            if options.get("browser").is_none() && self.uses_browser(module) {
                flow["browser"] = json!(true);
            }
            flow_sources.insert(format!("{module}#{export}"), id.clone());
            flows.insert(id, flow);
        }
        object.insert("flows".into(), Value::Object(flows));
        let plan: crate::model::Plan = serde_path_to_error::deserialize(value).map_err(|e| {
            format!(
                "{} :: invalid resolved configuration: {}",
                e.path(),
                e.inner()
            )
        })?;
        let mut loaded = Loaded::empty_for(&self.root.join(&self.entry));
        loaded.plan = Some(plan);
        loaded.flow_sources = flow_sources;
        loaded.root = Some(self.root.clone());
        // Keep entry first: relative resources and diagnostics use files[0].
        loaded.files.extend(self.imported_files());
        loaded.required_secrets = required_secrets;
        crate::validate::validate(&mut loaded);
        for asset in assets {
            loaded.references.push(crate::load::FileRef {
                file: 0,
                path: vec!["assets".into()],
                relative: asset,
                what: "TypeScript asset",
            });
        }
        Ok(loaded)
    }
}

/// The sections of a profile that merge setting by setting with the shared profile's.
const SECTIONS: [&str; 4] = ["http", "browser", "headers", "variables"];

/// Puts `sharedProfile` under every profile: in `http`, `browser`, `headers` and `variables` a
/// profile's own setting wins over the shared one of that name (header names in any case);
/// anything else it sets (`files`, `assets`, `cookies`) replaces the shared value whole.
fn share_profile(object: &mut serde_json::Map<String, Value>) -> Result<(), String> {
    let Some(shared) = object.remove("sharedProfile") else {
        return Ok(());
    };
    let Value::Object(shared) = shared else {
        return Err("sharedProfile :: sharedProfile must be an object".into());
    };
    if shared.contains_key("default") {
        return Err("sharedProfile.default :: the shared profile is part of every profile; mark one of the profiles `default: true` instead".into());
    }
    let profiles = object
        .get_mut("profiles")
        .and_then(Value::as_object_mut)
        .ok_or("profiles :: profiles must be an object")?;
    if profiles.is_empty() {
        return Err("sharedProfile :: the shared profile is part of every profile, and there are none: add one under `profiles`, for example `local: { default: true }`".into());
    }
    for (name, profile) in profiles.iter_mut() {
        let Value::Object(own) = profile else {
            return Err(format!("profiles.{name} :: a profile must be an object"));
        };
        let mut merged = shared.clone();
        for (key, value) in std::mem::take(own) {
            match (merged.get_mut(&key), value) {
                (Some(Value::Object(base)), Value::Object(settings))
                    if SECTIONS.contains(&key.as_str()) =>
                {
                    for (setting, value) in settings {
                        if key == "headers" {
                            base.retain(|header, _| !header.eq_ignore_ascii_case(&setting));
                        }
                        base.insert(setting, value);
                    }
                }
                (_, value) => {
                    merged.insert(key, value);
                }
            }
        }
        *own = merged;
    }
    Ok(())
}

fn lower_ref(value: &mut Value, definitions: &mut BTreeMap<String, Value>) -> Result<(), String> {
    if value.is_string() {
        return Ok(());
    }
    let reference = value
        .get("__btFlow")
        .ok_or("test flow must be an imported flow")?;
    let module = reference
        .get("module")
        .and_then(Value::as_str)
        .ok_or("flow module missing")?;
    let export = reference
        .get("exportName")
        .and_then(Value::as_str)
        .ok_or("flow export missing")?;
    let id = format!("{module}#{export}");
    definitions
        .entry(id.clone())
        .or_insert_with(|| value.clone());
    *value = json!(id);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::share_profile;
    use serde_json::{Value, json};

    fn shared(config: Value) -> Result<Value, String> {
        let Value::Object(mut object) = config else {
            unreachable!()
        };
        share_profile(&mut object)?;
        Ok(object["profiles"].clone())
    }

    #[test]
    fn profiles_take_the_shared_settings_and_win_with_their_own() {
        let profiles = shared(json!({
            "sharedProfile": {
                "http": { "baseUrl": "https://acc", "responseTimeout": "30s" },
                "headers": { "Accept": "*/*", "X-Env": "acc" },
                "variables": { "campaignId": "A", "env": "acc" },
                "files": ["data/users.csv"],
                "cookies": false,
            },
            "profiles": {
                "plain": { "default": true },
                "own": {
                    "http": { "baseUrl": "https://prod" },
                    "headers": { "accept": "text/html" },
                    "variables": { "campaignId": "B" },
                    "files": [{ "file": "data/players.csv" }],
                },
            },
        }))
        .unwrap();
        assert_eq!(
            profiles["plain"],
            json!({
                "http": { "baseUrl": "https://acc", "responseTimeout": "30s" },
                "headers": { "Accept": "*/*", "X-Env": "acc" },
                "variables": { "campaignId": "A", "env": "acc" },
                "files": ["data/users.csv"],
                "cookies": false,
                "default": true,
            })
        );
        assert_eq!(
            profiles["own"]["http"],
            json!({ "baseUrl": "https://prod", "responseTimeout": "30s" })
        );
        assert_eq!(
            profiles["own"]["headers"],
            json!({ "X-Env": "acc", "accept": "text/html" })
        );
        assert_eq!(
            profiles["own"]["variables"],
            json!({ "campaignId": "B", "env": "acc" })
        );
        assert_eq!(
            profiles["own"]["files"],
            json!([{ "file": "data/players.csv" }])
        );
    }

    #[test]
    fn the_shared_profile_needs_profiles_and_no_default() {
        assert!(
            shared(json!({ "profiles": {}, "sharedProfile": {} }))
                .unwrap_err()
                .starts_with("sharedProfile :: ")
        );
        assert!(
            shared(json!({ "profiles": { "a": {} }, "sharedProfile": { "default": true } }))
                .unwrap_err()
                .starts_with("sharedProfile.default :: ")
        );
        assert_eq!(
            shared(json!({ "profiles": { "a": { "default": true } } })).unwrap(),
            json!({ "a": { "default": true } })
        );
    }
}
