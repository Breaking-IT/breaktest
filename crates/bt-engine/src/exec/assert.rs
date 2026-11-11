//! Running assertions on a response.

use super::*;

impl<'p> User<'p> {
    pub(super) fn check(&self, request: &Request, seen: &Seen, problems: &mut Vec<String>) {
        let (response, text) = (seen.response, &seen.text);
        let checks_status = request.checks.iter().any(|c| !c.status.is_empty());
        if !checks_status && response.status >= 400 {
            problems.push(format!("status {}", response.status));
        }
        for check in &request.checks {
            if !check.status.is_empty() && !check.status.contains(&response.status) {
                let wanted = check.status.iter().map(u16::to_string).collect::<Vec<_>>().join(" or ");
                problems.push(format!("status {}, expected {wanted}", response.status));
            }
            if let Some(needle) = &check.contains {
                let needle = self.render(needle);
                if !text.contains(&needle) {
                    problems.push(format!("the body does not contain `{needle}`"));
                }
            }
            if let Some(needle) = &check.not_contains {
                let needle = self.render(needle);
                if text.contains(&needle) {
                    problems.push(format!("the body contains `{needle}`"));
                }
            }
            if let Some(regex) = &check.regex
                && !regex.is_match(&text) {
                    problems.push(format!("the body does not match `{}`", regex.as_str()));
                }
            if let Some(path) = &check.jsonpath {
                match seen.json() {
                    None => problems.push("the body is not JSON".to_owned()),
                    Some(value) => {
                        let found: Vec<String> = path.query(value).all().into_iter().map(json_text).collect();
                        match &check.equals {
                            _ if found.is_empty() => problems.push(format!("`{path}` selects nothing")),
                            Some(expected) => {
                                let expected = self.render(expected);
                                if !found.contains(&expected) {
                                    problems.push(format!("`{path}` is `{}`, expected `{expected}`", found[0]));
                                }
                            }
                            None => {}
                        }
                    }
                }
            }
            if let Some(limit) = check.max_duration
                && seen.elapsed > limit {
                    problems.push(format!("took {}, limit {}", crate::metrics::human(seen.elapsed), crate::metrics::human(limit)));
                }
            if let Some(limit) = check.max_size
                && response.received > limit {
                    problems.push(format!("received {} bytes, limit {limit}", response.received));
                }
        }
    }
}
