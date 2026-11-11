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
    Template(Tpl),
    Range { min: Tpl, max: Tpl, gaussian: bool },
}

pub enum Node {
    Request(Box<Request>),
    Transaction { name: Tpl, steps: Vec<Node>, source_path: Vec<String>, delay: Option<RuntimeDelay>, pacing: Option<RuntimeDelay> },
    Parallel { max: usize, steps: Vec<Node> },
    Repeat { count: Count, steps: Vec<Node> },
    ForEach { items: Items, slot: usize, steps: Vec<Node> },
    Think(RuntimeDelay),
    Csv(Arc<CsvSource>),
    Counter(CounterSource),
    Random(RandomSource),
    Set(Vec<(usize, Tpl)>),
    Script(usize),
    If { condition: Condition, then: Vec<Node>, otherwise: Vec<Node> },
    While { condition: Condition, max: u32, steps: Vec<Node> },
    /// Wait for a turn at a rate.
    Throttle(Throttle),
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
    pub(super) fn steps(&mut self, file: usize, steps: &[m::Step], place: &str, path: &[String]) -> Vec<Node> {
        let mut out = Vec::with_capacity(steps.len());
        for (index, step) in steps.iter().enumerate() {
            let mut node_path = path.to_vec(); node_path.extend([index.to_string(), step.kind().to_owned()]);
            let mut children_path = node_path.clone(); children_path.push("steps".into());
            match step {
                m::Step::Disabled(_) => {},
                m::Step::Request(r) => {
                    if let Some(mut request) = self.request(file, r) {
                        request.source_path = node_path.clone();
                        out.push(Node::Request(Box::new(request)));
                    }
                }
                m::Step::Transaction(t) => {
                    let name = self.tpl(&t.name);
                    let steps = self.steps(file, &t.steps, place, &children_path);
                    out.push(Node::Transaction { name, steps, source_path: node_path.clone(), delay: t.delay.as_ref().map(|d| self.think(d)), pacing: t.pacing.as_ref().map(|d| self.think(d)) });
                }
                m::Step::Parallel(p) => {
                    let steps = self.steps(file, &p.steps, place, &children_path);
                    out.push(Node::Parallel { max: p.max_concurrency.unwrap_or(6).max(1) as usize, steps });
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
                    out.push(Node::Repeat { count, steps });
                }
                m::Step::ForEach(each) => {
                    let items = match &each.items {
                        m::ForEachItems::Variable(text) => match template::parse(text).as_deref() {
                            Ok([Segment::Variable(name)]) => Items::Variable(self.slot(name)),
                            _ => Items::List(Vec::new()),
                        },
                        m::ForEachItems::List(values) => Items::List(values.iter().map(|v| self.tpl(&v.as_text())).collect()),
                    };
                    let slot = self.slot(&each.variable);
                    let steps = self.steps(file, &each.steps, place, &children_path);
                    out.push(Node::ForEach { items, slot, steps });
                }
                m::Step::Include(relative) => {
                    let target = bt_plan::load::normalise(&self.loaded.dir_of(file).join(relative));
                    match self.loaded.fragments.get(&target) {
                        Some((index, fragment)) => {
                            let steps = self.steps(*index, &fragment.steps.clone(), place, &children_path);
                            out.extend(steps);
                        }
                        None => self.errors.push(format!("{place}: included file `{relative}` was not loaded")),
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
                    let pairs = values.iter().map(|(name, value)| (self.slot(name), self.tpl(value))).collect();
                    out.push(Node::Set(pairs));
                }
                m::Step::Script(script) => {
                    if let Some(id) = self.script(file, script) {
                        out.push(Node::Script(id));
                    }
                }
                m::Step::Throttle(throttle) => {
                    if let Ok(per_second) = bt_plan::duration::parse_rate(throttle.rate()) {
                        out.push(Node::Throttle(self.throttle(per_second, throttle.per_user())));
                    }
                }
                m::Step::If(branch) => {
                    let condition = self.condition(&branch.condition);
                    children_path.pop(); children_path.push("then".into());
                    let then = self.steps(file, &branch.then, place, &children_path);
                    children_path.pop(); children_path.push("else".into());
                    let otherwise = self.steps(file, &branch.otherwise, place, &children_path);
                    out.push(Node::If { condition, then, otherwise });
                }
                m::Step::While(w) => {
                    let condition = self.condition(&w.condition);
                    let steps = self.steps(file, &w.steps, place, &children_path);
                    out.push(Node::While { condition, max: w.max_iterations.unwrap_or(1000), steps });
                }
            }
        }
        out
    }

    pub(super) fn think(&mut self, value: &m::Think) -> RuntimeDelay {
        match value {
            m::Think::Fixed(d) => RuntimeDelay::Static(Delay::Fixed(d.0)),
            m::Think::Shaped(d) => RuntimeDelay::Static(delay(d)),
            m::Think::Template(value) => RuntimeDelay::Template(self.tpl(value)),
            m::Think::Dynamic(d) => {
                let (range, gaussian) = match d { m::DynamicDelay::Random(r) => (r, false), m::DynamicDelay::Gaussian(r) => (r, true) };
                RuntimeDelay::Range { min: self.tpl(&range.min), max: self.tpl(&range.max), gaussian }
            }
        }
    }
}
