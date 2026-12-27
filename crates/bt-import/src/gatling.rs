//! Static import of the Gatling JVM DSL. No build files or simulation code are run.
mod http;
mod injection;
mod setup;
mod syntax;

use crate::{
    Error, Imported,
    convert::{slug, unique},
    report::Outcome,
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};
use syntax::{Call, Expr, Token, args, chain, word};

fn discover(dir: &Path, paths: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let path = entry.path();
        if kind.is_dir() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !name.starts_with('.')
                && !matches!(
                    &*name,
                    "target" | "build" | "out" | "node_modules" | "vendor" | "bin"
                )
            {
                discover(&path, paths)?;
            }
        } else if kind.is_file()
            && matches!(
                path.extension().and_then(|s| s.to_str()),
                Some("scala" | "java" | "kt" | "csv" | "tsv")
            )
        {
            paths.push(path);
        }
    }
    Ok(())
}

#[derive(Default)]
struct Index<'a> {
    arity: HashMap<(usize, usize), usize>,
    scenarios: Vec<Expr<'a>>,
    requests: Vec<Expr<'a>>,
    bases: Vec<Expr<'a>>,
    definitions: HashMap<&'a str, Vec<Expr<'a>>>,
    setups: Vec<Expr<'a>>,
}

impl<'a> Index<'a> {
    fn scan(&mut self, tokens: Expr<'a>) {
        for (i, t) in tokens.iter().enumerate() {
            let tail = &tokens[i..];
            if tail.get(1).is_some_and(|n| n.word == "(") {
                match t.word.as_str() {
                    "scenario" => self.scenarios.push(tail),
                    "http" if method(&chain(tail)).is_some() => self.requests.push(tail),
                    "baseUrl" | "baseURL" => self.bases.push(&tail[1].children),
                    "setUp" => self.setups.push(tail),
                    _ => {}
                }
            }
            // Java methods returning a literal request or chain.
            if let [_, params, body, ..] = tail
                && params.word == "("
                && body.word == "{"
                && word(&body.children) == "return"
                && body.children.len() > 1
            {
                self.definitions
                    .entry(&t.word)
                    .or_default()
                    .push(&body.children[1..]);
            }
            if t.word == "=" && i > 0 && tail.len() > 1 {
                let left = &tokens[..i];
                let name = left
                    .windows(2)
                    .rev()
                    .take_while(|pair| !matches!(pair[0].word.as_str(), "=" | ";" | "." | ","))
                    .find(|pair| matches!(pair[0].word.as_str(), "val" | "var" | "def" | "fun"))
                    .map(|pair| &pair[1])
                    .unwrap_or(&left[i - 1]);
                let mut rhs = &tail[1..];
                if word(rhs) == "{" {
                    rhs = &rhs[0].children
                }
                if !rhs.is_empty() {
                    if let Some([_, params]) =
                        left.windows(2).find(|pair| pair[0].id() == name.id())
                        && params.word == "("
                    {
                        self.arity
                            .insert(rhs[0].id(), args(&params.children).count());
                    }
                    self.definitions.entry(&name.word).or_default().push(rhs);
                }
            }
            self.scan(&t.children);
        }
    }

    fn resolve(&self, name: &Token, paths: &[PathBuf], owner: Option<&str>) -> Option<Expr<'a>> {
        self.resolve_call(name, paths, owner, None)
    }

    fn resolve_call(
        &self,
        name: &Token,
        paths: &[PathBuf],
        owner: Option<&str>,
        arity: Option<usize>,
    ) -> Option<Expr<'a>> {
        let candidates = self.definitions.get(name.word.as_str())?;
        // Scala scripts often assign a group builder to a local variable and
        // use the same method names on different builder classes.
        let owner = owner.map(|prefix| {
            self.definitions
                .get(prefix)
                .into_iter()
                .flatten()
                .filter(|rhs| {
                    rhs[0].file == name.file && rhs[0].offset < name.offset && word(rhs) == "new"
                })
                .max_by_key(|rhs| rhs[0].offset)
                .and_then(|rhs| rhs.get(1))
                .map_or(prefix, |class| class.word.as_str())
        });
        let mut local = candidates.iter().filter(|rhs| {
            let first = &rhs[0];
            let scoped = owner.map_or(first.file == name.file, |prefix| {
                paths[first.file].file_stem().is_some_and(|s| s == prefix)
            });
            scoped && arity.is_none_or(|n| self.arity.get(&first.id()).is_none_or(|m| n == *m))
        });
        match (local.next(), local.next()) {
            (Some(rhs), None) => Some(*rhs),
            (None, None) if candidates.len() == 1 => Some(candidates[0]),
            _ => None,
        }
    }
}

struct Builder<'a> {
    root: &'a Path,
    paths: &'a [PathBuf],
    index: Index<'a>,
    result: Imported,
    seen: HashSet<(usize, usize)>,
    active: HashSet<(usize, usize)>,
    notes: HashSet<(usize, usize, String)>,
    budget: usize,
}

impl Builder<'_> {
    fn note(&mut self, token: &Token, reason: &str) {
        if !self
            .notes
            .insert((token.file, token.line, format!("{} {reason}", token.word)))
        {
            return;
        }
        let path = format!("{}:{}", self.paths[token.file].display(), token.line);
        let element = &token.word;
        self.result
            .report
            .record(element, &path, Outcome::Unsupported(reason.into()));
        self.result.comments.push(bt_codegen::Manual {
            path: path.clone(),
            element: element.clone(),
            status: bt_codegen::Status::Todo,
            reason: format!("{path} ({element}) — {reason}"),
            file: None,
        });
    }

    // The index stores the token tail after "=". Stop at the next statement,
    // keeping multiline concatenations intact in Scala and Kotlin.
    fn initializer(rhs: Expr<'_>) -> Expr<'_> {
        let end = rhs
            .iter()
            .enumerate()
            .position(|(i, token)| {
                matches!(token.word.as_str(), ";" | ",")
                    || (i > 0
                        && token.line > rhs[i - 1].line
                        && !matches!(token.word.as_str(), "+" | ".")
                        && rhs[i - 1].word != "+")
            })
            .unwrap_or(rhs.len());
        &rhs[..end]
    }

    fn value(&self, expr: Expr<'_>) -> Option<String> {
        let mut value = String::new();
        self.append_value(expr, &mut value, 0, &mut 256)?;
        let value = value.replace("#{", "${");
        // Gatling EL and BreakTest only share simple variable references.
        for segment in value.split("${").skip(1) {
            if !bt_plan::template::is_name(segment.split_once('}')?.0) {
                return None;
            }
        }
        Some(value)
    }

    // Bound both cycles and repeated expansion of shared definitions.
    fn append_value(
        &self,
        expr: Expr<'_>,
        value: &mut String,
        depth: usize,
        remaining: &mut usize,
    ) -> Option<()> {
        if depth > 16 {
            return None;
        }
        for part in expr.split(|t| t.word == "+") {
            match part {
                [t] if t.literal.is_some() => value.push_str(t.literal.as_ref()?),
                [t] if t.word.parse::<u64>().is_ok() => value.push_str(&t.word),
                [t] => {
                    *remaining = remaining.checked_sub(1)?;
                    let rhs = self.index.resolve(t, self.paths, None)?;
                    self.append_value(Self::initializer(rhs), value, depth + 1, remaining)?;
                }
                _ => return None,
            }
        }
        Some(())
    }

    /// A named endpoint may have different values per environment. Preserve a
    /// configurable variable and point at the definitions instead of guessing.
    fn endpoint(&mut self, expr: Expr<'_>) -> Option<String> {
        if let Some(value) = self.value(expr) {
            return Some(value);
        }
        if expr.len() < 3
            || expr.len().is_multiple_of(2)
            || !expr.iter().enumerate().all(|(i, t)| {
                if i % 2 == 0 {
                    bt_plan::template::is_name(&t.word)
                } else {
                    t.word == "."
                }
            })
        {
            return None;
        }
        let name = expr.last()?;
        let definitions = self.index.definitions.get(name.word.as_str())?;
        let literals: Vec<_> = definitions
            .iter()
            .filter(|rhs| rhs[0].literal.is_some())
            .collect();
        if literals.len() != definitions.len() {
            return None;
        }
        if literals.len() == 1 {
            return self.value(Self::initializer(literals[0]));
        }
        let locations = literals
            .iter()
            .map(|rhs| format!("{}:{}", self.paths[rhs[0].file].display(), rhs[0].line))
            .collect::<Vec<_>>()
            .join(", ");
        let variable = format!("gatling_{}", name.word);
        self.note(
            name,
            &format!("Set {variable} for this environment. Alternatives at {locations}"),
        );
        self.result.plan["profiles"]["default"]["variables"][&variable] =
            "https://unresolved.invalid/".into();
        Some(format!("${{{variable}}}"))
    }

    fn feed(&mut self, call: &Call<'_>) -> Option<Value> {
        let expr = call.params;
        let source = match expr {
            [name] => self.index.resolve(name, self.paths, None)?,
            _ => expr,
        };
        let calls = chain(source);
        let first = calls.first()?;
        if !matches!(first.name.word.as_str(), "csv" | "tsv") {
            return None;
        }
        let name = self.value(first.params)?;
        let mut paths = self.paths.iter().filter(|p| {
            p.ends_with(&name)
                && matches!(p.extension().and_then(|e| e.to_str()), Some("csv" | "tsv"))
        });
        let path = paths.next()?;
        if paths.next().is_some() {
            return None;
        }
        let parts: Option<Vec<_>> = path
            .iter()
            .map(|p| p.to_str().filter(|part| !part.contains(['\\', ':'])))
            .collect();
        let target = format!("data/{}", parts?.join("/"));
        if !self.result.files.iter().any(|(file, _)| file == &target) {
            self.result
                .files
                .push((target.clone(), fs::read(self.root.join(path)).ok()?));
        }
        let mut csv = json!({"file":target,"onEnd":"stopUser"});
        if first.name.word == "tsv" {
            csv["delimiter"] = "\t".into()
        }
        for c in &calls[1..] {
            match c.name.word.as_str() {
                "queue" => {}
                "circular" => csv["onEnd"] = "recycle".into(),
                "random" | "shuffle" => {
                    csv["order"] = "random".into();
                    if c.name.word == "random" {
                        csv["onEnd"] = "recycle".into()
                    }
                    self.result.report.record(
                        "feed",
                        &name,
                        Outcome::Review(
                            "BreakTest shuffles rows. Review the sampling strategy.".into(),
                        ),
                    );
                }
                _ => self.note(c.name, "Review feeder options"),
            }
        }
        Some(json!({"csv":csv}))
    }

    fn steps(&mut self, expr: Expr<'_>) -> Vec<Value> {
        let Some(start) = expr.first() else {
            return vec![];
        };
        if self.active.len() >= 32 || self.budget == 0 || !self.active.insert(start.id()) {
            self.note(start, "Recursive or oversized chain left for review");
            return vec![];
        }
        self.budget -= 1;
        let calls = chain(expr);
        let mut steps = vec![];
        for (i, c) in calls.iter().enumerate() {
            let t = c.name;
            let problems = self.result.report.unsupported.len();
            match t.word.as_str() {
                "scenario" => continue,
                "inject" | "injectOpen" | "injectClosed" => break,
                "exitBlockOnFail" => {
                    self.note(t, "Restore exit-on-failure behavior for this block");
                    for arg in args(c.block.unwrap_or(c.params)) {
                        steps.extend(self.steps(arg))
                    }
                }
                "http" if method(&calls[i..]).is_some() => {
                    self.seen.insert(t.id());
                    steps.push(self.request(&calls[i..]));
                    break;
                }
                "exec" | "(" | "{" => {
                    let params = if i == 0 && matches!(t.word.as_str(), "(" | "{") {
                        &t.children[..]
                    } else {
                        c.params
                    };
                    for arg in args(params) {
                        steps.extend(self.steps(arg))
                    }
                }
                "group" | "repeat" => {
                    if let Some(block) = c.block {
                        let inner: Vec<_> = args(block).flat_map(|a| self.steps(a)).collect();
                        if t.word == "group" {
                            let name = self.value(c.params).unwrap_or_else(|| {
                                self.note(t, "Restore dynamic group name");
                                "Group".into()
                            });
                            steps.push(json!({"transaction":{"name":name,"steps":inner}}));
                        } else if let Some(count) = args(c.params)
                            .next()
                            .and_then(|a| self.value(a))
                            .and_then(|v| v.parse::<u32>().ok())
                            .filter(|n| *n > 0)
                        {
                            steps.push(json!({"repeat":{"count":count,"steps":inner}}));
                        } else {
                            self.note(t, "Restore repeat count. Body imported once");
                            steps.extend(inner);
                        }
                    } else {
                        self.note(t, "Restore controller body")
                    }
                }
                "pause" => {
                    let durations: Option<Vec<_>> = args(c.params).map(duration).collect();
                    match durations.as_deref() {
                        Some([one]) => steps.push(json!({"think":one})),
                        Some([min, max]) => {
                            steps.push(json!({"think":{"random":{"min":min,"max":max}}}))
                        }
                        _ => self.note(t, "Restore dynamic pause"),
                    }
                }
                "feed" => match self.feed(c) {
                    Some(step) => steps.push(step),
                    None => self.note(t, "Resolve custom feeder or missing/ambiguous CSV"),
                },
                _ => {
                    if i == 0
                        && calls.len() > 1
                        && self
                            .index
                            .definitions
                            .contains_key(calls[1].name.word.as_str())
                    {
                        continue;
                    }
                    if let Some(rhs) = self.index.resolve_call(
                        t,
                        self.paths,
                        i.checked_sub(1).map(|p| calls[p].name.word.as_str()),
                        Some(args(c.params).count()),
                    ) {
                        if !c.params.is_empty() {
                            self.note(t, "Bind helper arguments manually")
                        }
                        // Checks and headers may be added at the call site of a
                        // request builder, e.g. exec(Api.login.check(...)).
                        if word(rhs) == "http" {
                            let mut request = chain(rhs);
                            if method(&request).is_some() {
                                request.extend_from_slice(&calls[i + 1..]);
                                self.seen.insert(rhs[0].id());
                                steps.push(self.request(&request));
                                break;
                            }
                        }
                        steps.extend(self.steps(rhs));
                    } else {
                        self.note(t, "Translate custom action or unresolved chain")
                    }
                    continue;
                }
            }
            if self.result.report.unsupported.len() == problems {
                self.result.report.record(&t.word, "", Outcome::Converted);
            }
        }
        self.active.remove(&start.id());
        steps
    }

    fn flow(&mut self, name: &str, steps: Vec<Value>) -> String {
        let plan = &mut self.result.plan;
        let id = unique(slug(name), plan["flows"].as_object().unwrap());
        plan["flows"][&id] = json!({"name":name,"steps":steps,"onError":"continue"});
        self.result.report.flows += 1;
        id
    }
}

fn duration(expr: Expr<'_>) -> Option<String> {
    let number = expr.first()?.word.parse::<u64>().ok()?;
    let unit = match expr.last()?.word.as_str() {
        "millis" | "milliseconds" => "ms",
        "minute" | "minutes" => "m",
        "seconds" | "second" => "s",
        _ if expr.len() == 1 => "s",
        _ => return None,
    };
    Some(format!("{number}{unit}"))
}

fn method<'a>(calls: &'a [Call<'a>]) -> Option<&'a Call<'a>> {
    calls.iter().find(|c| {
        matches!(
            c.name.word.as_str(),
            "get" | "post" | "put" | "patch" | "delete" | "head" | "options"
        )
    })
}

/// Read a project without executing or compiling any of its sources.
pub fn read(root: &Path) -> Result<Imported, Error> {
    read_with_progress(root, crate::ImportProgress::SILENT)
}

pub(crate) fn read_with_progress(
    root: &Path,
    progress: crate::ImportProgress<'_>,
) -> Result<Imported, Error> {
    progress.stage("Finding Gatling source files");
    let mut paths = vec![];
    discover(root, &mut paths).map_err(|e| format!("{}: {e}", root.display()))?;
    paths.sort();
    for path in &mut paths {
        *path = path.strip_prefix(root).unwrap().to_owned();
    }
    let mut trees = vec![];
    let mut report = crate::Report {
        source_format: Some("gatling"),
        ..Default::default()
    };
    for (file, path) in paths.iter().enumerate() {
        progress.count("Checking Gatling files", file, paths.len());
        if matches!(
            path.extension().and_then(|e| e.to_str()),
            Some("csv" | "tsv")
        ) {
            continue;
        }
        let source =
            fs::read_to_string(root.join(path)).map_err(|e| format!("{}: {e}", path.display()))?;
        match syntax::parse(&source, file) {
            Ok(tokens) => trees.push(tokens),
            Err(error) => report.record(
                "source",
                &path.display().to_string(),
                Outcome::Unsupported(error),
            ),
        }
    }
    progress.count("Checking Gatling files", paths.len(), paths.len());
    progress.stage("Indexing Gatling sources");
    let mut index = Index::default();
    for tokens in &trees {
        index.scan(tokens)
    }
    if index.scenarios.is_empty() {
        return Err(
            "No Gatling scenario() declarations found in Scala, Java or Kotlin sources".into(),
        );
    }
    let name = root
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("Gatling");
    let plan = json!({
        "version":3, "name":name,
        "profiles":{"default":{"default":true,"http":{"followRedirects":true}}},
        "flows":{}, "tests":{}
    });
    let result = Imported {
        plan,
        files: vec![],
        comments: vec![],
        recording_links: vec![],
        report,
    };
    let mut b = Builder {
        root,
        paths: &paths,
        index,
        result,
        seen: HashSet::new(),
        active: HashSet::new(),
        notes: HashSet::new(),
        budget: 20000,
    };
    let bases: HashSet<_> = b.index.bases.iter().filter_map(|a| b.value(a)).collect();
    if bases.len() == 1 && b.index.bases.iter().all(|a| b.value(a).is_some()) {
        b.result.plan["profiles"]["default"]["http"]["baseUrl"] = json!(bases.iter().next());
    } else if b.index.requests.iter().any(|r| {
        method(&chain(r))
            .and_then(|m| b.value(m.params))
            .is_none_or(|url| !url.starts_with("http"))
    }) {
        b.note(
            &b.index.requests[0][0],
            "Set the profile base URL before running. No unique static base URL found",
        );
    }
    let mut flows = HashMap::new();
    let mut labels = HashSet::new();
    let scenarios = std::mem::take(&mut b.index.scenarios);
    let total = scenarios.len();
    progress.count("Converting Gatling scenarios", 0, total);
    for (i, scenario) in scenarios.into_iter().enumerate() {
        let mut name = b.value(&scenario[1].children).unwrap_or_else(|| {
            b.note(&scenario[0], "Restore dynamic scenario name");
            "Scenario".into()
        });
        if !labels.insert(name.clone()) {
            let base = name;
            name = (2..)
                .map(|n| format!("{base} {n}"))
                .find(|label| labels.insert(label.clone()))
                .unwrap();
        }
        let before = b.result.report.requests;
        let steps = b.steps(scenario);
        if before == b.result.report.requests {
            b.note(
                &scenario[0],
                "No resolved HTTP actions. Restore this scenario's custom steps",
            );
        }
        flows.insert(scenario[0].id(), b.flow(&name, steps));
        progress.count("Converting Gatling scenarios", i + 1, total);
    }
    progress.stage("Building workloads");
    b.tests(&flows);
    for expr in std::mem::take(&mut b.index.requests) {
        if !b.seen.contains(&expr[0].id()) {
            b.note(
                &expr[0],
                "Unlinked HTTP request. Check whether a scenario uses this helper",
            );
        }
    }
    Ok(b.result)
}
