//! Checks on `retry` and `endIfFailed`.

use super::*;

impl Checker<'_> {
    pub(super) fn retry(&mut self, file: usize, here: &[String], retry: &Retry) {
        if retry.times == 0 {
            self.warning(file, &at(here, &["times"]), "retry-times", "`times: 0` never runs the steps again; it is the same as no retry");
        }
        if let Some(RetryWait::Random(range)) = &retry.wait
            && range.max < range.min
        {
            self.error(file, &at(here, &["wait"]), "retry-wait", "`wait` max must be at least min");
        }
        if let Some(backoff) = retry.backoff {
            if !backoff.is_finite() || backoff < 1.0 {
                self.error(file, &at(here, &["backoff"]), "retry-backoff", format!("`backoff` multiplies the wait after each attempt and must be a number of at least 1; found {backoff}"));
            } else if retry.wait.is_none() {
                self.warning(file, &at(here, &["backoff"]), "retry-backoff", "`backoff` has no effect without `wait`");
            }
        }
        if retry.steps.is_empty() {
            self.warning(file, here, "empty-steps", "retry has no steps");
        }
        self.steps(file, &at(here, &["steps"]), &retry.steps);
    }

    /// `endIfFailed` reacts to the failures of the user's own flow; a background has its own
    /// `onError` for that. Followed through calls and includes.
    pub(super) fn end_if_failed_graph(&mut self) {
        let plan = self.plan;
        for (id, flow) in &plan.flows {
            for (key, steps) in [("setup", &flow.setup), ("steps", &flow.steps), ("teardown", &flow.teardown)] {
                self.end_if_failed_in(0, steps, &at(&[], &["flows", id, key]), false, &mut Vec::new());
                // With `onError: stop` the first failure ends the iteration where it happens.
                if flow.on_error.unwrap_or_default() == OnError::Stop {
                    self.end_if_failed_unreached(steps, &at(&[], &["flows", id, key]), id);
                }
            }
        }
    }

    fn end_if_failed_in(&mut self, file: usize, steps: &[Step], path: &[String], background: bool, stack: &mut Vec<String>) {
        if stack.len() > 64 {
            return;
        }
        for (i, step) in steps.iter().enumerate() {
            let here = at(path, &[&i.to_string(), step.kind()]);
            if background && matches!(step, Step::EndIfFailed(_)) {
                self.error(file, &here, "end-if-failed-background", "`endIfFailed` cannot be used inside a `background`: its failures follow the background's `onError` (use `onError: endIteration` there)");
            }
            let target = match step {
                Step::Call(id) => self.plan.shared.transactions.get(id).map(|f| (format!("fragment:{id}"), 0, f.steps.clone(), at(&[], &["shared", "transactions", id, "steps"]))),
                Step::Include(relative) => {
                    let target = crate::load::normalise(&self.loaded.dir_of(file).join(relative));
                    self.loaded.fragments.get(&target).map(|(i, f)| (format!("file:{}", target.display()), *i, f.steps.clone(), vec!["steps".into()]))
                }
                _ => None,
            };
            if let Some((key, index, nested, base)) = target
                && !stack.contains(&key)
            {
                stack.push(key);
                self.end_if_failed_in(index, &nested, &base, background, stack);
                stack.pop();
            }
            let background = background || matches!(step, Step::Background(_));
            for (keys, children) in crate::load::child_blocks(step) {
                let mut child = here.clone();
                child.extend(keys);
                self.end_if_failed_in(file, children, &child, background, stack);
            }
        }
    }

    /// Warns for every `endIfFailed` of a flow with `onError: stop`, written in the flow or
    /// reached through a `call` or `include` (the warning is then on that step).
    fn end_if_failed_unreached(&mut self, steps: &[Step], path: &[String], flow: &str) {
        for (i, step) in steps.iter().enumerate() {
            let here = at(path, &[&i.to_string(), step.kind()]);
            let found = match step {
                Step::EndIfFailed(_) => true,
                Step::Call(_) | Step::Include(_) => self.reaches_end_if_failed(0, std::slice::from_ref(step), &mut Vec::new()),
                // A background has its own `onError`, and its own error above.
                Step::Background(_) => continue,
                _ => false,
            };
            if found {
                self.warning(0, &here, "end-if-failed-unreached", format!("flow `{flow}` has `onError: stop` (the default), so a failed step ends the iteration there and this `endIfFailed` never acts; set `onError: continue` on the flow, or remove it"));
            }
            for (keys, children) in crate::load::child_blocks(step) {
                let mut child = here.clone();
                child.extend(keys);
                self.end_if_failed_unreached(children, &child, flow);
            }
        }
    }

    /// Whether these steps hold an `endIfFailed` outside a background, also through calls
    /// and includes.
    fn reaches_end_if_failed(&self, file: usize, steps: &[Step], stack: &mut Vec<String>) -> bool {
        steps.iter().any(|step| match step {
            Step::EndIfFailed(_) => true,
            Step::Background(_) => false,
            Step::Call(id) => {
                let key = format!("fragment:{id}");
                let Some(target) = self.plan.shared.transactions.get(id).filter(|_| !stack.contains(&key)) else { return false };
                stack.push(key);
                let found = self.reaches_end_if_failed(0, &target.steps, stack);
                stack.pop();
                found
            }
            Step::Include(relative) => {
                let target = crate::load::normalise(&self.loaded.dir_of(file).join(relative));
                let key = format!("file:{}", target.display());
                let Some((index, fragment)) = self.loaded.fragments.get(&target).filter(|_| !stack.contains(&key)) else { return false };
                stack.push(key);
                let found = self.reaches_end_if_failed(*index, &fragment.steps, stack);
                stack.pop();
                found
            }
            other => crate::load::child_blocks(other).iter().any(|(_, children)| self.reaches_end_if_failed(file, children, stack)),
        })
    }
}
