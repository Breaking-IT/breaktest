//! Emit native tests only when the protocol converter can prove the k6
//! options have the same meaning as the runtime adapter in WORKLOADS.
use super::options::Lit;
use bt_plan::ts_syntax::{property, quote};

pub(super) struct Tests {
    pub code: String,
    pub batch: u64,
}

fn fields(value: &Lit, allowed: &[&str]) -> Option<()> {
    let Lit::Obj(items) = value else { return None };
    let mut keys = std::collections::HashSet::new();
    items
        .iter()
        .all(|(k, _, _)| allowed.contains(&k.as_str()) && keys.insert(k))
        .then_some(())
}

fn count(value: &Lit, key: &str, default: u64) -> Option<u64> {
    match value.get(key) {
        None => Some(default),
        Some(n) => n.count(1.0),
    }
}

pub(super) fn native(options: &Lit, export: &str) -> Option<Tests> {
    fields(
        options,
        &[
            "vus",
            "duration",
            "iterations",
            "scenarios",
            "batch",
            "batchPerHost",
            "thresholds",
            "discardResponseBodies",
            "insecureSkipTLSVerify",
        ],
    )?;
    if !options.is_literal() {
        return None;
    }
    if let Some(thresholds) = options.get("thresholds") {
        fields(thresholds, &[])?;
    }
    let batch = count(options, "batch", 20)?;
    if count(options, "batchPerHost", batch)? < batch {
        return None;
    }
    let mut tests = Vec::new();
    let mut add = |name: &str, duration: &str, users: u64, loops: Option<u64>| {
        let loops = loops.map(|n| format!(" loops: {n},")).unwrap_or_default();
        tests.push(format!(
            "    {}: {{\n      duration: {},\n      flows: [\n        {{ flow: {export},{loops} stages: [{{ users: {users} }}] }},\n      ],\n    }},",
            property(name), quote(duration)
        ));
    };
    if let Some(iterations) = options.get("iterations") {
        if options.get("scenarios").is_some()
            || options.get("duration").is_some()
            || count(options, "vus", 1)? != 1
        {
            return None;
        }
        add("default", "10m", 1, Some(iterations.count(1.0)?));
    } else if let Some(scenarios) = options.get("scenarios") {
        let Lit::Obj(items) = scenarios else {
            return None;
        };
        let mut keys = std::collections::HashSet::new();
        for (name, scenario, _) in items {
            if name == "__proto__" || !keys.insert(name) {
                return None;
            }
            fields(scenario, &["executor", "duration", "vus"])?;
            if scenario.get("executor")?.str()? != "constant-vus" {
                return None;
            }
            add(
                name,
                scenario.get("duration")?.str()?,
                scenario.get("vus")?.count(1.0)?,
                None,
            );
        }
    } else {
        let duration = match options.get("duration") {
            Some(d) => d.str().filter(|s| !s.is_empty())?,
            None => "30s",
        };
        add("default", duration, count(options, "vus", 1)?, None);
    }
    Some(Tests {
        code: format!("{{\n{}\n  }}", tests.join("\n")),
        batch,
    })
}
