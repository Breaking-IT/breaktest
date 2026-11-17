//! Compiled steps: groups, loops, branches, pauses.

use super::*;

#[derive(Clone, Copy)]
pub enum Delay {
    Fixed(Duration),
    Random(Duration, Duration),
    Gaussian(Duration, Duration),
}

pub enum RuntimeDelay {
    Static(Delay),
    /// A template and the text it was written as, to name it when it is not a duration.
    Template(Tpl, String),
    Range { min: (Tpl, String), max: (Tpl, String), gaussian: bool },
}

pub enum Node {
    Request(Box<Request>),
    Call(String),
    Group(Vec<Node>),
    Once {
        cursor: usize,
        steps: Vec<Node>,
    },
    Percent {
        of: f64,
        steps: Vec<Node>,
    },
    Choose {
        by: m::ChoiceMode,
        value: Option<Tpl>,
        options: Vec<Choice>,
        cursor: Option<usize>,
    },
    TimeBox {
        duration: Duration,
        steps: Vec<Node>,
    },
    Stop(m::Stop),
    Sample {
        name: Tpl,
        script: usize,
        source_path: Vec<String>,
    },
    Dummy {
        name: Tpl,
        status: u16,
        body: Tpl,
        latency: Duration,
        source_path: Vec<String>,
    },
    Transaction {
        name: Tpl,
        steps: Vec<Node>,
        source_path: Vec<String>,
        delay: Option<RuntimeDelay>,
        pacing: Option<RuntimeDelay>,
    },
    Parallel {
        max: usize,
        steps: Vec<Node>,
    },
    /// Steps that run beside the rest of the flow (`background`).
    Background(Box<Background>),
    /// Steps run again when one of them fails (`retry`).
    Retry(Box<Retry>),
    /// End the iteration, user or test when something in this iteration failed.
    EndIfFailed(m::EndIfFailed),
    Repeat {
        count: Count,
        index: Option<usize>,
        steps: Vec<Node>,
    },
    ForEach {
        items: Items,
        slot: usize,
        steps: Vec<Node>,
    },
    Think(RuntimeDelay),
    Csv(Arc<CsvSource>),
    Counter(CounterSource),
    Random(RandomSource),
    Set(Vec<(usize, Tpl)>),
    Script(usize),
    /// PROTOTYPE: an async JavaScript flow.
    JsFlow(Box<JsFlow>),
    If {
        condition: Condition,
        then: Vec<Node>,
        otherwise: Vec<Node>,
    },
    While {
        condition: Condition,
        max: u32,
        steps: Vec<Node>,
    },
    /// Wait for a turn at a rate.
    Throttle(Throttle),
}

pub struct Background {
    pub name: String,
    pub steps: Vec<Node>,
    pub on_iteration_end: m::BackgroundEnd,
    pub if_running: m::IfRunning,
    pub on_error: m::BackgroundError,
    pub on_test_end: m::BackgroundFinal,
}

pub struct Choice {
    pub weight: f64,
    pub when: Option<Tpl>,
    pub default: bool,
    pub steps: Vec<Node>,
}

pub enum Count {
    Fixed(u64),
    Dynamic(Tpl),
}

pub enum Items {
    /// A variable holding one value per line (an extractor with `match: all`).
    Variable(usize),
    List(Vec<Tpl>),
}

pub(super) fn delay(delay: &m::ShapedDelay) -> Delay {
    match delay {
        m::ShapedDelay::Fixed(d) => Delay::Fixed(d.0),
        m::ShapedDelay::Random(range) => Delay::Random(range.min.0, range.max.0),
        m::ShapedDelay::Gaussian(range) => Delay::Gaussian(range.min.0, range.max.0),
    }
}

impl Compiler<'_> {
    fn flow_cursor(&mut self) -> usize {
        self.csv_sources += 1;
        self.csv_sources
    }
    pub(super) fn steps(
        &mut self,
        file: usize,
        steps: &[m::Step],
        place: &str,
        path: &[String],
    ) -> Vec<Node> {
        let mut out = Vec::with_capacity(steps.len());
        for (index, step) in steps.iter().enumerate() {
            let mut node_path = path.to_vec();
            node_path.extend([index.to_string(), step.kind().to_owned()]);
            let mut children_path = node_path.clone();
            children_path.push("steps".into());
            match step {
                m::Step::Disabled(_) => {}
                m::Step::Call(id) => {
                    // Compiled once per set of settings it is called under.
                    self.calls.push((id.clone(), self.context));
                    out.push(Node::Call(call_key(id, self.context)));
                }
                m::Step::Group(g) => out.push(Node::Group(self.steps(
                    file,
                    &g.steps,
                    place,
                    &children_path,
                ))),
                m::Step::Once(s) => {
                    let cursor = self.flow_cursor();
                    out.push(Node::Once {
                        cursor,
                        steps: self.steps(file, s, place, &node_path),
                    });
                }
                m::Step::Percent(p) => out.push(Node::Percent {
                    of: p.of,
                    steps: self.steps(file, &p.steps, place, &children_path),
                }),
                m::Step::TimeBox(t) => out.push(Node::TimeBox {
                    duration: t.duration.0,
                    steps: self.steps(file, &t.steps, place, &children_path),
                }),
                m::Step::Stop(s) => out.push(Node::Stop(*s)),
                m::Step::Choose(c) => {
                    let options = c
                        .options
                        .iter()
                        .enumerate()
                        .map(|(i, o)| {
                            let mut path = node_path.clone();
                            path.extend(["options".into(), i.to_string(), "steps".into()]);
                            Choice {
                                weight: o.weight.unwrap_or(1.0),
                                when: o.when.as_ref().map(|s| self.tpl(s)),
                                default: o.default,
                                steps: self.steps(file, &o.steps, place, &path),
                            }
                        })
                        .collect();
                    out.push(Node::Choose {
                        by: c.by,
                        value: c.value.as_ref().map(|s| self.tpl(s)),
                        options,
                        cursor: (c.by == m::ChoiceMode::RoundRobin).then(|| self.flow_cursor()),
                    });
                }
                m::Step::Sample(s) => {
                    if let Some(script) = self.script(file, &s.script) {
                        out.push(Node::Sample {
                            name: self.tpl(&s.name),
                            script,
                            source_path: node_path.clone(),
                        });
                    }
                }
                m::Step::Dummy(d) => out.push(Node::Dummy {
                    name: self.tpl(&d.name),
                    status: d.status.unwrap_or(200),
                    body: self.tpl(d.body.as_deref().unwrap_or("")),
                    latency: d.latency.map(|d| d.0).unwrap_or_default(),
                    source_path: node_path.clone(),
                }),
                m::Step::Request(r) => {
                    if let Some(mut request) = self.request(file, r) {
                        request.source_path = node_path.clone();
                        out.push(Node::Request(Box::new(request)));
                    }
                }
                m::Step::Transaction(t) => {
                    let name = self.tpl(&t.name);
                    let steps = self.steps(file, &t.steps, place, &children_path);
                    out.push(Node::Transaction {
                        name,
                        steps,
                        source_path: node_path.clone(),
                        delay: t.delay.as_ref().map(|d| self.think(d)),
                        pacing: t.pacing.as_ref().map(|d| self.think(d)),
                    });
                }
                m::Step::Retry(r) => {
                    self.retry = true;
                            self.background = true;
                    let steps = self.steps(file, &r.steps, place, &children_path);
                    out.push(Node::Retry(Box::new(Retry::compile(r, steps))));
                }
                m::Step::EndIfFailed(level) => {
                    self.end_if_failed = true;
                    out.push(Node::EndIfFailed(*level));
                }
                m::Step::Background(b) => {
                    self.background = true;
                    let steps = self.steps(file, &b.steps, place, &children_path);
                    out.push(Node::Background(Box::new(Background {
                        name: b.name.clone(),
                        steps,
                        on_iteration_end: b.on_iteration_end.unwrap_or_default(),
                        if_running: b.if_running.unwrap_or_default(),
                        on_error: b.on_error.unwrap_or_default(),
                        on_test_end: b.on_test_end.unwrap_or_default(),
                    })));
                }
                m::Step::Parallel(p) => {
                    let steps = self.steps(file, &p.steps, place, &children_path);
                    out.push(Node::Parallel {
                        max: p.max_concurrency.unwrap_or(100).max(1) as usize,
                        steps,
                    });
                }
                m::Step::Repeat(r) => {
                    let count = match &r.count {
                        m::Scalar::Number(n) => Count::Fixed(n.as_u64().unwrap_or(0)),
                        m::Scalar::Text(text) => match text.trim().parse() {
                            Ok(n) => Count::Fixed(n),
                            Err(_) => Count::Dynamic(self.tpl(text)),
                        },
                        m::Scalar::Bool(_) => Count::Fixed(0),
                    };
                    let steps = self.steps(file, &r.steps, place, &children_path);
                    out.push(Node::Repeat {
                        count,
                        index: r.index.as_ref().map(|n| self.slot(n)),
                        steps,
                    });
                }
                m::Step::ForEach(each) => {
                    let items = match &each.items {
                        m::ForEachItems::Variable(text) => match template::parse(text).as_deref() {
                            Ok([Segment::Variable(name)]) => Items::Variable(self.slot(name)),
                            _ => Items::List(Vec::new()),
                        },
                        m::ForEachItems::List(values) => {
                            Items::List(values.iter().map(|v| self.tpl(&v.as_text())).collect())
                        }
                    };
                    let slot = self.slot(&each.variable);
                    let steps = self.steps(file, &each.steps, place, &children_path);
                    out.push(Node::ForEach { items, slot, steps });
                }
                m::Step::Include(relative) => {
                    let target = bt_plan::load::normalise(&self.loaded.dir_of(file).join(relative));
                    match self.loaded.fragments.get(&target) {
                        Some((index, fragment)) => {
                            let steps =
                                self.steps(*index, &fragment.steps.clone(), place, &children_path);
                            out.extend(steps);
                        }
                        None => self.errors.push(format!(
                            "{place}: included file `{relative}` was not loaded"
                        )),
                    }
                }
                m::Step::Think(think) => out.push(Node::Think(self.think(think))),
                m::Step::Counter(c) => out.push(Node::Counter(self.counter(c))),
                m::Step::Random(r) => out.push(Node::Random(self.random(r))),
                m::Step::Csv(csv) => {
                    if let Some(source) = self.csv(file, csv) {
                        out.push(Node::Csv(Arc::new(source)));
                    }
                }
                m::Step::Set(values) => {
                    let pairs = values
                        .iter()
                        .map(|(name, value)| (self.slot(name), self.tpl(value)))
                        .collect();
                    out.push(Node::Set(pairs));
                }
                m::Step::Script(script) => {
                    if let Some(id) = self.script(file, script) {
                        if self.scripts[id].code.trim_start().starts_with("\"use flow\"") {
                            // PROTOTYPE: an async JavaScript flow. Its requests start from a
                            // request compiled with the flow's settings and headers.
                            self.scripts[id].kind = crate::script::Kind::Flow;
                            self.retry = true;
                            self.background = true;
                            let base = self.contexts[self.context].settings.http.base_url.clone().unwrap_or_default().trim_end_matches('/').to_owned();
                            let template = m::Request { path: Some("/".into()), ..Default::default() };
                            if let Some(template) = self.request(file, &template) {
                                out.push(Node::JsFlow(Box::new(JsFlow { id: NEXT_FLOW_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed), script: id, phase: "iteration", template, base, slots: Default::default() })));
                            }
                        } else {
                            out.push(Node::Script(id));
                        }
                    }
                }
                m::Step::Throttle(throttle) => {
                    if let Ok(per_second) = bt_plan::duration::parse_rate(throttle.rate()) {
                        out.push(Node::Throttle(self.throttle(per_second, throttle.per_user())));
                    }
                }
                m::Step::If(branch) => {
                    let condition = self.condition(&branch.condition);
                    children_path.pop();
                    children_path.push("then".into());
                    let then = self.steps(file, &branch.then, place, &children_path);
                    children_path.pop();
                    children_path.push("else".into());
                    let otherwise = self.steps(file, &branch.otherwise, place, &children_path);
                    out.push(Node::If {
                        condition,
                        then,
                        otherwise,
                    });
                }
                m::Step::While(w) => {
                    let condition = self.condition(&w.condition);
                    let steps = self.steps(file, &w.steps, place, &children_path);
                    out.push(Node::While {
                        condition,
                        max: w.max_iterations.unwrap_or(1000),
                        steps,
                    });
                }
            }
        }
        out
    }

    pub(super) fn think(&mut self, value: &m::Think) -> RuntimeDelay {
        match value {
            m::Think::Fixed(d) => RuntimeDelay::Static(Delay::Fixed(d.0)),
            m::Think::Shaped(d) => RuntimeDelay::Static(delay(d)),
            m::Think::Template(value) => RuntimeDelay::Template(self.tpl(value), value.clone()),
            m::Think::Dynamic(d) => {
                let (range, gaussian) = match d {
                    m::DynamicDelay::Random(r) => (r, false),
                    m::DynamicDelay::Gaussian(r) => (r, true),
                };
                RuntimeDelay::Range {
                    min: (self.tpl(&range.min), range.min.clone()),
                    max: (self.tpl(&range.max), range.max.clone()),
                    gaussian,
                }
            }
        }
    }
}

/// PROTOTYPE: an async JavaScript flow and what its requests are built from.
static NEXT_FLOW_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
pub struct JsFlow {
    pub id: u64,
    pub phase: &'static str,
    pub script: usize,
    /// A request compiled with the flow's settings and headers; each request the flow
    /// sends copies it and changes the URL, name, headers, extractors and checks.
    pub template: Request,
    pub base: String,
    /// Variable slots for extracted values, after the plan's own.
    pub slots: std::sync::Mutex<std::collections::HashMap<String, usize>>,
}
