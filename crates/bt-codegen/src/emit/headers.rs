//! Header sets: shared ones as constants, sets that build on others, and a request's own.
use super::Emitter;
use super::code::Code;
use super::names::templates;
use super::text::data_of;
use crate::ir::{self, Step};
use std::collections::{BTreeMap, BTreeSet};

/// Stable labels in first-use order, shared by every module and call in one import.
#[derive(Clone, Debug, Default)]
pub struct TraceGroups(std::cell::RefCell<BTreeMap<String, usize>>);

impl TraceGroups {
    fn number(&self, key: String) -> usize {
        let mut groups = self.0.borrow_mut();
        let next = groups.len() + 1;
        *groups.entry(key).or_insert(next)
    }
}

/// How imported requests replay recorded W3C trace context.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Traceparent {
    #[default]
    Recorded,
    Generate,
    Remove,
    Cancel,
}

impl ir::Plan {
    /// Ask only for request headers actually used by this plan, including inherited sets.
    pub fn traceparent(&self, ask: impl FnOnce() -> Traceparent) -> Traceparent {
        let has = |headers: &bt_plan::model::Map<String>| {
            headers
                .keys()
                .any(|k| k.eq_ignore_ascii_case("traceparent"))
        };
        let mut found = false;
        every_step(self, &mut |step| {
            if let Step::WsConnect(ws) = step {
                found |= ws
                    .options
                    .get("headers")
                    .and_then(|h| h.as_object())
                    .is_some_and(|h| h.keys().any(|k| k.eq_ignore_ascii_case("traceparent")));
            }
            if let Step::Request(r) = step {
                found |= has(&r.headers)
                    || r.use_headers
                        .iter()
                        .any(|key| self.shared.headers.get(key).is_some_and(has));
            }
        });
        if found { ask() } else { Traceparent::Recorded }
    }
}

impl Traceparent {
    pub fn check(self) -> Result<(), String> {
        if self == Self::Cancel {
            Err("Import cancelled.".into())
        } else {
            Ok(())
        }
    }

    /// The caller supplies lowercase names, after applying header-set overrides.
    pub fn rewrite(
        self,
        groups: &TraceGroups,
        headers: &mut bt_plan::model::Map<String>,
    ) -> Option<String> {
        if self == Self::Recorded {
            return None;
        }
        let value = headers.shift_remove("traceparent")?;
        let mut parts = value.trim().split('-');
        let trace = parts.nth(1).unwrap_or_default();
        let span = parts.next().unwrap_or_default();
        let valid = trace.len() == 32
            && trace.bytes().all(|b| b.is_ascii_hexdigit())
            && trace.bytes().any(|b| b != b'0');
        let legacy = valid
            && span.len() == 16
            && headers.get("request-id").is_some_and(|id| {
                id.trim()
                    .trim_end_matches('.')
                    .eq_ignore_ascii_case(&format!("|{trace}.{span}"))
            });
        if legacy {
            headers.shift_remove("request-id");
        }
        if self == Self::Remove {
            return None;
        }
        let group = if valid {
            trace.to_ascii_lowercase()
        } else {
            value
        };
        let flag = if legacy { ", true" } else { "" };
        let number = groups.number(group);
        Some(format!(r#"...vu.traceHeaders("trace{number}"{flag})"#))
    }
}

impl Emitter<'_> {
    /// `headers` of a request: its shared sets spread first, then its own. Sets named one after
    /// the other as a set that builds on them is written as that set.
    pub(super) fn headers(
        &self,
        sets: &[String],
        own: &bt_plan::model::Map<String>,
    ) -> Result<Option<Code>, String> {
        let mut members: Vec<(Option<String>, Code)> = Vec::new();
        let mut inlined = bt_plan::model::Map::new();
        for key in collapse(sets, &self.layers) {
            match self
                .header_sets
                .get(&key)
                .ok_or_else(|| format!("Unknown header set {key}"))?
            {
                // A set after an inlined one would change which header wins: inline it too.
                Some(constant) if inlined.is_empty() => {
                    members.push((None, Code::Text(format!("...{constant}"))))
                }
                _ => {
                    for part in self
                        .layers
                        .get(&key)
                        .cloned()
                        .unwrap_or_else(|| vec![key.clone()])
                    {
                        if let Some(set) = self.headers.get(&part) {
                            inlined.extend(lowercase(set));
                        }
                    }
                }
            }
        }
        inlined.extend(lowercase(own));
        if let Some(spread) = self
            .hints
            .traceparent
            .rewrite(&self.hints.trace_groups, &mut inlined)
        {
            members.push((None, Code::Text(spread)));
        }
        for (name, value) in &inlined {
            members.push((Some(name.clone()), Code::Text(self.text(value)?)));
        }
        Ok((!members.is_empty()).then_some(Code::Headers(members)))
    }
}

impl Emitter<'_> {
    /// The shared header sets as constants, in the plan's order with a set that builds on
    /// another after it. A set with a variable in it has no constant: it is written into its
    /// requests instead.
    pub(super) fn header_constants(&mut self, plan: &ir::Plan) -> Result<String, String> {
        let headers = self.headers;
        for (key, set) in headers {
            let mut inside = BTreeSet::new();
            templates(&data_of(set)?.to_string(), &mut inside);
            // Resolve these at the request site so overrides win and each call gets a new span.
            let tracing = self.hints.traceparent != Traceparent::Recorded
                && set.keys().any(|k| {
                    k.eq_ignore_ascii_case("traceparent") || k.eq_ignore_ascii_case("request-id")
                });
            let constant = (inside.is_empty() && !tracing).then(|| self.symbol(key, "headers"));
            self.header_sets.insert(key.clone(), constant);
        }
        self.layers = layers(plan, &self.header_sets);
        let mut constants = String::new();
        let mut order: Vec<&String> = Vec::new();
        for key in headers
            .keys()
            .filter(|key| self.header_sets[*key].is_some())
        {
            for part in self
                .layers
                .get(key)
                .map_or(std::slice::from_ref(key), Vec::as_slice)
            {
                if !order.contains(&part) {
                    order.push(part);
                }
            }
        }
        for key in order {
            let constant = self.header_sets[key].clone().unwrap();
            let mut members = Vec::new();
            if let Some(parent) = self
                .layers
                .get(key)
                .and_then(|chain| chain.iter().rev().nth(1))
            {
                members.push((
                    None,
                    Code::Text(format!("...{}", self.header_sets[parent].as_ref().unwrap())),
                ));
            }
            for (name, value) in lowercase(headers.get(key).unwrap_or(&Default::default())) {
                members.push((Some(name), Code::Text(self.text(&value)?)));
            }
            constants.push_str(&format!(
                "const {constant} = {};\n",
                Code::Headers(members).print(0, constant.len() + 9)
            ));
        }
        Ok(constants)
    }
}

/// Header names as they are written: lowercase. Later names win, as they do when sent.
fn lowercase(headers: &bt_plan::model::Map<String>) -> bt_plan::model::Map<String> {
    let mut out = bt_plan::model::Map::new();
    for (name, value) in headers {
        out.insert(name.to_ascii_lowercase(), value.clone());
    }
    out
}

/// Every step of the plan's flows and shared transactions, disabled ones too.
fn every_step<'a>(plan: &'a ir::Plan, visit: &mut dyn FnMut(&'a Step)) {
    let flows = plan
        .flows
        .values()
        .flat_map(|flow| [&flow.setup, &flow.teardown, &flow.steps]);
    let shared = plan.shared.transactions.values().map(|f| &f.steps);
    for steps in flows.chain(shared) {
        for step in steps {
            step.walk(visit);
        }
    }
}

/// Header sets that build on others: X is written as `{ ...Y, own }` when every request that
/// names X names Y right before it, after everything Y builds on. The result holds such a set
/// with the sets it is made of, itself last; a set on its own is not in it.
fn layers(
    plan: &ir::Plan,
    constants: &BTreeMap<String, Option<String>>,
) -> BTreeMap<String, Vec<String>> {
    let mut lists: Vec<Vec<String>> = Vec::new();
    every_step(plan, &mut |step| {
        if let Step::Request(request) = step
            && !request.use_headers.is_empty()
        {
            lists.push(request.use_headers.clone());
        }
    });
    let uses = |set: &str| {
        lists
            .iter()
            .flat_map(|list| {
                list.iter()
                    .enumerate()
                    .filter(|(_, s)| s.as_str() == set)
                    .map(|(at, _)| (list.clone(), at))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
    };
    fn resolve(
        set: &str,
        constants: &BTreeMap<String, Option<String>>,
        uses: &dyn Fn(&str) -> Vec<(Vec<String>, usize)>,
        done: &mut BTreeMap<String, Vec<String>>,
        busy: &mut BTreeSet<String>,
    ) -> Vec<String> {
        if let Some(chain) = done.get(set) {
            return chain.clone();
        }
        let found = uses(set);
        let before: BTreeSet<Option<&String>> = found
            .iter()
            .map(|(list, at)| at.checked_sub(1).map(|i| &list[i]))
            .collect();
        let mut chain = vec![set.to_owned()];
        if let (true, Some(Some(parent))) = (before.len() == 1, before.first())
            && parent.as_str() != set
            && constants.get(*parent).is_some_and(Option::is_some)
            && constants.get(set).is_some_and(Option::is_some)
            && busy.insert(set.to_owned())
        {
            let mut longer = resolve(parent, constants, uses, done, busy);
            longer.push(set.to_owned());
            // Every use names the whole chain, so the set can stand for it.
            if found.iter().all(|(list, at)| {
                *at + 1 >= longer.len() && list[at + 1 - longer.len()..=*at] == longer[..]
            }) {
                chain = longer;
            }
            busy.remove(set);
        }
        done.insert(set.to_owned(), chain.clone());
        chain
    }
    let mut done = BTreeMap::new();
    for set in constants.keys() {
        resolve(set, constants, &uses, &mut done, &mut BTreeSet::new());
    }
    done.into_iter()
        .filter(|(_, chain)| chain.len() > 1)
        .collect()
}

/// A request's sets with every run that a set builds on written as that set.
fn collapse(names: &[String], layers: &BTreeMap<String, Vec<String>>) -> Vec<String> {
    let mut out = Vec::new();
    let mut end = names.len();
    while end > 0 {
        let set = &names[end - 1];
        let length = layers
            .get(set)
            .filter(|chain| chain.len() <= end && names[end - chain.len()..end] == chain[..])
            .map_or(1, Vec::len);
        out.push(set.clone());
        end -= length;
    }
    out.reverse();
    out
}
