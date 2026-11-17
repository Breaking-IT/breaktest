//! The structure of a plan as a tree, for editors: what is in it and on which line.

use crate::load::{Loaded};
use crate::model::{Plan, ShapedDelay, Step, Think};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct Node {
    /// `flow`, `test`, `workload`, `profile`, or a step kind such as `request`.
    pub kind: String,
    pub disabled: bool,
    pub label: String,
    /// Extra text shown dimmed, for example a method or a duration.
    pub detail: String,
    /// Where it is in its file, for example `["flows", "browse", "steps", "0", "request"]`.
    /// In a project, a flow in `flows/browse.yaml` is the whole file: its path is `[]`.
    pub path: Vec<String>,
    /// The file it is written in, relative to the project folder; empty for the plan file.
    pub file: String,
    /// Top-level nodes only: `settings`, `tests`, `flows`, `shared`, `profiles` or `files`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub section: String,
    /// 1-based line in its file.
    pub line: usize,
    pub children: Vec<Node>,
}

fn at(base: &[String], more: &[&str]) -> Vec<String> {
    base.iter().cloned().chain(more.iter().map(|s| (*s).to_owned())).collect()
}

/// The explorer's sections, in order.
pub const SECTIONS: [&str; 5] = ["tests", "flows", "shared", "profiles", "files"];

fn section_of(kind: &str) -> &'static str {
    match kind {
        "test" => "tests",
        "flow" => "flows",
        "fragment" | "headerProfile" => "shared",
        "profile" => "profiles",
        _ => "files",
    }
}

/// Folders of a project whose files are listed under Files.
const FILE_FOLDERS: [&str; 4] = ["data", "scripts", "recordings", "responses"];

pub fn outline(loaded: &Loaded) -> Vec<Node> {
    let mut nodes = plan_nodes(loaded);
    for node in &mut nodes {
        node.section = section_of(&node.kind).into();
        place(loaded, node);
    }
    if let Some(root) = &loaded.root {
        for folder in FILE_FOLDERS {
            let mut found = Vec::new();
            files_in(&root.join(folder), &mut found);
            found.sort();
            for file in found {
                let relative = file.strip_prefix(root).unwrap_or(&file).to_string_lossy().replace('\\', "/");
                let label = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                nodes.push(Node { kind: "file".into(), disabled: false, label, detail: folder.into(), path: Vec::new(), file: relative, section: "files".into(), line: 0, children: Vec::new() });
            }
        }
    }
    nodes.sort_by_key(|n| SECTIONS.iter().position(|s| *s == n.section));
    nodes
}

fn files_in(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')) { continue; }
        if path.is_dir() { files_in(&path, out); } else { out.push(path); }
    }
}

/// Moves a node from its place in the plan to its place in the file it is written in.
fn place(loaded: &Loaded, node: &mut Node) {
    let (file, path) = loaded.locate(0, &node.path);
    node.line = loaded.files[file].source.as_ref().map(|s| s.position(&path).0).unwrap_or(0);
    node.file = if file == 0 { String::new() } else { loaded.relative(file) };
    node.path = path;
    for child in &mut node.children { place(loaded, child); }
}

fn plan_nodes(loaded: &Loaded) -> Vec<Node> {
    let Some(plan) = &loaded.plan else { return Vec::new() };
    let line = |_: &[String]| 0;
    let mut out = Vec::new();
    for (id, flow) in &plan.flows {
        let path = at(&[], &["flows", id]);

        out.push(Node { file: String::new(), section: String::new(), disabled: false, kind: "flow".into(), label: flow.name.clone().unwrap_or_else(|| id.clone()), detail: id.clone(), line: line(&path), children: [("setup", &flow.setup), ("steps", &flow.steps), ("teardown", &flow.teardown)].into_iter().flat_map(|(key,s)| steps_of(plan,s,&at(&path,&[key]),&line)).collect(), path });
    }
    for (id, f) in &plan.shared.transactions {
        let path = at(&[], &["shared", "transactions", id]);
        out.push(Node { file: String::new(), section: String::new(), disabled: false, kind: "fragment".into(), label: id.clone(), detail: String::new(), line: line(&path), children: steps_of(plan,&f.steps,&at(&path,&["steps"]),&line),path });
    }
    for (id, test) in &plan.tests {
        let path = at(&[], &["tests", id]);
        let children = test
            .flows
            .iter()
            .enumerate()
            .map(|(i, w)| {
                let path = at(&path, &["flows", &i.to_string()]);
                let load = if w.is_open() {
                    let peak = w.stages.iter().flat_map(|s| [&s.rate, &s.ramp_to]).flatten().filter_map(|r| r.per_second().ok()).fold(0.0f64, f64::max);
                    format!("{peak}/s")
                } else {
                    format!("{} users", w.stages.iter().filter_map(|s| s.users).max().unwrap_or(1))
                };
                Node { file: String::new(), section: String::new(), disabled: false, kind: "workload".into(), label: w.name.clone().unwrap_or_else(|| w.flow.clone()), detail: load, line: line(&path), children: Vec::new(), path }
            })
            .collect();
        out.push(Node { file: String::new(), section: String::new(), disabled: false, kind: "test".into(), label: id.clone(), detail: crate::duration::format(test.duration.0), line: line(&path), children, path });
    }
    for (id, headers) in &plan.shared.headers {
        let path = at(&[], &["shared", "headers", id]);
        out.push(Node { file: String::new(), section: String::new(), disabled: false, kind: "headerProfile".into(), label: id.clone(), detail: format!("{} headers", headers.len()), line: line(&path), children: Vec::new(), path});
    }
    for (id, profile) in &plan.profiles {
        let path = at(&[], &["profiles", id]);
        out.push(Node { file: String::new(), section: String::new(), disabled: false, kind: "profile".into(), label: id.clone(), detail: if profile.default { "default".into() } else { String::new() }, line: line(&path), children: Vec::new(), path });
    }
    out
}

fn steps_of(plan: &Plan, steps: &[Step], base: &[String], line: &dyn Fn(&[String]) -> usize) -> Vec<Node> {
    steps
        .iter()
        .enumerate()
        .map(|(index, step)| {
            let disabled = matches!(step, Step::Disabled(_));
            let step = match step { Step::Disabled(inner) => inner.as_ref(), other => other };
            let path = at(base, &[&index.to_string(), step.kind()]);
            let (label, detail) = match step {
                Step::Disabled(_) => unreachable!("disabled wrapper is unwrapped above"),
                Step::Request(r) => {
                    let method = r.method.clone().unwrap_or_else(|| "GET".into());
                    let target = r.path.clone().or_else(|| r.url.clone()).unwrap_or_default();
                    (r.name.clone().unwrap_or_else(|| r.default_name()), format!("{method} {target}"))
                }
                Step::Call(id) => (id.clone(), "call".into()),
                Step::Group(g) => (g.name.clone(), "group".into()),
                Step::Once(_) => ("Once".into(), String::new()),
                Step::Percent(p) => ("Percent".into(), format!("{}%",p.of)),
                Step::Choose(c) => ("Choose".into(), format!("{:?}",c.by)),
                Step::TimeBox(t) => ("Time box".into(), crate::duration::format(t.duration.0)),
                Step::Stop(s) => ("Stop".into(), format!("{s:?}")),
                Step::Sample(s) => (s.name.clone(), "sample".into()),
                Step::Dummy(d) => (d.name.clone(), "dummy".into()),
                Step::Transaction(t) => (t.name.clone(), String::new()),
                Step::Parallel(p) => ("Parallel".into(), format!("{} at once", p.max_concurrency.unwrap_or(100))),
                Step::Background(b) => (b.name.clone(), "background".into()),
                Step::Retry(r) => ("Retry".into(), format!("{} more times", r.times)),
                Step::EndIfFailed(level) => ("End if failed".into(), format!("{level:?}").to_lowercase()),
                Step::Repeat(r) => ("Repeat".into(), format!("{} times", r.count.as_text())),
                Step::While(w) => ("While".into(), w.condition.clone()),
                Step::If(branch) => ("If".into(), branch.condition.clone()),
                Step::ForEach(each) => ("For each".into(), each.variable.clone()),
                Step::Include(file) => (file.clone(), "include".into()),
                Step::Think(Think::Fixed(d)) => ("Think".into(), crate::duration::format(d.0)),
                Step::Think(Think::Template(value)) => ("Think".into(), value.clone()),
                Step::Think(Think::Shaped(ShapedDelay::Fixed(d))) => ("Think".into(), crate::duration::format(d.0)),
                // The average of a range that is written out; a range of variables is only known at run time.
                Step::Think(Think::Shaped(ShapedDelay::Random(r) | ShapedDelay::Gaussian(r))) => {
                    ("Think".into(), format!("~{}", crate::duration::format(r.min.0.saturating_add(r.max.0) / 2)))
                }
                Step::Think(_) => ("Think".into(), "random".into()),
                Step::Counter(c) => (c.variable.clone(), "counter".into()),
                Step::Random(r) => (r.variable.clone(), "random".into()),
                Step::Csv(csv) => (csv.file.clone(), "csv".into()),
                Step::Set(values) => ("Set".into(), values.keys().cloned().collect::<Vec<_>>().join(", ")),
                Step::Script(script) => (script.file.clone().unwrap_or_else(|| "Script".into()), "script".into()),
                Step::Throttle(throttle) => ("Throttle".into(), throttle.rate().to_owned()),
            };
            let nested = crate::load::child_blocks(step).into_iter().flat_map(|(keys, children)| {
                let mut child = path.clone(); child.extend(keys); steps_of(plan, children, &child, line)
            }).collect();
            Node { file: String::new(), section: String::new(), disabled, kind: step.kind().to_owned(), label, detail, line: line(&path), children: nested, path }
        })
        .collect()
}
