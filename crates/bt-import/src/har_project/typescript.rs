//! A HAR recording added to a TypeScript project: the flow becomes the module `flows/<id>.ts`
//! (with its own header-set constants and shared functions), and `breaktest.config.ts` gets
//! `import { <name> } from "./flows/<id>";` after its last import and a test named after the
//! flow that runs it once per loop. A TypeScript plan has the flows its tests name, so the new
//! test is what puts the flow in the plan: Validate runs it, and the other tests are left as
//! they are.
//!
//! The configuration is changed as text at positions the parser gives, so its comments and
//! layout stay. Only object literals written out in `defineProject({...})` are changed; when
//! a part is computed, the import says what to add by hand instead of guessing. The default
//! profile's base URL and redirects are read the same way.

use super::{ProjectImported, Recording, record, write_all};
use oxc_allocator::Allocator;
use oxc_ast::ast::{Expression, ObjectExpression, ObjectPropertyKind, Statement};
use oxc_ast_visit::Visit;
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

pub(super) mod jmx;

/// Where a member can be added to an object literal, and the members it has.
struct Object {
    /// Just after `{`.
    open: usize,
    /// End of the last member, and of the comma after it when there is one.
    last: Option<(usize, Option<usize>)>,
    /// The indentation of the members when they are on lines of their own.
    indent: Option<String>,
    /// Keys, their values as written, and where the values start.
    members: Vec<(String, String, usize)>,
}

impl Object {
    /// Reads an object literal; one with a spread or a computed key is not known statically.
    fn read(object: &ObjectExpression, text: &str, what: &str) -> Result<Object, String> {
        let mut members = Vec::new();
        for property in &object.properties {
            let ObjectPropertyKind::ObjectProperty(property) = property else {
                return Err(format!("{what} has a spread (`...`)"));
            };
            let key = (!property.computed)
                .then(|| property.key.static_name())
                .flatten()
                .and_then(|name| name.as_js_str().as_str().map(str::to_owned));
            let key = key.ok_or_else(|| format!("{what} has a computed key"))?;
            let value = property.value.span();
            members.push((
                key,
                text[value.start as usize..value.end as usize].to_owned(),
                value.start as usize,
            ));
        }
        let open = object.span.start as usize + 1;
        let last = object.properties.last().map(|p| {
            let end = p.span().end as usize;
            let rest = &text[end..object.span.end as usize - 1];
            let comma = rest
                .trim_start()
                .starts_with(',')
                .then(|| end + rest.len() - rest.trim_start().len() + 1);
            (end, comma)
        });
        let indent = object.properties.first().and_then(|first| {
            let start = first.span().start as usize;
            text[open..start].contains('\n').then(|| {
                let line = &text[text[..start].rfind('\n').map_or(0, |i| i + 1)..start];
                line.chars().take_while(|c| c.is_whitespace()).collect()
            })
        });
        Ok(Object {
            open,
            last,
            indent,
            members,
        })
    }

    fn value(&self, key: &str) -> Option<&str> {
        self.members
            .iter()
            .find(|(k, ..)| k == key)
            .map(|(_, v, _)| v.as_str())
    }

    fn start(&self, key: &str) -> usize {
        self.members
            .iter()
            .find(|(k, ..)| k == key)
            .map_or(0, |(.., at)| *at)
    }

    /// Write new workloads on separate lines without reprinting existing tests.
    fn add_test(&self, text: &str, name: &str, flow: &str) -> (usize, String) {
        let line = text[..self.open].rsplit('\n').next().unwrap_or("");
        let base = &line[..line.len() - line.trim_start_matches([' ', '\t']).len()];
        let unit = self
            .indent
            .as_deref()
            .and_then(|i| i.strip_prefix(base))
            .filter(|u| !u.is_empty())
            .unwrap_or(if base.is_empty() { "    " } else { base });
        let indent = format!("{base}{unit}");
        let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
        let (at, comma) = match self.last {
            Some((_, Some(end))) => (end, ""),
            Some((end, None)) => (end, ","),
            None => (self.open, ""),
        };
        let mut insert = comma.to_owned();
        for (depth, value) in [
            (0, format!("{}: {{", key(name))),
            (1, "duration: \"1m\",".into()),
            (1, "flows: [".into()),
            (2, "{".into()),
            (3, format!("flow: {flow},")),
            (3, "loops: 1,".into()),
            (2, "},".into()),
            (1, "],".into()),
            (0, "},".into()),
        ] {
            insert.push_str(&format!("{nl}{indent}{}{value}", unit.repeat(depth)));
        }
        let rest = &text[at..];
        let close = rest.trim_start_matches([' ', '\t']);
        if close.starts_with('}') {
            let existing = &rest[..rest.len() - close.len()];
            insert.push_str(nl);
            insert.push_str(base.strip_suffix(existing).unwrap_or(base));
        }
        (at, insert)
    }

    /// The edit that adds `member` after the last member, in the object's layout.
    fn add(&self, member: &str) -> (usize, String) {
        match (&self.last, &self.indent) {
            (None, _) => (self.open, format!(" {member} ")),
            (Some((_, Some(comma))), Some(indent)) => (*comma, format!("\n{indent}{member},")),
            (Some((_, Some(comma))), None) => (*comma, format!(" {member},")),
            (Some((end, None)), Some(indent)) => (*end, format!(",\n{indent}{member}")),
            (Some((end, None)), None) => (*end, format!(", {member}")),
        }
    }
}

/// What the import needs to know of `breaktest.config.ts`.
struct Config {
    /// Every name bound in it: the flow's import must not take one.
    names: BTreeSet<String>,
    /// Where an import goes: after the last import, or at the start.
    imports_end: Option<usize>,
    /// The `tests` of `defineProject({...})`, or why they cannot be changed.
    tests: Result<Object, String>,
    project: Result<Object, String>,
    profiles: Result<Option<Object>, String>,
    /// The default profile: its name, how many profiles there are, and its object literal.
    profile: Result<(String, usize, Object), String>,
}

fn object<'a>(expression: &'a Expression<'a>) -> Option<&'a ObjectExpression<'a>> {
    match expression {
        Expression::ObjectExpression(object) => Some(object),
        _ => None,
    }
}

/// The object literal that is the value of `key` in `parent`.
fn member<'a>(parent: &'a ObjectExpression<'a>, key: &str) -> Option<&'a Expression<'a>> {
    parent.properties.iter().find_map(|p| match p {
        ObjectPropertyKind::ObjectProperty(p)
            if !p.computed && p.key.is_specific_static_name(key) =>
        {
            Some(&p.value)
        }
        _ => None,
    })
}

impl Config {
    fn read(text: &str) -> Result<Config, String> {
        struct Names(BTreeSet<String>);
        impl<'a> Visit<'a> for Names {
            fn visit_binding_identifier(&mut self, name: &oxc_ast::ast::BindingIdentifier<'a>) {
                self.0.insert(name.name.to_string());
            }
        }
        let allocator = Allocator::default();
        let parsed = Parser::new(&allocator, text, SourceType::ts()).parse();
        if let Some(error) = parsed.diagnostics.first() {
            return Err(format!(
                "{} does not parse ({error}); fix it first",
                bt_plan::typescript::MANIFEST
            ));
        }
        let mut names = Names(BTreeSet::new());
        names.visit_program(&parsed.program);
        let imports_end = parsed
            .program
            .body
            .iter()
            .filter_map(|s| match s {
                Statement::ImportDeclaration(d) => Some(d.span.end as usize),
                _ => None,
            })
            .max();
        let project = parsed.program.body.iter().find_map(|s| match s {
            Statement::ExportDefaultDeclaration(d) => d.declaration.as_expression(),
            _ => None,
        });
        let project = match project {
            Some(Expression::CallExpression(call)) if matches!(&call.callee, Expression::Identifier(id) if id.name == "defineProject") => {
                call.arguments
                    .first()
                    .and_then(|a| a.as_expression())
                    .and_then(object)
                    .ok_or(
                        "the argument of `defineProject(...)` is not an object literal".to_owned(),
                    )
            }
            _ => Err("its default export is not `defineProject({...})`".to_owned()),
        };
        let tests = project
            .clone()
            .and_then(|p| {
                member(p, "tests")
                    .and_then(object)
                    .ok_or("`tests` of `defineProject` is not an object literal".to_owned())
            })
            .and_then(|o| Object::read(o, text, "`tests`"));
        let fields = project
            .clone()
            .and_then(|o| Object::read(o, text, "`defineProject`"));
        let profiles = project.clone().and_then(|p| {
            member(p, "profiles")
                .map(|value| {
                    let profiles = object(value)
                        .ok_or("`profiles` of `defineProject` is not an object literal")?;
                    Object::read(profiles, text, "`profiles`")
                })
                .transpose()
        });
        let profile = project.and_then(|p| {
            let profiles = member(p, "profiles").and_then(object).ok_or("`profiles` of `defineProject` is not an object literal")?;
            let list = Object::read(profiles, text, "`profiles`")?;
            let bodies: Vec<&ObjectExpression> = profiles.properties.iter().filter_map(|p| match p {
                ObjectPropertyKind::ObjectProperty(p) => object(&p.value),
                _ => None,
            }).collect();
            if bodies.len() != list.members.len() {
                return Err("a profile is not an object literal".to_owned());
            }
            let default = bodies.iter().position(|body| matches!(member(body, "default"), Some(Expression::BooleanLiteral(b)) if b.value));
            let at = default.or((bodies.len() == 1).then_some(0)).ok_or("the project has no default profile")?;
            Ok((list.members[at].0.clone(), bodies.len(), Object::read(bodies[at], text, "the default profile")?))
        });
        Ok(Config {
            names: names.0,
            imports_end,
            tests,
            project: fields,
            profiles,
            profile,
        })
    }
}

/// A string literal's text (a template literal without substitutions counts too).
fn literal(code: &str) -> Option<String> {
    let code = code.trim();
    let quoted = (code.starts_with('"') && code.ends_with('"'))
        || (code.starts_with('\'') && code.ends_with('\''))
        || (code.starts_with('`') && code.ends_with('`') && !code.contains("${"));
    (quoted && code.len() >= 2 && !code[1..code.len() - 1].contains('\\'))
        .then(|| code[1..code.len() - 1].to_owned())
}

/// An object literal written inside a profile, read again on its own.
fn inner(code: &str, what: &str) -> Result<Object, String> {
    let allocator = Allocator::default();
    let wrapped = format!("({code})");
    let parsed = Parser::new(&allocator, &wrapped, SourceType::ts()).parse();
    let Some(Statement::ExpressionStatement(statement)) = parsed.program.body.first() else {
        return Err(format!("{what} is not an object literal"));
    };
    let Expression::ParenthesizedExpression(e) = &statement.expression else {
        return Err(format!("{what} is not an object literal"));
    };
    let o = object(&e.expression).ok_or_else(|| format!("{what} is not an object literal"))?;
    Object::read(o, &wrapped, what)
}

/// The base URL and redirects of the default profile, as far as they are written out.
fn profile_http(profile: &Object) -> (Option<String>, bool) {
    let Some(http) = profile
        .value("http")
        .and_then(|code| inner(code, "http").ok())
    else {
        return (None, false);
    };
    let redirects = http
        .value("followRedirects")
        .is_some_and(|v| v.trim() == "true");
    let base = http.value("baseUrl").and_then(literal).and_then(|base| {
        let Some(name) = base.strip_prefix("${").and_then(|b| b.strip_suffix('}')) else {
            return Some(base);
        };
        profile
            .value("variables")
            .and_then(|code| inner(code, "variables").ok())?
            .value(name)
            .and_then(literal)
    });
    (base, redirects)
}

/// A key as an object literal writes it.
fn key(name: &str) -> String {
    let plain = name
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '$')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$');
    if plain {
        name.to_owned()
    } else {
        serde_json::to_string(name).unwrap()
    }
}

/// Request ids written in the project's TypeScript and JavaScript files, `id` and `rec`, as
/// the loader finds them and as text (a file the loader cannot read can still name one).
fn project_ids(config: &Path, root: &Path) -> BTreeSet<String> {
    let mut ids: BTreeSet<String> = bt_plan::typescript::prepare(config)
        .map(|p| p.recording_uses().ids.into_iter().collect())
        .unwrap_or_default();
    let pattern = regex::Regex::new(r#"\b(?:id|rec)["']?\s*:\s*["'`]([^"'`$\\]+)["'`]"#).unwrap();
    fn visit(dir: &Path, found: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if path.is_dir() {
                if !name.starts_with('.')
                    && !["node_modules", "recorded", "target"].contains(&name.as_str())
                {
                    visit(&path, found);
                }
            } else if path.extension().is_some_and(|x| {
                ["ts", "mts", "cts", "js", "mjs"].contains(&x.to_string_lossy().as_ref())
            }) {
                found.push(path);
            }
        }
    }
    let mut files = Vec::new();
    visit(root, &mut files);
    for file in files {
        let text = std::fs::read_to_string(file).unwrap_or_default();
        ids.extend(pattern.captures_iter(&text).map(|c| c[1].to_owned()));
    }
    ids
}

/// Adds a HAR recording to the TypeScript project of `config` as the module `flows/<flow>.ts`.
pub fn import(
    path: &Path,
    config_path: &Path,
    flow: &str,
    options: bt_recorder::har::Options,
) -> Result<ProjectImported, String> {
    let config_name = config_path.display().to_string();
    let root = config_path.parent().ok_or("the project has no folder")?;
    let relative = format!("flows/{flow}.ts");
    let module_file = root.join(&relative);
    let original = std::fs::read_to_string(config_path)
        .map_err(|e| format!("cannot read {config_name}: {e}"))?;
    let template: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../packages/breaktest/templates/starter.json"
    ))
    .expect("starter project");
    // Older Studio releases used a compact starter. Only replace an exact template match.
    const COMPACT_STARTER: &str = r#"import { defineProject } from "breaktest";
import main from "./flows/main";

export default defineProject({
    name: __NAME__,
    profiles: { local: { default: true, http: { baseUrl: "http://localhost" }, headers: { "User-Agent": "BreakTest", Accept: "*/*", "Accept-Encoding": "gzip, deflate, br" } } },
    tests: { smoke: { duration: "1m", flows: [{ flow: main, loops: 1 }] } },
});
"#;
    let pretty = template["config"].as_str().unwrap();
    // Also recognize the previous multiline starter with its original header defaults.
    let previous_pretty = pretty.replacen("\"Accept\":", "Accept:", 1).replacen(
        "gzip, deflate, br, zstd",
        "gzip, deflate, br",
        1,
    );
    let starter_name = [pretty, previous_pretty.as_str(), COMPACT_STARTER]
        .iter()
        .find_map(|source| {
            let (prefix, suffix) = source.split_once("__NAME__")?;
            let quoted = original.strip_prefix(prefix)?.strip_suffix(suffix)?;
            serde_json::from_str::<String>(quoted).ok().map(|_| quoted)
        });
    let starter_path = root.join("flows/main.ts");
    let starter_code = template["flow"].as_str().unwrap();
    let starter = starter_name.is_some()
        && std::fs::read_to_string(&starter_path).ok().as_deref() == Some(starter_code);
    if module_file.exists() && !(starter && module_file == starter_path) {
        return Err(format!(
            "the project already has {relative}; choose another flow id"
        ));
    }
    let text = if starter {
        let (profile, _) = pretty.split_once("    tests:").expect("starter tests");
        profile.replace("import main from \"./flows/main\";\n", "")
            .replace("            http: {\n                baseUrl: \"http://localhost\",\n            },\n", "")
            .replacen("__NAME__", starter_name.unwrap(), 1) + "    tests: {},\n});\n"
    } else {
        original.clone()
    };
    let config = Config::read(&text)?;
    let store = bt_recorder::recorded::dir_for(config_path);
    let selected_base = options.base_url.is_some();
    let mut recording: Recording = record(path, &store, project_ids(config_path, root), options)?;
    let (mut base, mut redirects) = config
        .profile
        .as_ref()
        .map(|(_, _, p)| profile_http(p))
        .unwrap_or((None, false));
    // A profile without HTTP settings (a new, empty project) takes the recording's address,
    // so the flow's requests keep their paths.
    let mut edits: Vec<(usize, String)> = Vec::new();
    let recorded_base = super::default_profile(&recording.plan)
        .and_then(|p| p["http"]["baseUrl"].as_str())
        .unwrap_or_default()
        .to_owned();
    if let Ok((name, _, profile)) = &config.profile {
        if profile.value("http").is_none() && !recorded_base.is_empty() {
            redirects = super::follows_redirects(&recording.plan);
            let follow = if redirects {
                ", followRedirects: true"
            } else {
                ""
            };
            edits.push(profile.add(&format!(
                "http: {{ baseUrl: {}{follow} }}",
                serde_json::to_string(&recorded_base).unwrap()
            )));
            recording.notes.push(format!(
                "the profile `{name}` had no address; it now sends to {recorded_base}"
            ));
            base = Some(recorded_base.clone());
        }
    }
    if selected_base
        && !recorded_base.is_empty()
        && base.as_deref().map(|url| url.trim_end_matches('/')) != Some(&recorded_base)
    {
        recording.body["overrides"]["http"]["baseUrl"] = serde_json::json!(recorded_base);
        base = Some(recorded_base);
    }
    recording.adapt(base, redirects);

    let export = bt_recorder::typescript::identifier(flow, &config.names);
    let mut writes: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    recording.uploads(root, flow, &mut writes)?;
    let mut plan = recording.plan.clone();
    plan["flows"] = serde_json::json!({ flow: recording.body });
    let module = bt_recorder::typescript::flow_module(&plan, &export)?;
    let mut notes = std::mem::take(&mut recording.notes);
    recording.recordings(&store, &mut writes)?;
    writes.push((
        module_file.clone(),
        format!(
            "// Imported from the HAR recording {}.\n{module}",
            recording.source
        )
        .into_bytes(),
    ));

    // The edits of the configuration, applied from the end so earlier positions stay right.
    let import = format!("import {{ {export} }} from \"./flows/{flow}\";");
    edits.push(match config.imports_end {
        Some(end) => (end, format!("\n{import}")),
        None => (0, format!("{import}\n")),
    });
    let manifest = bt_plan::typescript::MANIFEST;
    let mut test = None;
    match &config.tests {
        Ok(tests) => {
            let mut name = flow.to_owned();
            for n in 2.. {
                if tests.value(&name).is_none() {
                    break;
                }
                name = format!("{flow}-{n}");
            }
            edits.push(tests.add_test(&text, &name, &export));
            test = Some(name);
        }
        Err(why) => notes.push(format!("{manifest} was not changed to run the flow: {why}. Add a test that runs it to `tests` in `defineProject`, for example `{}: {{ duration: \"1m\", flows: [{{ flow: {export}, loops: 1 }}] }}`; until then Validate does not run it", key(flow))),
    }
    let variables = &recording.converted.variables;
    if !variables.is_empty() {
        let list = || {
            variables
                .iter()
                .map(|(n, v)| format!("{}: \"{v}\"", key(n)))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let added = config.profile.as_ref().map_err(Clone::clone).and_then(|(name, count, profile)| match profile.value("variables") {
            None => {
                edits.push(profile.add(&format!("variables: {{ {} }}", list())));
                Ok((name, *count, variables.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>()))
            }
            Some(code) => {
                let existing = inner(code, "the profile's `variables`")?;
                let fresh: Vec<&(String, String)> = variables.iter().filter(|(n, _)| existing.value(n).is_none()).collect();
                for (n, _) in variables.iter().filter(|(n, _)| existing.value(n).is_some()) {
                    notes.push(format!("the profile `{name}` already defines `{n}` ({}); it was kept, so the recorded think time is not used for it", existing.value(n).unwrap().trim()));
                }
                // Positions in `inner` are within `(code)`: one past where the value starts.
                let start = profile.start("variables");
                for (n, v) in &fresh {
                    let (at, insert) = existing.add(&format!("{}: \"{v}\"", key(n)));
                    edits.push((start + at - 1, insert));
                }
                Ok((name, *count, fresh.iter().map(|(n, _)| n.clone()).collect()))
            }
        });
        match added {
            Ok((name, count, added)) if !added.is_empty() => {
                let list: Vec<String> = added.iter().map(|n| format!("`{n}`")).collect();
                notes.push(format!("think time variables {} added to the variables of profile `{name}`{}", list.join(", "), if count > 1 { "; the project's other profiles do not define them, add them there to run with those" } else { "" }));
            }
            Ok(_) => {}
            Err(why) => notes.push(format!("the flow uses think time variables, but {manifest} was not changed for them: {why}. Add `variables: {{ {} }}` to the profile you run with", list())),
        }
    }
    edits.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    let mut edited = text.clone();
    for (at, insert) in &edits {
        edited.insert_str(*at, insert);
    }

    if starter {
        if std::fs::read_to_string(&starter_path).ok().as_deref() != Some(starter_code)
            || std::fs::read_to_string(config_path).ok().as_ref() != Some(&original)
        {
            return Err("starter project changed during import".into());
        }
        std::fs::remove_file(&starter_path).map_err(|e| e.to_string())?;
    }
    let restore_starter = || {
        if starter {
            let _ = write_all(&[(starter_path.clone(), starter_code.as_bytes().to_vec())]);
        }
    };
    let written = write_all(&writes).inspect_err(|_| restore_starter())?;
    // The configuration last; when it cannot be written, or the project no longer reads, the
    // project is put back as it was.
    let undo = |written: super::Written, why: String| {
        let _ = std::fs::write(config_path, &original);
        written.undo();
        restore_starter();
        Err(why)
    };
    if let Err(e) = std::fs::write(config_path, &edited) {
        return undo(
            written,
            format!("cannot write {config_name}: {e}; nothing was imported"),
        );
    }
    if let Err(diagnostics) = bt_plan::typescript::prepare(config_path) {
        let list: Vec<String> = diagnostics.iter().map(ToString::to_string).collect();
        return undo(
            written,
            format!(
                "the project would not read after the import ({}); nothing was imported",
                list.join("; ")
            ),
        );
    }
    notes.push(match test {
        Some(test) => format!("added as flow `{export}` ({relative}), imported in {manifest} and run by the new test `{test}`; Validate runs it once"),
        None => format!("added as flow `{export}` ({relative}) and imported in {manifest}"),
    });
    let converted = &recording.converted;
    Ok(ProjectImported {
        path: module_file.to_string_lossy().into_owned(),
        flow: flow.to_owned(),
        requests: converted.requests,
        transactions: converted.transactions,
        notes,
    })
}
