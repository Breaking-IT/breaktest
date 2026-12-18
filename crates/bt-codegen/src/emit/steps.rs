//! Steps as statements.
use super::code::{Code, INDENT, line, one_line};
use super::controllers::padded;
use super::names::vars_member;
use super::text::{data_of, optional};
use super::{Emitter, Status, VARS, runs_with_vars, vars_block};
use crate::ir::{self, Step};
use bt_plan::template::Segment;
use bt_plan::ts_syntax::quote;
use serde::Serialize;
use serde_json::Value;

/// A plan duration (`5s`, `250ms`) in milliseconds.
pub(super) fn millis(text: &str) -> Option<u128> {
    bt_plan::duration::parse(text).ok().map(|d| d.as_millis())
}

/// A rate such as `120/min` as milliseconds between passes.
fn gap(rate: &str) -> Option<f64> {
    let (count, unit) = rate.trim().split_once('/')?;
    let count: f64 = count.trim().parse().ok().filter(|n: &f64| *n > 0.0)?;
    let unit = match unit.trim() {
        "s" => 1_000.0,
        "min" | "m" => 60_000.0,
        "h" => 3_600_000.0,
        _ => return None,
    };
    Some(unit / count)
}
/// What a step is, for a comment about it.
pub(super) fn describe(step: &Step) -> (String, String) {
    let kind = step.kind();
    let name = match step {
        Step::Disabled(inner) => return describe(inner),
        Step::Request(r) => r.name.as_deref(),
        Step::Transaction(t) => Some(t.name.as_str()),
        Step::Background(b) => Some(b.name.as_str()),
        Step::Group(g) => Some(g.name.as_str()),
        Step::Sample(s) => Some(s.name.as_str()),
        Step::RecordSample(s) => Some(s.name.as_str()),
        _ => None,
    };
    match step {
        // An import writes an element that is not in the plan (disabled, or not converted) as an
        // empty disabled group that says what it was and why.
        Step::Group(group) if group.steps.is_empty() => (
            group
                .name
                .split_whitespace()
                .next()
                .unwrap_or("group")
                .to_owned(),
            group.name.clone(),
        ),
        Step::Request(r) => {
            let target = r.url.as_deref().or(r.path.as_deref()).unwrap_or("");
            let method = r.method.as_deref().unwrap_or("GET");
            (
                "request".into(),
                format!(
                    "request {}",
                    name.map(|n| format!("\"{n}\""))
                        .unwrap_or_else(|| format!("{method} {target}"))
                ),
            )
        }
        _ => (
            kind.to_owned(),
            name.map(|n| format!("{kind} \"{n}\""))
                .unwrap_or_else(|| kind.to_owned()),
        ),
    }
}

/// The settings that are set, as options written as their data.
fn set_options(
    options: &mut Vec<(Option<String>, Code)>,
    settings: impl IntoIterator<Item = (&'static str, Option<Value>)>,
) {
    for (key, option) in settings {
        if let Some(option) = option {
            options.push((Some(key.to_owned()), Code::Text(option.to_string())));
        }
    }
}

impl Emitter<'_> {
    /// A pause of `delay`.
    pub(super) fn sleep<T: Serialize>(
        &self,
        delay: &T,
        out: &mut String,
        depth: usize,
    ) -> Result<(), String> {
        let delay = self.value(delay)?.print(0, depth * 4 + 15);
        line(out, depth, &format!("await vu.sleep({delay});"));
        Ok(())
    }

    pub(super) fn steps(
        &self,
        steps: &[Step],
        out: &mut String,
        depth: usize,
    ) -> Result<(), String> {
        for step in steps {
            let mut code = String::new();
            self.step(step, &mut code, depth)?;
            for comment in self.pending.take() {
                line(
                    out,
                    depth,
                    &format!("// {}{}", Status::Todo.marker(), one_line(&comment)),
                );
            }
            out.push_str(&code);
        }
        Ok(())
    }

    fn step(&self, step: &Step, out: &mut String, depth: usize) -> Result<(), String> {
        if let Step::Disabled(inner) = step {
            let (mut element, mut what) = describe(inner);
            let group = match inner.as_ref() {
                Step::Group(group) => Some(group),
                _ => None,
            };
            let imported = group.is_some_and(|g| g.name.ends_with(", disabled"));
            let empty = group.is_some_and(|g| g.steps.is_empty());
            if let (true, Some(group)) = (imported, group) {
                what = group.name.clone();
                element = what
                    .split_whitespace()
                    .next()
                    .unwrap_or("group")
                    .to_string();
            }
            self.mark(
                out,
                depth,
                Status::LeftOut,
                &element,
                &if empty || imported {
                    what
                } else {
                    format!("{what}, disabled")
                },
            );
            if empty {
                return Ok(());
            }
            let checkpoint = self.checkpoint();
            let mut code = String::new();
            match group.filter(|_| imported) {
                Some(group) => {
                    let steps = &group.steps;
                    if steps.len() > 1 {
                        line(&mut code, 0, "{");
                    }
                    for child in steps {
                        self.step(child, &mut code, usize::from(steps.len() > 1))?;
                    }
                    if steps.len() > 1 {
                        line(&mut code, 0, "}");
                    }
                }
                None => self.step(inner, &mut code, 0)?,
            }
            // Keep guidance in the disabled code without counting it as active manual work.
            self.rewind(checkpoint);
            if !code.trim().is_empty() {
                line(out, depth, "{ // bt:off");
                for part in code.lines() {
                    line(out, depth, &format!("// {part}"));
                }
                line(out, depth, "}");
            }
            return Ok(());
        }
        match step {
            Step::Disabled(_) => unreachable!("handled above"),
            Step::Request(request) => self.request(request)?.statement(out, depth),
            Step::UdpSend(udp)
            | Step::UdpReceive(udp)
            | Step::WsConnect(udp)
            | Step::WsSend(udp)
            | Step::WsReceive(udp)
            | Step::WsClose(udp) => {
                let mut options = Vec::new();
                for (key, value) in &udp.options {
                    let code = match (key.as_str(), value.as_str()) {
                        ("port" | "bindPort", Some(raw)) => {
                            Code::Text(format!("Number({})", self.text(raw)?))
                        }
                        ("timeout", Some(raw)) if raw.contains("${") => {
                            let ms = raw.strip_suffix("ms").unwrap_or(raw);
                            Code::Text(format!("`${{Number({})}}ms`", self.text(ms)?))
                        }
                        ("payload", Some(raw)) if udp.hex_payload => {
                            let payload = self.text(raw)?;
                            Code::Text(format!(
                                "((hex: string) => {{\n    if (!/^(?:[0-9a-f]{{2}})*$/i.test(hex)) {{\n        throw new Error(\"Invalid hex payload\");\n    }}\n    return Uint8Array.from(hex.match(/../g) ?? [], pair => parseInt(pair, 16));\n}})({payload})"
                            ))
                        }
                        ("headers", _)
                            if self.hints.traceparent != super::Traceparent::Recorded
                                && matches!(step, Step::WsConnect(_))
                                && value.is_object() =>
                        {
                            let headers =
                                serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
                            let Some(headers) = self.headers(&[], &headers)? else {
                                continue;
                            };
                            headers
                        }
                        // Header names are always quoted, as in a request's headers.
                        ("headers", _) if value.is_object() => match self.value(value)? {
                            Code::Object(members) => Code::Headers(members),
                            other => other,
                        },
                        _ => self.value(value)?,
                    };
                    options.push((Some(key.clone()), code));
                }
                let options = Code::Object(options).print(0, depth * 4 + 18);
                line(out, depth, &format!("await vu.{}({options});", step.kind()));
            }
            Step::Think(think) => self.sleep(think, out, depth)?,
            Step::Transaction(transaction) => self.transaction(transaction, out, depth)?,
            Step::Parallel(parallel) => {
                let children = &parallel.steps;
                line(out, depth, "await vu.parallel([");
                // A branch of one request is the request, written in the array: the block
                // starts it. A branch of more is a callback.
                for child in children {
                    let single = match child {
                        Step::Request(request) => Some(request),
                        _ => None,
                    };
                    let checkpoint = self.checkpoint();
                    match single.map(|request| self.request(request)).transpose()? {
                        Some(request) if request.alone() => line(
                            out,
                            depth + 1,
                            &format!("{},", request.parallel_call(depth + 1)),
                        ),
                        _ => {
                            // Written again below, as a callback: noted once.
                            self.rewind(checkpoint);
                            line(out, depth + 1, "async () => {");
                            self.nested(None, Some(false), || {
                                self.steps(std::slice::from_ref(child), out, depth + 2)
                            })?;
                            line(out, depth + 1, "},");
                        }
                    }
                }
                // A plan runs at most 100 branches at once; TypeScript has no limit unless given.
                match parallel.max_concurrency {
                    Some(limit) => line(out, depth, &format!("], {{ concurrency: {limit} }});")),
                    None if children.len() > 100 => line(out, depth, "], { concurrency: 100 });"),
                    None => line(out, depth, "]);"),
                }
            }
            Step::Auth(rules) => {
                for rule in rules {
                    let rule = self.data(&data_of(rule)?)?;
                    let call = rule.print(0, depth * INDENT.len() + "vu.auth.add(".len());
                    line(out, depth, &format!("vu.auth.add({call});"));
                }
            }
            Step::Set(values) => {
                for (key, v) in values {
                    line(
                        out,
                        depth,
                        &format!("{} = {};", vars_member(key), self.text(v)?),
                    );
                }
            }
            Step::Script(script) => match script.inline.as_deref() {
                Some(code)
                    // A call of the flow's API (`vu`, the `cookies` global), written as it is.
                    if (code.starts_with("await vu.")
                        || code.starts_with("cookies.set(")
                        || code.starts_with("cookies.delete("))
                        && bt_plan::typescript::standalone_expression(
                            code,
                            &["vu", "Uint8Array", "TextEncoder", "cookies"],
                        ) =>
                {
                    line(out, depth, code);
                }
                Some(code) if runs_with_vars(code) => vars_block(out, depth, code),
                Some(code) => line(
                    out,
                    depth,
                    &self.flag(
                        Status::Todo,
                        "script",
                        "translate this script; it is not valid TypeScript",
                        Some(code),
                    ),
                ),
                None => {
                    let (element, what) = self.script(script);
                    self.mark(
                        out,
                        depth,
                        Status::Todo,
                        &element,
                        &format!("translate {what}; it ran here"),
                    );
                }
            },
            Step::Sample(sample) => {
                let name = self.text(&sample.name)?;
                let what = match sample.script.inline.as_deref() {
                    Some(code) => {
                        line(out, depth, &self.flag(Status::Todo, "sample", "translate this script sampler; until then it fails here as a transaction named after it, and the flow goes on", Some(code)));
                        format!("the script sampler {}", sample.name)
                    }
                    None => {
                        let (element, what) = self.script(&sample.script);
                        self.mark(out, depth, Status::Todo, &element, &format!("translate {what}; until then it fails here as a transaction named after it, and the flow goes on"));
                        what
                    }
                };
                line(
                    out,
                    depth,
                    &format!("await vu.transaction({name}, async () => {{"),
                );
                line(
                    out,
                    depth + 1,
                    &format!(
                        "throw new Error({});",
                        quote(&format!("not translated: {what}"))
                    ),
                );
                line(
                    out,
                    depth,
                    "}).catch((error: unknown) => vu.log.warn(String(error)));",
                );
            }
            Step::RecordSample(sample) => {
                let name = self.text(&sample.name)?;
                line(
                    out,
                    depth,
                    &format!(
                        "vu.sample({name}, {}, {}, {{ status: {} }});",
                        sample.response_time_ms, sample.successful, sample.status
                    ),
                );
            }
            Step::Repeat(repeat) => {
                line(
                    out,
                    depth,
                    &format!(
                        "for (let repeatIndex = 0; repeatIndex < Number({}); repeatIndex++) {{",
                        self.value(&repeat.count)?.print(0, 0)
                    ),
                );
                if let Some(index) = &repeat.index {
                    line(
                        out,
                        depth + 1,
                        &format!("{} = String(repeatIndex);", vars_member(index)),
                    );
                }
                self.nested(None, Some(true), || {
                    self.steps(&repeat.steps, out, depth + 1)
                })?;
                line(out, depth, "}");
            }
            Step::If(branch) => {
                let (condition, script) = self.condition(&branch.condition, out, depth, "if");
                let inner = depth + usize::from(script);
                if script {
                    line(out, depth, "{");
                    line(out, inner, VARS);
                }
                line(out, inner, &format!("if ({condition}) {{"));
                self.steps(&branch.then, out, inner + 1)?;
                if !branch.otherwise.is_empty() {
                    line(out, inner, "} else {");
                    self.steps(&branch.otherwise, out, inner + 1)?;
                }
                line(out, inner, "}");
                if script {
                    line(out, depth, "}");
                }
            }
            Step::While(looping) => {
                let (condition, script) = self.condition(&looping.condition, out, depth, "while");
                let inner = depth + usize::from(script);
                if script {
                    line(out, depth, "{");
                    line(out, inner, VARS);
                }
                match looping.max_iterations {
                    Some(most) => line(
                        out,
                        inner,
                        &format!(
                            "for (let whileIndex = 0; whileIndex < {most} && ({condition}); whileIndex++) {{"
                        ),
                    ),
                    None => line(out, inner, &format!("while ({condition}) {{")),
                }
                self.nested(None, Some(true), || {
                    self.steps(&looping.steps, out, inner + 1)
                })?;
                line(out, inner, "}");
                if script {
                    line(out, depth, "}");
                }
            }
            Step::ForEach(each) => {
                let target = vars_member(&each.variable);
                let list = match &each.items {
                    ir::ForEachItems::List(items) => Some(format!(
                        "[{}]",
                        items
                            .iter()
                            .map(|item| Ok(self.value(item)?.print(0, 0)))
                            .collect::<Result<Vec<_>, String>>()?
                            .join(", ")
                    )),
                    ir::ForEachItems::Variable(text) => {
                        match bt_plan::template::parse(text).as_deref() {
                            // The values an extractor with `which: "all"` gave, as a list.
                            Ok([Segment::Variable(name)]) => {
                                Some(format!("[{} ?? []].flat()", self.read(name)))
                            }
                            _ => None,
                        }
                    }
                };
                let list = match list {
                    Some(list) => list,
                    None => {
                        let items = data_of(&each.items)?;
                        self.mark(out, depth, Status::Todo, "forEach", &format!("loop over the values of `{}`, which is no list of values; the loop runs over none", one_line(&items.to_string())));
                        "[] as string[]".into()
                    }
                };
                line(out, depth, &format!("for (const item of {list}) {{"));
                line(out, depth + 1, &format!("{target} = item;"));
                self.nested(None, Some(true), || self.steps(&each.steps, out, depth + 1))?;
                line(out, depth, "}");
            }
            Step::Group(group) => {
                line(out, depth, &format!("// {}", one_line(&group.name)));
                self.nested(Some(&group.name), None, || {
                    self.steps(&group.steps, out, depth)
                })?;
            }
            Step::Call(key) => {
                let current = self.fragment.borrow().clone();
                match self.fragments.get(key) {
                    None => self.mark(out, depth, Status::Todo, "call", &format!("call the shared steps `{key}`, which the plan does not have (a Module Controller whose target was not found); left out")),
                    Some(_) if current.is_some_and(|from| self.cyclic.contains(&(from, key.to_owned()))) => {
                        self.mark(out, depth, Status::LeftOut, "call", &format!("the call of `{key}`: it calls back to here, so it would never end"))
                    }
                    Some(function) => line(out, depth, &format!("await {function}(vu);")),
                }
            }
            Step::Csv(csv) => self.csv(csv, out, depth)?,
            Step::Counter(counter) => self.counter(counter, out, depth)?,
            Step::Random(random) => {
                let variable = &random.variable;
                let (min, max) = (random.min, random.max);
                if let Some(seed) = random.seed {
                    self.mark(out, depth, Status::Approximated, "random", &format!("the random variable \"{variable}\" is drawn with Math.random(); the seed {seed} is not used"));
                }
                let draw = format!(
                    "String({min} + Math.floor(Math.random() * {}))",
                    (max - min).max(0) + 1
                );
                line(
                    out,
                    depth,
                    &format!(
                        "{} = {};",
                        vars_member(variable),
                        padded(draw, random.format.as_deref())
                    ),
                );
            }
            Step::Background(background) => {
                let name = &background.name;
                let mut options = vec![(Some("key".to_owned()), Code::Text(quote(name)))];
                let settings = [
                    ("onIterationEnd", optional(&background.on_iteration_end)?),
                    ("ifRunning", optional(&background.if_running)?),
                    ("onError", optional(&background.on_error)?),
                    ("onTestEnd", optional(&background.on_test_end)?),
                ];
                set_options(&mut options, settings);
                line(
                    out,
                    depth,
                    &format!(
                        "await vu.background({}, async (vu) => {{",
                        Code::Object(options).print(0, depth * 4 + 22)
                    ),
                );
                self.nested(Some(name), Some(false), || {
                    self.steps(&background.steps, out, depth + 1)
                })?;
                line(out, depth, "});");
            }
            Step::Retry(retry) => {
                let mut options = vec![(
                    Some("times".to_owned()),
                    Code::Text(retry.times.to_string()),
                )];
                match &retry.wait {
                    Some(ir::RetryWait::Fixed(wait)) => options.push((
                        Some("wait".into()),
                        Code::Text(quote(data_of(wait)?.as_str().unwrap_or_default())),
                    )),
                    Some(other) => self.mark(
                        out,
                        depth,
                        Status::LeftOut,
                        "retry",
                        &format!(
                            "the random wait {} between attempts: `vu.retry` waits a fixed time",
                            data_of(other)?
                        ),
                    ),
                    None => {}
                }
                let settings = [
                    ("backoff", optional(&retry.backoff)?),
                    ("report", optional(&retry.report)?),
                ];
                set_options(&mut options, settings);
                line(
                    out,
                    depth,
                    &format!(
                        "await vu.retry({}, async () => {{",
                        Code::Object(options).print(0, depth * 4 + 17)
                    ),
                );
                self.nested(None, Some(false), || {
                    self.steps(&retry.steps, out, depth + 1)
                })?;
                line(out, depth, "});");
            }
            Step::Stop(stop) => match stop {
                ir::Stop::Iteration => line(out, depth, "vu.stop(\"iteration\");"),
                ir::Stop::User => line(out, depth, "vu.stop(\"user\");"),
                ir::Stop::Test => line(out, depth, "vu.stop(\"test\");"),
                ir::Stop::Next if self.direct.get() => line(out, depth, "continue;"),
                ir::Stop::Loop if self.direct.get() => line(out, depth, "break;"),
                // With no loop around it, the next pass is the user's next iteration.
                ir::Stop::Next if self.loops.get() == 0 => {
                    line(out, depth, "vu.stop(\"iteration\");")
                }
                ir::Stop::Next | ir::Stop::Loop => {
                    let next = matches!(stop, ir::Stop::Next);
                    self.mark(out, depth, Status::Todo, "stop", &format!(
                        "JMeter {} the loop around here (Flow Control Action `{}`); a `{}` cannot reach that loop from inside this callback: left out",
                        if next { "goes on with the next pass of" } else { "ends" },
                        if next { "next" } else { "loop" },
                        if next { "continue" } else { "break" }
                    ))
                }
            },
            Step::TimeBox(timebox) => {
                let duration = data_of(&timebox.duration)?
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                let ms = millis(&duration).ok_or("Invalid timeBox duration")?;
                self.mark(out, depth, Status::Approximated, "timeBox", &format!("JMeter's Runtime Controller ran these steps again and again for {duration} and stopped a running one at the end; here they repeat until {duration} has passed, and a running step finishes"));
                line(
                    out,
                    depth,
                    &format!("for (const until = Date.now() + {ms}; Date.now() < until; ) {{"),
                );
                self.nested(None, Some(true), || {
                    self.steps(&timebox.steps, out, depth + 1)
                })?;
                line(out, depth, "}");
            }
            Step::Choose(choose) => self.choose(choose, out, depth)?,
            Step::Percent(percent) => {
                let of = percent.of;
                line(
                    out,
                    depth,
                    &format!(
                        "if (Math.random() * 100 < {}) {{",
                        if of.fract() == 0.0 {
                            format!("{}", of as i64)
                        } else {
                            of.to_string()
                        }
                    ),
                );
                self.steps(&percent.steps, out, depth + 1)?;
                line(out, depth, "}");
            }
            Step::Once(steps) => {
                let key = quote(&format!("once {}", self.site()));
                line(out, depth, "// Once per user: vu.state remembers it ran.");
                line(
                    out,
                    depth,
                    &format!("if (vu.state[{key}] === undefined) {{"),
                );
                line(out, depth + 1, &format!("vu.state[{key}] = true;"));
                self.steps(steps, out, depth + 1)?;
                line(out, depth, "}");
            }
            Step::Throttle(throttle) => {
                let (rate, per_user) = match throttle {
                    ir::Throttle::Rate(rate) => (rate.as_str(), false),
                    ir::Throttle::Full(spec) => (
                        spec.rate.as_str(),
                        spec.scope == Some(bt_plan::model::RateScope::User),
                    ),
                };
                match (per_user, gap(rate)) {
                    (true, Some(gap)) => {
                        let key = quote(&format!("throttle {}", self.site()));
                        line(out, depth, &format!("// At most {rate} per user (JMeter's Constant Throughput Timer): wait until this user passed here {}ms ago.", gap.round()));
                        line(out, depth, "{");
                        line(out, depth + 1, &format!("const wait = ((vu.state[{key}] as number | undefined) ?? 0) + {} - Date.now();", gap.round()));
                        line(out, depth + 1, "if (wait > 0) await vu.sleep(`${Math.ceil(wait)}ms`);");
                        line(out, depth + 1, &format!("vu.state[{key}] = Date.now();"));
                        line(out, depth, "}");
                    }
                    _ => self.mark(out, depth, Status::LeftOut, "throttle", &format!("JMeter let all users together pass here at most {rate} (Constant Throughput Timer); a TypeScript flow has no shared limit")),
                }
            }
            Step::EndIfFailed(level) => {
                let (level, policy) = match level {
                    ir::EndIfFailed::Iteration => ("iteration", "stop"),
                    ir::EndIfFailed::User => ("user", "stopUser"),
                    ir::EndIfFailed::Test => ("test", "stopTest"),
                };
                self.mark(out, depth, Status::Todo, "endIfFailed", &format!("end the {level} here when something in this iteration failed: left out, since a TypeScript flow keeps no record of earlier failures. Set the flow's `onError: \"{policy}\"` to end the {level} at the first failure, or keep the responses (`const r = await vu.get(...)`) and call `vu.stop(\"{level}\")` here when one is not `ok`"))
            }
        }
        Ok(())
    }
}
