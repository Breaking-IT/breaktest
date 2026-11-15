//! Resolve calls/includes together: reject cycles and loop control outside an enclosing loop.
use super::*;
impl Checker<'_> {
    pub(super) fn flow_graph(&mut self) {
        let plan = self.plan;
        for (id, flow) in &plan.flows {
            for (key, steps) in [
                ("setup", &flow.setup),
                ("steps", &flow.steps),
                ("teardown", &flow.teardown),
            ] {
                self.graph(
                    0,
                    steps,
                    &at(&[], &["flows", id, key]),
                    0,
                    true,
                    &mut Vec::new(),
                );
            }
        }
        for (id, f) in &plan.shared.transactions {
            self.graph(
                0,
                &f.steps,
                &at(&[], &["shared", "transactions", id, "steps"]),
                0,
                false,
                &mut vec![format!("fragment:{id}")],
            );
        }
        for (id, test) in &plan.tests {
            for (key, ids) in [("setup", &test.setup), ("teardown", &test.teardown)] {
                for (i, name) in ids.iter().enumerate() {
                    if !plan.flows.contains_key(name) {
                        self.error(
                            0,
                            &at(&[], &["tests", id, key, &i.to_string()]),
                            "unknown-flow",
                            format!("lifecycle flow `{name}` does not exist"),
                        );
                    }
                }
            }
        }
    }
    fn graph(
        &mut self,
        file: usize,
        steps: &[Step],
        path: &[String],
        loops: usize,
        check_stop: bool,
        stack: &mut Vec<String>,
    ) {
        if stack.len() > 64 {
            self.error(
                file,
                path,
                "call-depth",
                "call/include nesting exceeds 64 levels",
            );
            return;
        }
        for (i, step) in steps.iter().enumerate() {
            let here = at(path, &[&i.to_string(), step.kind()]);
            let target = match step {
                Step::Call(id) => self.plan.shared.transactions.get(id).map(|f| {
                    (
                        format!("fragment:{id}"),
                        0,
                        f.steps.clone(),
                        at(&[], &["shared", "transactions", id, "steps"]),
                    )
                }),
                Step::Include(relative) => {
                    let target = crate::load::normalise(&self.loaded.dir_of(file).join(relative));
                    self.loaded.fragments.get(&target).map(|(i, f)| {
                        (
                            format!("file:{}", target.display()),
                            *i,
                            f.steps.clone(),
                            vec!["steps".into()],
                        )
                    })
                }
                _ => None,
            };
            if let Some((key, index, nested, base)) = target {
                if stack.contains(&key) {
                    self.error(
                        file,
                        &here,
                        "call-cycle",
                        format!("recursive call/include: {key}"),
                    );
                    continue;
                }
                stack.push(key);
                self.graph(index, &nested, &base, loops, check_stop, stack);
                stack.pop();
            }
            if check_stop && loops == 0 && matches!(step, Step::Stop(Stop::Loop | Stop::Next)) {
                self.error(
                    file,
                    &here,
                    "loop-control",
                    "stop loop/next requires an enclosing repeat, while, forEach or timeBox",
                );
            }
            // A background runs on its own: loop control inside it cannot reach a loop outside.
            let loops = if matches!(step, Step::Background(_)) {
                0
            } else {
                loops
                    + usize::from(matches!(
                        step,
                        Step::Repeat(_) | Step::While(_) | Step::ForEach(_) | Step::TimeBox(_)
                    ))
            };
            for (keys, children) in crate::load::child_blocks(step) {
                let mut child = here.clone();
                child.extend(keys);
                self.graph(file, children, &child, loops, check_stop, stack);
            }
        }
    }
}
