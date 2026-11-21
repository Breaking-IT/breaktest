//! Static checks: everything that can be found wrong with a plan without running it.

use crate::diag::Severity;
use crate::duration::parse_rate;
use crate::load::Loaded;
use crate::model::*;
use crate::template;
use std::collections::BTreeSet;

mod assert;
mod data;
mod extract;
mod flow;
mod flow_graph;
mod http;
mod request;
mod retry;
mod workload;

struct Checker<'a> {
    loaded: &'a mut Loaded,
    plan: &'a Plan,
    /// Variables some step, profile or data file sets.
    defined: BTreeSet<String>,
    /// Variables referred to, with where.
    used: Vec<(usize, Vec<String>, String)>,
    /// Scripts can set any variable, so unknown names are not reported once one exists.
    has_script: bool,
    /// Prefixes of variables written at run time (`ids_` for `ids_1`, `ids_2`, …).
    dynamic_prefixes: Vec<String>,
    /// Why a `path` has no base URL in the steps being checked; `None` when it has one.
    no_base_url: Option<String>,
    /// Whether the profiles have been read: what is defined after that is set at run time.
    profiles_read: bool,
    /// Variables a step, extractor, data file or template sets while the test runs.
    runtime_defined: BTreeSet<String>,
    /// Pauses written as templates (`think`, a transaction's `delay` and `pacing`), checked
    /// against the profiles once every step is read: `[min, max]`, or one value twice.
    pauses: Vec<(usize, Vec<String>, [String; 2])>,
    /// Where each request `id` was first seen, for the warning on a second request with it.
    ids: std::collections::BTreeMap<String, String>,
}

fn at(base: &[String], more: &[&str]) -> Vec<String> {
    base.iter()
        .cloned()
        .chain(more.iter().map(|s| (*s).to_owned()))
        .collect()
}

pub fn validate(loaded: &mut Loaded) {
    let Some(plan) = loaded.plan.clone() else {
        return;
    };
    let mut c = Checker {
        loaded,
        plan: &plan,
        defined: BTreeSet::new(),
        used: Vec::new(),
        has_script: false,
        dynamic_prefixes: Vec::new(),
        no_base_url: None,
        profiles_read: false,
        runtime_defined: BTreeSet::new(),
        pauses: Vec::new(),
        ids: Default::default(),
    };

    if plan.version != 3 {
        c.error(0, &at(&[], &["version"]), "unsupported-version", format!("the resolved plan data has version 3; found version {}. Plans are TypeScript projects now: pack the project again with this engine (see docs/TYPESCRIPT.md)", plan.version));
    }
    if plan.flows.is_empty() {
        c.error(
            0,
            &at(&[], &["flows"]),
            "no-flows",
            "a plan needs at least one flow",
        );
    }
    c.settings();
    c.profiles();
    c.profiles_read = true;
    // A `path` needs a base URL from the flow itself or from every profile that can run it.
    let without: Vec<&String> = plan
        .profiles
        .iter()
        .filter(|(_, p)| p.http.base_url.is_none())
        .map(|(name, _)| name)
        .collect();
    let from_profiles = if plan.profiles.is_empty() {
        Some("`path` needs `http.baseUrl` on a profile, and the plan has no profile; add one, or give a full `url`".to_owned())
    } else if !without.is_empty() {
        let names = without
            .iter()
            .map(|n| format!("`{n}`"))
            .collect::<Vec<_>>()
            .join(", ");
        Some(if without.len() == 1 {
            format!(
                "`path` needs `http.baseUrl`, and profile {names} sets none; set it there, or give a full `url`"
            )
        } else {
            format!(
                "`path` needs `http.baseUrl`, and profiles {names} set none; set it there, or give a full `url`"
            )
        })
    } else {
        None
    };
    let overridden = |flow: &Flow| {
        flow.overrides
            .as_ref()
            .is_some_and(|o| o.http.base_url.is_some())
    };
    for (id, flow) in &plan.flows {
        c.no_base_url = if overridden(flow) {
            None
        } else {
            from_profiles.clone()
        };
        let base = at(&[], &["flows", id, "steps"]);
        if flow.steps.is_empty() {
            c.warning(0, &base, "empty-steps", format!("flow `{id}` has no steps"));
        }
        c.steps(0, &base, &flow.steps);
        c.steps(0, &at(&[], &["flows", id, "setup"]), &flow.setup);
        c.steps(0, &at(&[], &["flows", id, "teardown"]), &flow.teardown);
    }
    // Shared steps run inside any flow: only a plan where no flow could give a base URL is wrong.
    c.no_base_url = if plan.flows.values().any(overridden)
        || plan.profiles.values().any(|p| p.http.base_url.is_some())
    {
        None
    } else {
        from_profiles.clone()
    };
    for (id, fragment) in &plan.shared.transactions {
        c.steps(
            0,
            &at(&[], &["shared", "transactions", id, "steps"]),
            &fragment.steps,
        );
    }
    c.flow_graph();
    c.end_if_failed_graph();
    c.flow_profiles();
    c.tests();
    c.pause_variables();
    c.unknown_variables();
}

impl Checker<'_> {
    fn error(
        &mut self,
        file: usize,
        path: &[String],
        code: &'static str,
        message: impl Into<String>,
    ) {
        self.loaded
            .report(Severity::Error, code, file, path, message);
    }

    fn warning(
        &mut self,
        file: usize,
        path: &[String],
        code: &'static str,
        message: impl Into<String>,
    ) {
        self.loaded
            .report(Severity::Warning, code, file, path, message);
    }

    /// Checks `${...}` syntax and remembers which variables the text uses.
    fn text(&mut self, file: usize, path: &[String], text: &str) {
        match template::variables(text) {
            Ok(names) => self
                .used
                .extend(names.into_iter().map(|name| (file, path.to_vec(), name))),
            Err(message) => self.error(file, path, "template", message),
        }
        for name in template::assigned(text) {
            self.define(file, path, &name);
        }
        for message in template::call_problems(text) {
            self.error(file, path, "function", message);
        }
    }

    fn scalar(&mut self, file: usize, path: &[String], value: &Scalar) {
        if let Scalar::Text(text) = value {
            self.text(file, path, text);
        }
    }

    fn define(&mut self, file: usize, path: &[String], name: &str) {
        if template::is_name(name) {
            self.defined.insert(name.to_owned());
            if self.profiles_read {
                self.runtime_defined.insert(name.to_owned());
            }
        } else {
            self.error(file, path, "variable-name", format!("`{name}` is not a variable name; names use letters, digits and `_`, inside the name also `-` and `.`, and start with a letter or `_`"));
        }
    }

    fn file_exists(
        &mut self,
        file: usize,
        path: &[String],
        relative: &str,
        what: &'static str,
    ) -> Option<std::path::PathBuf> {
        self.loaded.references.push(crate::load::FileRef {
            file,
            path: path.to_vec(),
            relative: relative.to_owned(),
            what,
        });
        if relative.contains("${") {
            self.text(file, path, relative);
            return None;
        }
        let target = self.loaded.dir_of(file).join(relative);
        if crate::archive::is_file(&target) {
            Some(target)
        } else {
            self.error(
                file,
                path,
                "missing-file",
                format!(
                    "{what} `{relative}` does not exist (looked for {})",
                    target.display()
                ),
            );
            None
        }
    }

    fn profiles(&mut self) {
        let plan = self.plan;
        let defaults: Vec<&String> = plan
            .profiles
            .iter()
            .filter(|(_, p)| p.default)
            .map(|(name, _)| name)
            .collect();
        if defaults.len() > 1 {
            let names = defaults
                .iter()
                .map(|n| format!("`{n}`"))
                .collect::<Vec<_>>()
                .join(", ");
            self.error(
                0,
                &at(&[], &["profiles", defaults[1], "default"]),
                "several-default-profiles",
                format!("only one profile can be the default; {names} all are"),
            );
        }
        // What each profile sets, through its variables and its files.
        let mut sets = Vec::new();
        for (name, profile) in &plan.profiles {
            let others = std::mem::take(&mut self.defined);
            for (i, asset) in profile.assets.iter().enumerate() {
                self.file_exists(
                    0,
                    &at(&[], &["profiles", name, "assets", &i.to_string()]),
                    asset,
                    "profile asset",
                );
            }
            for (i, entry) in profile.files.iter().enumerate() {
                let here = at(&[], &["profiles", name, "files", &i.to_string()]);
                self.profile_file(&here, entry);
            }
            for variable in profile.variables.keys() {
                self.define(
                    0,
                    &at(&[], &["profiles", name, "variables", variable]),
                    variable,
                );
            }
            let own = std::mem::replace(&mut self.defined, others);
            self.defined.extend(own.iter().cloned());
            sets.push(own);
        }
        let all: BTreeSet<&String> = sets.iter().flatten().collect();
        for (name, own) in plan.profiles.keys().zip(&sets) {
            let missing: Vec<String> = all
                .iter()
                .filter(|v| !own.contains(**v))
                .map(|v| format!("`{v}`"))
                .collect();
            if !missing.is_empty() {
                self.warning(
                    0,
                    &at(&[], &["profiles", name]),
                    "profile-missing-variable",
                    format!(
                        "profile `{name}` does not set {}, which other profiles do",
                        missing.join(", ")
                    ),
                );
            }
        }
    }

    /// A file of a profile: a value file defines the variables it holds, a CSV file its columns.
    fn profile_file(&mut self, here: &[String], entry: &ProfileFile) {
        if let ProfileFile::Records(source) = entry {
            let at = at(here, &["records"]);
            if let Some(path) = self.file_exists(0, &at, &source.records, "test data") {
                match crate::values::records(&path) {
                    Ok((names, _)) => {
                        for key in names {
                            self.define(0, &at, &key);
                        }
                    }
                    Err(reason) => self.error(0, &at, "profile-file", reason),
                }
            }
            return;
        }
        if let Some(csv) = entry.csv() {
            let file_at = if matches!(entry, ProfileFile::Csv(_)) {
                at(here, &["file"])
            } else {
                here.to_vec()
            };
            return self.csv_at(0, here, &file_at, &csv);
        }
        let relative = entry.path();
        if let Some(message) = crate::values::unsupported(relative) {
            return self.error(0, here, "profile-file", message);
        }
        if let Some(path) = self.file_exists(0, here, relative, "profile file") {
            match crate::values::read(&path) {
                Ok(values) => {
                    for (variable, _) in values {
                        self.define(0, here, &variable);
                    }
                }
                Err(reason) => self.error(
                    0,
                    here,
                    "profile-file",
                    format!("profile file `{relative}` {reason}"),
                ),
            }
        }
    }

    fn json(&mut self, file: usize, path: &[String], value: &serde_json::Value) {
        match value {
            serde_json::Value::String(text) => self.text(file, path, text),
            serde_json::Value::Array(items) => {
                for (i, item) in items.iter().enumerate() {
                    self.json(file, &at(path, &[&i.to_string()]), item);
                }
            }
            serde_json::Value::Object(map) => {
                for (key, item) in map {
                    self.json(file, &at(path, &[key]), item);
                }
            }
            _ => {}
        }
    }

    fn regex(&mut self, file: usize, path: &[String], pattern: &str) {
        self.text(file, path, pattern);
        if !pattern.contains("${")
            && let Err(reason) = crate::pattern::Pattern::new(pattern)
        {
            self.error(
                file,
                path,
                "regex",
                format!("not a valid regular expression: {reason}"),
            );
        }
    }

    /// A pause that is exactly one `${name}` gets its value from the profile: each profile
    /// that sets the variable in its `variables` must give a duration, and a range a `min`
    /// that is not above its `max`. Variables something sets while the test runs (a `set`
    /// step, an extractor, a CSV file, a script) are not known before it runs.
    fn pause_variables(&mut self) {
        let pauses = std::mem::take(&mut self.pauses);
        if self.has_script {
            return;
        }
        let single = |value: &str| -> Option<String> {
            let name = value.trim().strip_prefix("${")?.strip_suffix('}')?;
            template::is_name(name).then(|| name.to_owned())
        };
        let plan = self.plan;
        let runtime = std::mem::take(&mut self.runtime_defined);
        for (file, path, [min, max]) in pauses {
            let range = min != max;
            for (profile_name, profile) in &plan.profiles {
                // What the value is in this profile: `None` when it cannot be known here.
                let resolve = |value: &str| -> Option<(String, Option<String>)> {
                    match single(value) {
                        Some(name) => {
                            if runtime.contains(&name) {
                                return None;
                            }
                            let text = profile.variables.get(&name)?.as_text();
                            (!text.contains("${")).then_some((text, Some(name)))
                        }
                        None => (!value.contains("${")).then(|| (value.to_owned(), None)),
                    }
                };
                let values = if range { vec![&min, &max] } else { vec![&min] };
                let mut parsed = Vec::new();
                for value in values {
                    let Some((text, name)) = resolve(value) else {
                        parsed.push(None);
                        continue;
                    };
                    match crate::duration::parse(&text) {
                        Ok(duration) => parsed.push(Some((duration, text, name))),
                        Err(error) => {
                            parsed.push(None);
                            // A literal is reported where it is written; only variables here.
                            let Some(name) = name else { continue };
                            let trimmed = text.trim();
                            let reason = if !trimmed.is_empty()
                                && crate::duration::parse(&format!("{trimmed}s")).is_ok()
                            {
                                format!("a duration needs a unit, e.g. {trimmed}s")
                            } else {
                                error
                            };
                            self.error(file, &path, "think-duration", format!("pause `${{{name}}}` is `{text}` in profile `{profile_name}`: {reason}"));
                        }
                    }
                }
                if let [
                    Some((low, low_text, low_name)),
                    Some((high, high_text, high_name)),
                ] = parsed.as_slice()
                    && low > high
                {
                    let show = |text: &str, name: &Option<String>| match name {
                        Some(name) => format!("`${{{name}}}` (`{text}`)"),
                        None => format!("`{text}`"),
                    };
                    let message = format!(
                        "in profile `{profile_name}` the pause's `min` {} is larger than its `max` {}",
                        show(low_text, low_name),
                        show(high_text, high_name)
                    );
                    self.error(file, &path, "out-of-range", message);
                }
            }
        }
        self.runtime_defined = runtime;
    }

    fn unknown_variables(&mut self) {
        if self.has_script {
            return;
        }
        let used = std::mem::take(&mut self.used);
        for (file, path, name) in used {
            if !self.defined.contains(&name)
                && !self
                    .dynamic_prefixes
                    .iter()
                    .any(|p| name.starts_with(p.as_str()))
            {
                self.warning(file, &path, "unknown-variable", format!("variable `{name}` is never set: no profile, extractor, CSV file or `set` step defines it"));
            }
        }
    }
}
