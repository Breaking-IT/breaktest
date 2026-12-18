//! A simulation's setUp lists populations, not every scenario in the project.
//! Follow references to the original scenario tokens, keeping declaration
//! identity even when several scenarios share a display name.
use super::{Builder, Expr, HashMap, Outcome, Token, args, json, slug, unique, word};

type Flows = HashMap<(usize, usize), String>;

impl Builder<'_> {
    pub(super) fn tests(&mut self, flows: &Flows) {
        for setup in std::mem::take(&mut self.index.setups) {
            let start = &setup[0];
            let file = &self.paths[start.file];
            let path = format!("{}:{}", file.display(), start.line);
            let name = file.file_stem().unwrap_or_default().to_string_lossy();
            let mut workloads = vec![];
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
                    self.note(start,&format!(
                        "Runtime scenario choice. Using {first} as a placeholder. Restore selection among {choices}"
                    ));
                }
                workloads.push(json!({"flow":first,"loops":1}));
            }
            if workloads.is_empty() {
                continue;
            }
            let tests = &mut self.result.plan["tests"];
            let id = unique(slug(&name), tests.as_object().unwrap());
            tests[id] = json!({"duration":"1m","flows":workloads});
            let reason = "One user and one iteration per population. Review injection, protocol settings and assertions.";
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
