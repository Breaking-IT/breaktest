//! Running assertions on a response.

use super::*;

/// Accepted statuses as written: `200`, `2xx`, `200-204`.
fn ranges(ranges: &[(u16, u16)]) -> String {
    ranges
        .iter()
        .map(|&(lo, hi)| {
            if lo == hi {
                lo.to_string()
            } else if hi - lo == 99 && lo % 100 == 0 {
                format!("{}xx", lo / 100)
            } else {
                format!("{lo}-{hi}")
            }
        })
        .collect::<Vec<_>>()
        .join(" or ")
}

/// The start of a long text, for messages.
fn short(text: &str) -> &str {
    match text.char_indices().nth(80) {
        Some((end, _)) => &text[..end],
        None => text,
    }
}

impl<'p> User<'p> {
    pub(super) fn check(&self, request: &Request, seen: &Seen, problems: &mut Vec<String>) {
        let response = seen.response;
        // 4xx and 5xx fail unless a `status` check accepts them. A `not: {status}` naming this
        // very code says so more clearly below, so the plain message is left out then.
        let excluded = || {
            request.checks.iter().flat_map(|c| &c.conds).any(|c| !c.want && matches!(&c.test, Test::Status(r) if r.iter().any(|&(lo, hi)| (lo..=hi).contains(&response.status))))
        };
        if response.status >= 400 && !request.checks.iter().any(Check::tests_status) && !excluded()
        {
            problems.push(format!("status {}", response.status));
        }
        for check in request.checks.iter() {
            for cond in &check.conds {
                self.cond(cond, seen, problems);
            }
        }
    }

    /// Tests a text; `None` when the test could not run (the message says why).
    fn text_op(&self, op: &TextOp, text: &str) -> Result<(bool, String), String> {
        Ok(match op {
            TextOp::Contains(needle) => {
                let needle = self.render(needle);
                (text.contains(&needle), needle)
            }
            TextOp::Equals(expected) => {
                let expected = self.render(expected);
                (text == expected, expected)
            }
            TextOp::Regex(rx) => {
                let pattern = self.pattern(rx)?;
                (pattern.is_match(text), pattern.as_str().to_owned())
            }
        })
    }

    fn cond(&self, cond: &Cond, seen: &Seen, problems: &mut Vec<String>) {
        let response = seen.response;
        let want = cond.want;
        match &cond.test {
            Test::Status(accepted) => {
                let held = accepted
                    .iter()
                    .any(|&(lo, hi)| (lo..=hi).contains(&response.status));
                if held != want {
                    problems.push(if want {
                        format!("status {}, expected {}", response.status, ranges(accepted))
                    } else {
                        format!("status {}, which `not` excludes", response.status)
                    });
                }
            }
            Test::Header(name, op) => {
                let values: Vec<&str> = response
                    .headers
                    .get_all(name)
                    .iter()
                    .filter_map(|v| v.to_str().ok())
                    .collect();
                match op {
                    None => {
                        if values.is_empty() == want {
                            problems.push(if want {
                                format!("header `{name}` is missing")
                            } else {
                                format!("header `{name}` is present")
                            });
                        }
                    }
                    Some(op) => {
                        let mut held = false;
                        let mut expected = String::new();
                        for value in &values {
                            match self.text_op(op, value) {
                                Ok((true, e)) => {
                                    held = true;
                                    expected = e;
                                    break;
                                }
                                Ok((false, e)) => expected = e,
                                Err(message) => {
                                    return problems.push(format!("header check: {message}"));
                                }
                            }
                        }
                        if values.is_empty() && want {
                            problems.push(format!("header `{name}` is missing"));
                        } else if held != want {
                            let how = match op {
                                TextOp::Contains(_) => "contain",
                                TextOp::Equals(_) => "be",
                                TextOp::Regex(_) => "match",
                            };
                            let shown = values.join(", ");
                            problems.push(if want {
                                format!(
                                    "header `{name}` is `{}`, expected it to {how} `{expected}`",
                                    short(&shown)
                                )
                            } else {
                                format!(
                                    "header `{name}` is `{}`, which `not` excludes",
                                    short(&shown)
                                )
                            });
                        }
                    }
                }
            }
            Test::Text(input, op) => {
                let text = self.input_text(*input, seen);
                let (held, expected) = match self.text_op(op, &text) {
                    Ok(result) => result,
                    Err(message) => return problems.push(format!("check: {message}")),
                };
                if held != want {
                    let what = input.describe(&self.program.vars);
                    // "the response headers do not contain", "the body does not contain".
                    let plural = matches!(input, In::Headers | In::RequestHeaders);
                    let (does, is, s) = if plural {
                        ("do", "are", "")
                    } else {
                        ("does", "is", "s")
                    };
                    problems.push(match (op, want) {
                        (TextOp::Contains(_), true) => {
                            format!("{what} {does} not contain `{expected}`")
                        }
                        (TextOp::Contains(_), false) => format!("{what} contain{s} `{expected}`"),
                        (TextOp::Equals(_), true) => {
                            format!("{what} {is} `{}`, expected `{expected}`", short(&text))
                        }
                        (TextOp::Equals(_), false) => {
                            format!("{what} {is} `{expected}`, which `not` excludes")
                        }
                        (TextOp::Regex(_), true) => format!("{what} {does} not match `{expected}`"),
                        (TextOp::Regex(_), false) => format!(
                            "{what} match{} `{expected}`",
                            if plural { "" } else { "es" }
                        ),
                    });
                }
            }
            Test::JsonPath(input, path, equals) => {
                let parsed;
                let value = if *input == In::Body {
                    seen.json()
                } else {
                    parsed =
                        serde_json::from_str::<serde_json::Value>(&self.input_text(*input, seen))
                            .ok();
                    parsed.as_ref()
                };
                let Some(value) = value else {
                    if want {
                        problems.push(format!(
                            "{} is not JSON",
                            input.describe(&self.program.vars)
                        ));
                    }
                    return;
                };
                let found: Vec<String> =
                    path.query(value).all().into_iter().map(json_text).collect();
                let expected = equals.as_ref().map(|e| self.render(e));
                let held = !found.is_empty() && expected.as_ref().is_none_or(|e| found.contains(e));
                if held != want {
                    problems.push(match (want, &expected) {
                        (true, _) if found.is_empty() => format!("`{path}` selects nothing"),
                        (true, Some(expected)) => {
                            format!("`{path}` is `{}`, expected `{expected}`", found[0])
                        }
                        (true, None) => format!("`{path}` selects nothing"),
                        (false, Some(expected)) => {
                            format!("`{path}` is `{expected}`, which `not` excludes")
                        }
                        (false, None) => {
                            format!("`{path}` selects `{}`, which `not` excludes", found[0])
                        }
                    });
                }
            }
            Test::Size(min, max) => {
                let received = response.received;
                let held = min.is_none_or(|m| received >= m) && max.is_none_or(|m| received <= m);
                if held != want {
                    let bounds = match (min, max) {
                        (Some(lo), Some(hi)) => format!("{lo} to {hi} bytes"),
                        (Some(lo), None) => format!("at least {lo} bytes"),
                        (None, Some(hi)) => format!("limit {hi}"),
                        (None, None) => String::new(),
                    };
                    problems.push(if want {
                        format!("received {received} bytes, {bounds}")
                    } else {
                        format!("received {received} bytes, which `not` excludes ({bounds})")
                    });
                }
            }
            Test::Duration(limit) => {
                let held = seen.elapsed <= *limit;
                if held != want {
                    let (took, limit) = (
                        crate::metrics::human(seen.elapsed),
                        crate::metrics::human(*limit),
                    );
                    problems.push(if want {
                        format!("took {took}, limit {limit}")
                    } else {
                        format!("took {took}, within {limit}, which `not` excludes")
                    });
                }
            }
        }
    }
}
