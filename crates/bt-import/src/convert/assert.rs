//! Assertions.

use super::*;

/// Every status class: a `status` check that lets any response through, for JMeter's
/// "Ignore Status" (a `status` check replaces the rule that 4xx and 5xx fail).
fn any_status() -> Value {
    json!({ "status": ["1xx", "2xx", "3xx", "4xx", "5xx"] })
}

/// A Response Assertion test string as a literal inside a regular expression.
fn quoted(text: &str) -> String {
    format!("\\Q{}\\E", text.replace("\\E", "\\E\\\\E\\Q"))
}

/// Whether a JMeter regex is a plain string, so matching it whole is the same as `equals`.
fn plain(text: &str) -> bool {
    !text.chars().any(|c| "\\^$.|?*+()[]{}".contains(c))
}

/// Whether an XPath tests something rather than selects nodes: a comparison or a function
/// around the whole expression. Such an XPath always selects a value, `false` included.
fn boolean_xpath(xpath: &str) -> bool {
    let mut depth = 0;
    let mut outside = String::new();
    for c in xpath.chars() {
        match c {
            '[' => depth += 1,
            ']' => depth -= 1,
            _ if depth == 0 => outside.push(c),
            _ => {}
        }
    }
    let outside = outside.trim();
    outside.contains(['=', '<', '>'])
        || outside.starts_with(|c: char| c.is_ascii_alphabetic())
            && outside.contains('(')
            && !outside.starts_with("//")
}

impl Converter<'_> {
    /// One assertion element as `assert` entries, and extractors where an extractor that must
    /// find something is the check (XPath assertions).
    pub(super) fn assertion(&mut self, element: &Element) -> (Vec<Value>, Vec<(String, Value)>) {
        let mut out = Vec::new();
        let mut extract = Vec::new();
        let mut notes: Vec<String> = Vec::new();
        let mut problem: Option<String> = None;
        match element.class.as_str() {
            "ResponseAssertion" => problem = self.response_assertion(element, &mut out, &mut notes),
            "JSONPathAssertion" => {
                let path = text(element.text("JSON_PATH"));
                let mut check = Map::new();
                check.insert("jsonpath".into(), json!(path));
                if element.flag("JSONVALIDATION", false) {
                    let expected = element.text("EXPECTED_VALUE");
                    if element.flag("EXPECT_NULL", false) {
                        problem = Some("a check for a JSON null is not converted".into());
                    } else if element.flag("ISREGEX", true) && !plain(expected) {
                        problem = Some(format!(
                            "the expected value `{expected}` is a regular expression; only plain values are converted"
                        ));
                    } else {
                        check.insert("equals".into(), json!(text(expected)));
                    }
                }
                if problem.is_none() {
                    out.push(if element.flag("INVERT", false) {
                        json!({ "not": check })
                    } else {
                        Value::Object(check)
                    });
                }
            }
            "DurationAssertion" => match millis(element.text("DurationAssertion.duration")) {
                Some(limit) => out.push(json!({ "duration": { "max": limit } })),
                None => problem = Some("the duration is not a number of milliseconds".into()),
            },
            "SizeAssertion" => {
                let raw = element.text("SizeAssertion.size").trim();
                match raw.parse::<u64>() {
                    Ok(size) => {
                        let field = element
                            .text("Assertion.test_field")
                            .trim()
                            .rsplit('.')
                            .next()
                            .unwrap_or("")
                            .to_owned();
                        match field.as_str() {
                            "" | "response_network_size" => {}
                            "response_data" => notes.push(
                                "JMeter measures the body only; `size` counts all bytes received"
                                    .into(),
                            ),
                            other => {
                                problem = Some(format!(
                                    "the size of `{other}` is not converted; `size` counts all bytes received"
                                ))
                            }
                        }
                        let range = |min: Option<u64>, max: Option<u64>| {
                            let mut size_check = Map::new();
                            if let Some(min) = min {
                                size_check.insert("min".into(), json!(min));
                            }
                            if let Some(max) = max {
                                size_check.insert("max".into(), json!(max));
                            }
                            json!({ "size": size_check })
                        };
                        let check = match element.text("SizeAssertion.operator").trim() {
                            "" | "1" => range(Some(size), Some(size)),
                            "2" => json!({ "not": range(Some(size), Some(size)) }),
                            "3" => range(Some(size + 1), None),
                            "4" if size == 0 => json!({ "not": range(Some(0), None) }),
                            "4" => range(None, Some(size - 1)),
                            "5" => range(Some(size), None),
                            "6" => range(None, Some(size)),
                            other => {
                                problem = Some(format!("unknown size operator `{other}`"));
                                Value::Null
                            }
                        };
                        if problem.is_none() {
                            out.push(check);
                        }
                    }
                    Err(_) => problem = Some(format!("the size `{raw}` is not a number of bytes")),
                }
            }
            "XPathAssertion" | "XPath2Assertion" => {
                // JMeter versions and plugins spell the keys with different prefixes.
                let prefixes: &[&str] = if element.class == "XPath2Assertion" {
                    &["XPath2Assertion", "XPath2", "XPath"]
                } else {
                    &["XPath"]
                };
                let get = |key: &str| {
                    prefixes
                        .iter()
                        .find_map(|p| element.given(&format!("{p}.{key}")))
                        .unwrap_or("")
                };
                let xpath = get("xpath").trim().to_owned();
                if xpath.is_empty() {
                    problem = Some("the XPath is empty".into());
                } else if get("negate").trim() == "true" {
                    problem = Some("a negated XPath assertion is not converted".into());
                } else if boolean_xpath(&xpath) {
                    problem = Some(format!(
                        "the XPath `{xpath}` tests a value; only XPaths that must find a node are converted"
                    ));
                } else {
                    // An XPath extractor that must find something fails the request as the assertion would.
                    let mut body = Map::new();
                    body.insert("xpath".into(), json!(text(&xpath)));
                    let namespaces = namespaces(get("namespaces"));
                    if !namespaces.is_empty() {
                        body.insert("namespaces".into(), Value::Object(namespaces));
                    }
                    body.insert("required".into(), json!(true));
                    extract.push((
                        format!("assert_{}", slug(&element.name)),
                        Value::Object(body),
                    ));
                    if element.flag("XPath.validate", false) {
                        notes.push("DTD validation is not done".into());
                    }
                }
            }
            _ => {
                self.other(element);
                return (out, extract);
            }
        }
        notes.extend(problem);
        self.record(
            element,
            if notes.is_empty() {
                Outcome::Converted
            } else {
                Outcome::Review(notes.join("; "))
            },
        );
        (out, extract)
    }

    /// Response Assertion: what it tests (`Assertion.test_field`), how (`test_type`: 1 matches,
    /// 2 contains, 4 not, 8 equals, 16 substring, 32 or), and "Ignore Status". Returns why it
    /// could not be converted, when it could not.
    fn response_assertion(
        &mut self,
        element: &Element,
        out: &mut Vec<Value>,
        notes: &mut Vec<String>,
    ) -> Option<String> {
        let strings: Vec<String> = element
            .list("Asserion.test_strings")
            .iter()
            .filter_map(|(_, p)| {
                if let crate::jmx::Prop::Text(t) = p {
                    Some(t.clone())
                } else {
                    None
                }
            })
            .collect();
        let kind = element
            .text("Assertion.test_type")
            .trim()
            .parse::<u32>()
            .unwrap_or(16);
        let (negated, any) = (kind & 4 != 0, kind & 32 != 0);
        let ignore_status = element.flag("Assertion.assume_success", false);
        let field = element
            .text("Assertion.test_field")
            .trim()
            .trim_start_matches("Assertion.")
            .to_owned();
        let variable = (element.text("Assertion.scope").trim() == "variable")
            .then(|| element.text("Scope.variable").trim().to_owned())
            .filter(|v| !v.is_empty());
        let input = match (&variable, field.as_str()) {
            (Some(name), _) => Some(json!({ "variable": name })),
            (None, "" | "response_data") => None,
            (None, "response_data_as_document") => {
                notes.push(
                    "JMeter reads the body as a document (Tika); the plain body is tested".into(),
                );
                None
            }
            (None, "response_code") => Some(json!("status")),
            (None, "response_headers") => Some(json!("headers")),
            (None, "request_headers") => Some(json!("requestHeaders")),
            (None, "sample_label") => Some(json!("url")),
            (None, other) => {
                if ignore_status {
                    out.push(any_status());
                }
                return Some(format!("checks on `{other}` are not converted"));
            }
        };
        let status = input.as_ref().is_some_and(|i| i == "status");
        let codes: Option<Vec<u16>> = strings
            .iter()
            .map(|s| {
                s.trim()
                    .parse::<u16>()
                    .ok()
                    .filter(|c| (100..600).contains(c))
            })
            .collect();
        // Substring, contains and matches on a three-digit code all mean the code itself.
        let mode = kind & 0b11011;
        let mut checks: Vec<Value> = Vec::new();
        match codes {
            Some(codes)
                if status
                    && !codes.is_empty()
                    && matches!(mode, 1 | 2 | 8 | 16)
                    && (any || codes.len() == 1 || negated) =>
            {
                checks.push(json!({ "status": if codes.len() == 1 { json!(codes[0]) } else { json!(codes) } }));
            }
            _ if strings.is_empty() => {}
            _ if any && strings.len() > 1 => {
                // "Or": one regular expression with each pattern as an alternative.
                let literal = |s: &String| quoted(&text(s));
                let pattern = |s: &String| format!("(?:{})", text(s));
                let alternatives = |each: &dyn Fn(&String) -> String| {
                    strings.iter().map(each).collect::<Vec<_>>().join("|")
                };
                let regex = match mode {
                    16 => format!("(?:{})", alternatives(&literal)),
                    2 => alternatives(&pattern),
                    1 => format!("^(?s:{})$", alternatives(&pattern)),
                    8 => format!("^(?:{})$", alternatives(&literal)),
                    other => return Some(format!("the test type {other} is not known")),
                };
                checks.push(json!({ "regex": regex }));
            }
            _ => {
                for s in &strings {
                    checks.push(match mode {
                        16 => json!({ "contains": text(s) }),
                        2 => json!({ "regex": text(s) }),
                        1 => json!({ "regex": format!("^(?s:{})$", text(s)) }),
                        8 => json!({ "equals": text(s) }),
                        other => return Some(format!("the test type {other} is not known")),
                    });
                }
            }
        }
        if negated && any && checks.len() > 1 {
            return Some(
                "\"not\" with \"or\" (pass when any pattern does not match) is not converted"
                    .into(),
            );
        }
        let mut tests_status = false;
        for mut check in checks {
            tests_status |= check.get("status").is_some();
            if let (Some(input), Some(map)) = (&input, check.as_object_mut())
                && !map.contains_key("status")
            {
                map.insert("in".into(), input.clone());
            }
            out.push(if negated {
                json!({ "not": check })
            } else {
                check
            });
        }
        // "Ignore Status": the status alone does not fail the request. A negated status check
        // only excludes codes, so it needs this too.
        if ignore_status && (!tests_status || negated) {
            out.push(any_status());
        }
        None
    }
}

/// XPath2 namespaces, one `prefix=uri` per line, as a map.
pub(super) fn namespaces(raw: &str) -> Map<String, Value> {
    raw.lines()
        .filter_map(|line| line.split_once('='))
        .map(|(prefix, uri)| (prefix.trim().to_owned(), json!(uri.trim())))
        .filter(|(prefix, _)| !prefix.is_empty())
        .collect()
}
