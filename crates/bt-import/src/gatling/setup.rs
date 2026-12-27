//! A simulation's setUp lists populations, not every scenario in the project.
//! Follow references to the original scenario tokens, keeping declaration
//! identity even when several scenarios share a display name.
use super::{Builder, Expr, HashMap, Outcome, Token, args, json, slug, unique, word};
use std::time::Duration;

type Flows = HashMap<(usize, usize), String>;

impl Builder<'_> {
    pub(super) fn tests(&mut self, flows: &Flows) {
        for setup in std::mem::take(&mut self.index.setups) {
            let start = &setup[0];
            let file = &self.paths[start.file];
            let path = format!("{}:{}", file.display(), start.line);
            let name = file.file_stem().unwrap_or_default().to_string_lossy();
            // The scanner retains the rest of the file. Follow only the
            // consecutive calls belonging to this setUp, never later statements.
            let mut tail = &setup[2..];
            let mut unsupported = false;
            while let [dot, method, rest @ ..] = tail {
                if dot.word != "." {
                    break;
                }
                if !matches!(method.word.as_str(), "protocols" | "assertions")
                    || !matches!(word(rest), "(" | "{")
                {
                    self.note(method, &format!(
                        "Unsupported setUp modifier {}. One user and one iteration per flow are placeholders. Restore the workload before running",
                        method.word
                    ));
                    unsupported = true;
                    break;
                }
                tail = &rest[1..];
            }
            let mut workloads = vec![];
            let mut placeholders = std::collections::HashSet::new();
            let mut longest_schedule = Duration::ZERO;
            for population in args(&setup[1].children) {
                let mut candidates = vec![];
                self.population(population, flows, &mut candidates, 0);
                let Some(first) = candidates.first() else {
                    self.note(
                        start,
                        "Could not resolve a setUp population. Link its scenario manually",
                    );
                    continue;
                };
                if candidates.len() > 1 {
                    let choices = candidates.join(", ");
                    let placeholder = if unsupported {
                        "Keeping each flow as a placeholder".to_owned()
                    } else {
                        format!("Using {first} as a placeholder")
                    };
                    self.note(start, &format!(
                        "Runtime scenario choice. {placeholder}. Restore selection among {choices}"
                    ));
                }
                if unsupported {
                    for flow in candidates {
                        if placeholders.insert(flow.clone()) {
                            workloads.push(json!({"flow":flow,"loops":1}));
                        }
                    }
                    continue;
                }
                if let Some((entries, end)) = self.injection(first, population, 0) {
                    longest_schedule = longest_schedule.max(end);
                    workloads.extend(entries);
                } else {
                    workloads.push(json!({"flow":first,"loops":1}));
                    self.note(&population[0], &format!(
                        "Unsupported injection for {first}. One user and one iteration are placeholders. Restore the workload before running"
                    ));
                }
            }
            if workloads.is_empty() {
                continue;
            }
            // A burst and a subsequent ramp may share one flow. Workload
            // names must remain unique even when scenario labels collide.
            let mut used = std::collections::HashSet::new();
            for entry in &mut workloads {
                let id = entry["flow"].as_str().unwrap();
                let label = self.result.plan["flows"][id]["name"].as_str().unwrap_or(id);
                let mut name = label.to_owned();
                let mut n = 1;
                while !used.insert(name.clone()) {
                    n += 1;
                    name = format!("{label} ({n})");
                }
                if n > 1 {
                    entry["name"] = json!(name);
                }
            }
            let tests = &mut self.result.plan["tests"];
            let id = unique(slug(&name), tests.as_object().unwrap());
            // Keep the original one-minute allowance for the last user to finish.
            let duration = bt_plan::duration::format(longest_schedule + Duration::from_secs(60));
            tests[id] = json!({"duration":duration,"flows":workloads});
            let reason = "Review the test duration, protocol settings and assertions. Allow more than one minute after injection for longer journeys.";
            self.result
                .report
                .record("setUp", &path, Outcome::Review(reason.into()));
        }
    }

    fn population(&self, expr: Expr<'_>, flows: &Flows, out: &mut Vec<String>, depth: usize) {
        if depth >= 24 || expr.is_empty() {
            return;
        }
        let mut body = expr;
        if word(body) == "{" {
            body = &body[0].children;
            // A Scala setup block may declare locals before the population.
            if let Some(i) = body.windows(2).position(|p| {
                p[0].word == "."
                    && matches!(p[1].word.as_str(), "inject" | "injectOpen" | "injectClosed")
            }) {
                let mut from = i.saturating_sub(1);
                if body[from].word == "(" {
                    from = from.saturating_sub(1)
                }
                while from >= 2 && body[from - 1].word == "." {
                    from -= 2
                }
                body = &body[from..i];
            }
        }
        let Some(first) = body.first() else { return };
        if let Some(id) = flows.get(&first.id()) {
            if !out.contains(id) {
                out.push(id.clone())
            }
            return;
        }
        // Only examine the match expression, never subsequent declarations.
        if let Some([_, block]) = body
            .windows(2)
            .take_while(|p| p[0].word != "=" && p[0].word != ";")
            .find(|p| p[0].word == "match" && p[1].word == "{")
        {
            self.branches(&block.children, flows, out, depth + 1);
            return;
        }
        let (owner, symbol) = match body {
            [owner, dot, symbol, ..]
                if dot.word == "."
                    && !matches!(
                        symbol.word.as_str(),
                        "inject" | "injectOpen" | "injectClosed" | "protocols"
                    ) =>
            {
                (Some(owner.word.as_str()), symbol)
            }
            _ => (None, first),
        };
        if let Some(rhs) = self.index.resolve(symbol, self.paths, owner) {
            // Builder methods often declare feeders before returning a scenario.
            let result = if matches!(word(rhs), "val" | "var" | "private") {
                let Some(i) = rhs.iter().position(|t| flows.contains_key(&t.id())) else {
                    return;
                };
                &rhs[i..]
            } else {
                rhs
            };
            self.population(result, flows, out, depth + 1);
        }
    }

    fn branches(&self, body: &[Token], flows: &Flows, out: &mut Vec<String>, depth: usize) {
        for branch in body.split(|t| t.word == "case").skip(1) {
            if let Some(i) = branch.iter().position(|t| t.word == "=>") {
                self.population(&branch[i + 1..], flows, out, depth);
            }
        }
    }
}
