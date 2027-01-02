//! Static checks: everything that can be found wrong with a plan without running it.

use crate::diag::Severity;
use crate::load::Loaded;
use crate::model::*;
use crate::template;
use std::collections::BTreeSet;

mod data;
mod http;
mod workload;

struct Checker<'a> {
    loaded: &'a mut Loaded,
    plan: &'a Plan,
    /// Variables a profile or its data files set.
    defined: BTreeSet<String>,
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
    for (index, rule) in plan.sampler_name_rewrites.iter().enumerate() {
        if let Err(message) = rule.compile() {
            c.error(
                0,
                &at(&[], &["samplerNameRewrites", &index.to_string()]),
                "sampler-name-rewrite",
                message,
            );
        }
    }
    c.settings();
    c.profiles();
    for (id, flow) in &plan.flows {
        c.script(0, &at(&[], &["flows", id, "script"]), &flow.script);
    }
    c.flow_profiles();
    c.browser_network();
    c.tests();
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

    /// Checks `${...}` syntax and the functions the text calls.
    fn text(&mut self, file: usize, path: &[String], text: &str) {
        if let Err(message) = template::variables(text) {
            self.error(file, path, "template", message);
        }
        for name in template::assigned(text) {
            self.define(file, path, &name);
        }
        for message in template::call_problems(text) {
            self.error(file, path, "function", message);
        }
    }

    fn folder(&mut self, path: &[String], folder: Option<&str>) {
        if folder.is_some_and(|folder| !crate::folder::is_valid(folder)) {
            self.error(
                0,
                path,
                "folder",
                "`folder` needs a name with a letter or digit, and one between every `/`",
            );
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

    /// A flow's script: inline, or a file of the project.
    fn script(&mut self, file: usize, here: &[String], script: &ScriptRef) {
        match (&script.file, &script.inline) {
            (Some(_), Some(_)) => self.error(
                file,
                here,
                "script-source",
                "give `file` or `inline`, not both",
            ),
            (None, None) => self.error(
                file,
                here,
                "script-source",
                "a script needs `file` or `inline`",
            ),
            (Some(path), None) => {
                self.file_exists(file, &at(here, &["file"]), path, "script file");
            }
            (None, Some(code)) => {
                if code.trim().is_empty() {
                    self.warning(
                        file,
                        &at(here, &["inline"]),
                        "empty-script",
                        "the script is empty",
                    );
                }
            }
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
            self.folder(
                &at(&[], &["profiles", name, "folder"]),
                profile.folder.as_deref(),
            );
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
}
