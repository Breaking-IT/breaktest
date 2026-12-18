//! Playwright tests (`@playwright/test` specs) to a bt project of browser flows.
//!
//! Each test becomes a flow in a module of its own spec (`flows/<path of the spec>.ts`), with
//! the test's code as it was where bt runs it the same: the page, locator and context calls are
//! Playwright's, on the user's own page (`await vu.page()`). What differs is rewritten (see
//! [`spec`]): fixtures, `test.describe`, hooks, `test.step`, `expect`, and requests of
//! Playwright's API client. A folder (or its `playwright.config.ts`) is converted whole: its
//! `use` options and projects become profiles and tests in `breaktest.config.ts`, and the
//! modules the specs import (page objects, helpers) are converted along. What cannot be said for
//! certain is a `TODO(bt import)` in the output, and in the report.
mod config;
mod expect;
mod spec;
mod text;

pub use crate::k6::browser::Level;
pub use spec::Flow;

use bt_plan::ts_syntax::{property, quote};
use oxc_span::SourceType;
use serde::Serialize;
use std::collections::{BTreeSet, HashSet, VecDeque};
use std::path::{Path, PathBuf};

/// As Playwright: when any test is focused (`test.only`, `test.describe.only`), only the focused
/// ones run; the others stay flows that no test runs. Says so in the report.
fn keep_focus<'f>(flows: impl IntoIterator<Item = &'f mut Flow>, report: &mut Vec<Finding>) {
    let flows: Vec<&mut Flow> = flows.into_iter().collect();
    if !flows.iter().any(|f| f.focused) {
        return;
    }
    let mut left = 0;
    for flow in flows {
        if !flow.focused && flow.run {
            flow.run = false;
            left += 1;
        }
    }
    report.push(Finding {
        level: Level::Warning,
        file: None,
        line: None,
        message: format!(
            "test.only / test.describe.only: as in Playwright, only the focused tests run; {left} other test(s) are flows that no test runs (remove .only from the script to run them all)"
        ),
    });
}

/// One entry of the import report.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Finding {
    pub level: Level,
    /// The file it is about, relative to the converted folder.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// The line of that file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    pub message: String,
}

impl Finding {
    /// The finding as one line for a person, as Studio and `bt import-playwright` show it.
    pub fn note(&self) -> String {
        let level = match self.level {
            Level::Info => "info",
            Level::Warning => "warning",
        };
        match (&self.file, self.line) {
            (Some(file), Some(line)) => format!("{level} ({file}, line {line}): {}", self.message),
            (Some(file), None) => format!("{level} ({file}): {}", self.message),
            (None, Some(line)) => format!("{level} (line {line}): {}", self.message),
            (None, None) => format!("{level}: {}", self.message),
        }
    }
}

/// One script converted into a flow module, as Studio adds it to an open project.
#[derive(Debug)]
pub struct Module {
    pub source: String,
    pub flows: Vec<Flow>,
    pub report: Vec<Finding>,
}

impl Module {
    pub fn notes(&self) -> Vec<String> {
        self.report.iter().map(Finding::note).collect()
    }
}

/// Convert one script (a spec file's text, or one pasted) into a flow module. Its relative
/// imports are left as TODOs; `taken` are the names the module's exports must not use (the
/// project's own).
pub fn convert_script(source: &str, taken: &BTreeSet<String>) -> Result<Module, Vec<String>> {
    convert_script_with_traces(source, taken, crate::Traceparent::default)
}

pub fn convert_script_with_traces(
    source: &str,
    taken: &BTreeSet<String>,
    ask: crate::TracePrompt,
) -> Result<Module, Vec<String>> {
    let mut taken = taken.clone();
    let mut names = BTreeSet::new();
    let mut output = spec::convert(spec::Input {
        source,
        file: None,
        source_type: SourceType::ts(),
        resolves: &|_| false,
        taken: &mut taken,
        names: &mut names,
        base_url: None,
    })?;
    if output.flows.is_empty() {
        return Err(vec![
            "The script has no Playwright test (test('name', async ({ page }) => { ... }))".into(),
        ]);
    }
    let mut flows = output.flows;
    let mut report = output.findings;
    keep_focus(flows.iter_mut(), &mut report);
    crate::traces::apply(&mut output.source, &Default::default(), ask).map_err(|e| vec![e])?;
    Ok(Module {
        source: output.source,
        flows,
        report,
    })
}

/// A flow of a converted project and the module it is in.
#[derive(Debug, Clone, Serialize)]
pub struct ProjectFlow {
    /// The module, relative to the project folder (`flows/tests/login.spec.ts`).
    pub module: String,
    #[serde(flatten)]
    pub flow: Flow,
}

/// A converted project, before it is written.
#[derive(Debug)]
pub struct Project {
    /// The files, relative to the project folder: `breaktest.config.ts` first.
    pub files: Vec<(PathBuf, String)>,
    pub flows: Vec<ProjectFlow>,
    pub report: Vec<Finding>,
}

impl Project {
    pub fn notes(&self) -> Vec<String> {
        self.report.iter().map(Finding::note).collect()
    }
}

const CONFIGS: &[&str] = &[
    "playwright.config.ts",
    "playwright.config.mts",
    "playwright.config.js",
    "playwright.config.mjs",
    "playwright.config.cjs",
];

fn read(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn slash(path: &Path) -> String {
    path.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

fn source_type(path: &Path) -> SourceType {
    match path.extension().and_then(|e| e.to_str()) {
        Some("js" | "mjs" | "cjs") => SourceType::mjs(),
        Some("tsx") => SourceType::tsx(),
        Some("jsx") => SourceType::jsx(),
        _ => SourceType::ts(),
    }
}

fn find_config(dir: &Path) -> Option<PathBuf> {
    CONFIGS.iter().map(|c| dir.join(c)).find(|p| p.is_file())
}

/// The folder the tests are relative to, its configuration if any, and the one spec given.
fn locate(input: &Path) -> Result<(PathBuf, Option<PathBuf>, Option<PathBuf>), String> {
    let input = input
        .canonicalize()
        .map_err(|e| format!("{}: {e}", input.display()))?;
    if input.is_dir() {
        let config = find_config(&input);
        return Ok((input, config, None));
    }
    let name = input
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    let parent = input.parent().unwrap_or(Path::new("/")).to_owned();
    if CONFIGS.contains(&name) {
        return Ok((parent, Some(input), None));
    }
    // A spec: the nearest configuration above it (a few levels) gives the settings.
    for dir in parent.ancestors().take(5) {
        if let Some(config) = find_config(dir) {
            return Ok((dir.to_owned(), Some(config), Some(input)));
        }
    }
    Ok((parent, None, Some(input)))
}

/// The spec files under `dir` that a matcher takes, matched by their path inside `root` (the
/// test directory the matchers are written for).
fn discover(root: &Path, dir: &Path, matchers: &[regex::Regex], out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if path.is_dir() {
            if !name.starts_with('.')
                && !matches!(
                    name,
                    "node_modules" | "playwright-report" | "test-results" | "blob-report"
                )
            {
                discover(root, &path, matchers, out);
            }
            continue;
        }
        let relative = slash(path.strip_prefix(root).unwrap_or(&path));
        let code = matches!(
            path.extension().and_then(|e| e.to_str()),
            Some("ts" | "mts" | "cts" | "js" | "mjs" | "cjs")
        );
        if code && matchers.iter().any(|m| m.is_match(&relative)) {
            out.push(path);
        }
    }
}

/// The file a relative import names, as bt and Node find it.
fn resolve(dir: &Path, spec: &str) -> Option<PathBuf> {
    let base = dir.join(spec);
    let mut candidates = vec![base.clone()];
    let ext = base
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default();
    if !matches!(ext, "ts" | "mts" | "cts" | "js" | "mjs" | "cjs") {
        for e in ["ts", "mts", "js", "mjs"] {
            candidates.push(PathBuf::from(format!("{}.{e}", base.display())));
        }
        candidates.push(base.join("index.ts"));
        candidates.push(base.join("index.js"));
    }
    if ext == "js" {
        candidates.push(base.with_extension("ts"));
    }
    candidates
        .into_iter()
        .find(|p| p.is_file())
        .and_then(|p| p.canonicalize().ok())
}

/// Where a converted file goes in the project: `flows/` with its path inside `base`, as
/// TypeScript. `base` holds every converted file, so the path is plain names (no `..`, not
/// absolute) and stays inside the project.
fn module_path(base: &Path, file: &Path) -> Result<PathBuf, String> {
    let relative = file
        .strip_prefix(base)
        .map_err(|_| format!("{}: outside {}", file.display(), base.display()))?;
    safe_relative(relative)?;
    let mut out = Path::new("flows").join(relative);
    if !matches!(out.extension().and_then(|e| e.to_str()), Some("ts")) {
        out.set_extension("ts");
    }
    Ok(out)
}

/// A path that stays inside the folder it is joined to: names only.
fn safe_relative(path: &Path) -> Result<(), String> {
    let plain = path.components().count() > 0
        && path
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)));
    if plain {
        Ok(())
    } else {
        Err(format!("{}: not a path inside the project", path.display()))
    }
}

/// The deepest folder that holds all of `paths` (absolute, canonical).
fn common_folder<'p>(paths: impl IntoIterator<Item = &'p Path>) -> Option<PathBuf> {
    let mut common: Option<PathBuf> = None;
    for path in paths {
        common = Some(match common {
            None => path.to_owned(),
            Some(c) => c
                .components()
                .zip(path.components())
                .take_while(|(a, b)| a == b)
                .map(|(a, _)| a.as_os_str())
                .collect(),
        });
    }
    common
}

/// A test directory of the configuration, relative to its folder, as the file system has it.
fn test_folder(root: &Path, dir: Option<&String>) -> PathBuf {
    let joined = match dir {
        Some(dir) => root.join(dir),
        None => root.to_owned(),
    };
    joined.canonicalize().unwrap_or(joined)
}

/// Convert Playwright tests: a spec file, a folder of them, or a `playwright.config.ts`.
pub fn convert_path(input: &Path) -> Result<Project, String> {
    let (root, config_path, given) = locate(input)?;
    let mut report = Vec::new();
    let config = match &config_path {
        Some(path) => {
            let name = slash(path.strip_prefix(&root).unwrap_or(path));
            let config = config::read(&read(path)?, &name, source_type(path))?;
            report.extend(config.findings.iter().cloned());
            config
        }
        None => config::Config::default(),
    };
    let test_dir = test_folder(&root, config.test_dir.as_ref());
    let matchers = config
        .test_match
        .clone()
        .unwrap_or_else(config::default_match);
    // Each project finds its tests in its own directory with its own matcher, as Playwright
    // does; without projects, the configuration's.
    let mut scans = vec![(test_dir.clone(), matchers.clone())];
    if !config.projects.is_empty() {
        scans = config
            .projects
            .iter()
            .map(|p| {
                let dir = match &p.test_dir {
                    Some(_) => test_folder(&root, p.test_dir.as_ref()),
                    None => test_dir.clone(),
                };
                (
                    dir,
                    p.test_match.clone().unwrap_or_else(|| matchers.clone()),
                )
            })
            .collect();
    }
    let specs = match given {
        Some(spec) => vec![spec],
        None => {
            let mut specs = Vec::new();
            for (dir, matchers) in &scans {
                discover(dir, dir, matchers, &mut specs);
            }
            specs.sort();
            specs.dedup();
            specs
        }
    };
    if specs.is_empty() {
        return Err(format!(
            "{}: no Playwright tests found (files named *.spec.ts or *.test.ts, or the configuration's testMatch)",
            test_dir.display()
        ));
    }
    // The converted files keep their places relative to each other inside `flows/`: relative to
    // the folder that holds the configuration and every test directory (a shared one outside the
    // configuration's folder too). Modules the specs import from outside it are TODOs.
    let base = common_folder(
        std::iter::once(root.as_path()).chain(specs.iter().filter_map(|s| s.parent())),
    )
    .unwrap_or_else(|| root.clone());
    let base_url = config.settings.base_url.clone();
    let mut taken = BTreeSet::new();
    let mut names = BTreeSet::new();
    let mut queue: VecDeque<PathBuf> = specs.iter().cloned().collect();
    let mut seen = HashSet::new();
    let mut files = Vec::new();
    let mut flows = Vec::new();
    while let Some(file) = queue.pop_front() {
        if !seen.insert(file.clone()) {
            continue;
        }
        let source = read(&file)?;
        let dir = file.parent().unwrap_or(&root).to_owned();
        let name = slash(file.strip_prefix(&base).unwrap_or(&file));
        let inside = |spec: &str| resolve(&dir, spec).is_some_and(|p| p.starts_with(&base));
        let output = spec::convert(spec::Input {
            source: &source,
            file: Some(&name),
            source_type: source_type(&file),
            resolves: &inside,
            taken: &mut taken,
            names: &mut names,
            base_url: base_url.clone(),
        })
        .map_err(|errors| format!("{name}: {}", errors.join("\n")))?;
        for import in &output.imports {
            if let Some(path) = resolve(&dir, import)
                && path.starts_with(&base)
            {
                queue.push_back(path);
            }
        }
        let module = module_path(&base, &file)?;
        // `a.spec.js` and `a.spec.ts` would both be `a.spec.ts`.
        if files.iter().any(|(m, _): &(PathBuf, String)| *m == module) {
            return Err(format!(
                "{name}: converts to {}, as another file of the tests does; rename one of them",
                slash(&module)
            ));
        }
        report.extend(output.findings);
        for flow in output.flows {
            flows.push((
                file.clone(),
                ProjectFlow {
                    module: slash(&module),
                    flow,
                },
            ));
        }
        files.push((module, output.source));
    }
    keep_focus(flows.iter_mut().map(|(_, f)| &mut f.flow), &mut report);
    // A spec on its own is named after itself, a folder after the folder.
    let project_name = match (&config_path, specs.as_slice()) {
        (None, [spec]) => spec.file_name().map(|n| n.to_string_lossy().into_owned()),
        _ => root.file_name().map(|n| n.to_string_lossy().into_owned()),
    }
    .map(|n| n.split('.').next().unwrap_or_default().to_owned())
    .filter(|n| !n.is_empty())
    .unwrap_or_else(|| "Imported Playwright".into());
    let manifest = manifest(
        &project_name,
        &config,
        &root,
        &test_dir,
        &flows,
        &mut report,
    );
    files.insert(0, (PathBuf::from(bt_plan::typescript::MANIFEST), manifest));
    report.sort();
    report.dedup();
    Ok(Project {
        files,
        flows: flows.into_iter().map(|(_, f)| f).collect(),
        report,
    })
}

/// `breaktest.config.ts`: the flows' modules, a profile per Playwright project (or one for the
/// configuration's `use`), and a test per project that runs each of its flows once with one user.
fn manifest(
    name: &str,
    config: &config::Config,
    root: &Path,
    test_dir: &Path,
    flows: &[(PathBuf, ProjectFlow)],
    report: &mut Vec<Finding>,
) -> String {
    let mut out = String::from(
        "// Converted from Playwright tests by `bt import-playwright`. Places to review are marked \"(bt import)\".\n",
    );
    // Imports, a module at a time.
    let mut imports: Vec<(String, Vec<String>)> = Vec::new();
    for (_, f) in flows {
        let path = format!("./{}", f.module.trim_end_matches(".ts"));
        match imports.iter_mut().find(|(p, _)| *p == path) {
            Some((_, names)) => names.push(f.flow.export.clone()),
            None => imports.push((path, vec![f.flow.export.clone()])),
        }
    }
    let matches = |file: &Path, matchers: &[regex::Regex], dir: &Path| {
        let relative = slash(file.strip_prefix(dir).unwrap_or(file));
        matchers.iter().any(|m| m.is_match(&relative))
    };
    let default = config
        .test_match
        .clone()
        .unwrap_or_else(config::default_match);
    let setup_projects: BTreeSet<&str> = config
        .projects
        .iter()
        .flat_map(|p| p.dependencies.iter().map(String::as_str))
        .collect();
    let project_flows = |project: &config::Project| -> Vec<&ProjectFlow> {
        let dir = match &project.test_dir {
            Some(_) => test_folder(root, project.test_dir.as_ref()),
            None => test_dir.to_owned(),
        };
        let matchers = project.test_match.as_deref().unwrap_or(&default);
        flows
            .iter()
            .filter(|(file, f)| {
                f.flow.run && file.starts_with(&dir) && matches(file, matchers, &dir)
            })
            .map(|(_, f)| f)
            .collect()
    };
    // (test name, profile, setup flows, flows)
    let mut tests: Vec<(String, Option<String>, Vec<String>, Vec<String>)> = Vec::new();
    let mut profiles: Vec<(String, config::Settings)> = Vec::new();
    for project in &config.projects {
        if setup_projects.contains(project.name.as_str()) {
            continue;
        }
        let own = project_flows(project);
        if own.is_empty() {
            continue;
        }
        let mut setup = Vec::new();
        for dependency in &project.dependencies {
            if let Some(d) = config.projects.iter().find(|p| p.name == *dependency) {
                setup.extend(project_flows(d).iter().map(|f| f.flow.export.clone()));
            }
        }
        if !setup.is_empty() {
            report.push(Finding {
                level: Level::Info,
                file: None,
                line: None,
                message: format!("the project {} depends on {}: their flows are its test's setup, run once before the workloads; a storageState they save does not reach the flows (each user signs in itself)", project.name, project.dependencies.join(", ")),
            });
        }
        let mut settings = config.settings.clone();
        settings.merge(&project.settings);
        profiles.push((project.name.clone(), settings));
        tests.push((
            project.name.clone(),
            Some(project.name.clone()),
            setup,
            own.iter().map(|f| f.flow.export.clone()).collect(),
        ));
    }
    if tests.is_empty() {
        let all: Vec<String> = flows
            .iter()
            .filter(|(_, f)| f.flow.run)
            .map(|(_, f)| f.flow.export.clone())
            .collect();
        tests.push(("default".into(), None, Vec::new(), all));
        profiles.clear();
        if !config.settings.is_empty() {
            profiles.push(("default".into(), config.settings.clone()));
        }
    }
    let mut breaktest = vec!["defineProject"];
    let body_needs_env = profiles.iter().any(|(_, s)| {
        s.base_url
            .iter()
            .chain(s.browser.iter().map(|(_, v)| v))
            .chain(s.context.iter().map(|(_, v)| v))
            .any(|v| v.contains("env(\""))
    });
    if body_needs_env {
        breaktest.push("env");
    }
    out.push_str(&format!(
        "import {{ {} }} from \"breaktest\";\n",
        breaktest.join(", ")
    ));
    for (path, names) in &imports {
        out.push_str(&format!(
            "import {{ {} }} from {};\n",
            names.join(", "),
            quote(path)
        ));
    }
    out.push_str(&format!(
        "\nexport default defineProject({{\n  name: {},\n",
        quote(name)
    ));
    if !profiles.is_empty() {
        out.push_str("  profiles: {\n");
        for (i, (name, settings)) in profiles.iter().enumerate() {
            out.push_str(&format!("    {}: {{\n", property(name)));
            if i == 0 {
                out.push_str("      default: true,\n");
            }
            if let Some(url) = &settings.base_url {
                out.push_str(&format!("      http: {{ baseUrl: {url} }},\n"));
            }
            if let Some(browser) = settings.browser_text(4, false) {
                out.push_str(&format!("      browser: {browser},\n"));
            }
            out.push_str("    },\n");
        }
        out.push_str("  },\n");
    }
    out.push_str("  tests: {\n");
    for (name, profile, setup, flows) in &tests {
        out.push_str(&format!(
            "    {}: {{\n      duration: \"10m\",\n",
            property(name)
        ));
        if let Some(profile) = profile {
            out.push_str(&format!("      profile: {},\n", quote(profile)));
        }
        if !setup.is_empty() {
            out.push_str(&format!("      setup: [{}],\n", setup.join(", ")));
        }
        out.push_str("      flows: [\n");
        for flow in flows {
            out.push_str(&format!(
                "        {{ flow: {flow}, loops: 1, stages: [{{ users: 1 }}] }},\n"
            ));
        }
        out.push_str("      ],\n    },\n");
    }
    out.push_str("  },\n});\n");
    report.push(Finding {
        level: Level::Info,
        file: None,
        line: None,
        message: "each test runs every flow once with one user, as Playwright runs each test once: set users, loops and duration for a load test".into(),
    });
    out
}

/// Convert Playwright tests (see [`convert_path`]) into a new project folder `out`, which must
/// not exist. Returns its `breaktest.config.ts`.
pub fn import(input: &Path, out: &Path) -> Result<(PathBuf, Project), String> {
    import_with_traces(input, out, crate::Traceparent::default)
}

pub fn import_with_traces(
    input: &Path,
    out: &Path,
    ask: crate::TracePrompt,
) -> Result<(PathBuf, Project), String> {
    if out.exists() {
        return Err(format!("{}: exists; give a new folder", out.display()));
    }
    let mut project = convert_path(input)?;
    let mut choice = None;
    let groups = bt_codegen::TraceGroups::default();
    for (_, source) in &mut project.files {
        crate::traces::apply(source, &groups, || *choice.get_or_insert_with(ask))?;
    }
    // Every file goes inside `out`, each to a place of its own: checked before any is written.
    let mut places = HashSet::new();
    for (relative, _) in &project.files {
        safe_relative(relative)?;
        if !places.insert(relative) {
            return Err(format!("{}: two files convert to it", relative.display()));
        }
    }
    for (relative, source) in &project.files {
        let path = out.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        std::fs::write(&path, source).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    bt_plan::editor_support::enable(out).map_err(|e| e.to_string())?;
    Ok((out.join(bt_plan::typescript::MANIFEST), project))
}
