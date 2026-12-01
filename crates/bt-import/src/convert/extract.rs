//! Extractors.

use super::*;

/// JMeter's match number: 1 or blank is the first match, 0 a random one, negative all.
fn which(raw: &str) -> Option<Value> {
    match raw.trim().parse::<i64>() {
        Ok(0) => Some(json!("random")),
        // All matches; `entry` adds `compat: jmeterNames` for name_1 … name_matchNr.
        Ok(n) if n < 0 => Some(json!("all")),
        Ok(n) if n > 1 => Some(json!(n)),
        _ => None,
    }
}

/// What an extractor does when nothing matches.
enum Fallback {
    /// The request fails.
    Required,
    /// The variable gets this value.
    Default(Value),
    /// The variable keeps its value.
    Keep,
}

impl Converter<'_> {
    /// One extractor element as `name: {...}` entries.
    pub(super) fn extractor(&mut self, element: &Element) -> Vec<(String, Value)> {
        let mut notes: Vec<String> = Vec::new();
        let mut out = Vec::new();
        // What JMeter does when nothing matches: with "fail on no match" the sample fails;
        // with a default (or "use empty default value") the variable gets it; otherwise the
        // variable keeps its value, which is `required: false`.
        let fallback = |prefix: &str, default_key: &str, element: &Element| -> Fallback {
            let given = element.text(default_key);
            if element.flag(&format!("{prefix}.fail_on_no_match"), false) && given.is_empty() {
                Fallback::Required
            } else if !given.is_empty()
                || element.flag(&format!("{prefix}.default_empty_value"), false)
            {
                Fallback::Default(json!(text(given)))
            } else {
                Fallback::Keep
            }
        };
        let entry = |name: &str,
                     mut body: Map<String, Value>,
                     selected: Option<Value>,
                     fallback: Fallback| {
            if let Some(selected) = selected {
                if selected == json!("all") {
                    body.insert("compat".into(), json!("jmeterNames"));
                }
                body.insert("which".into(), selected);
            }
            match fallback {
                Fallback::Required => {}
                Fallback::Default(default) => {
                    body.insert("default".into(), default);
                }
                Fallback::Keep => {
                    body.insert("required".into(), json!(false));
                }
            }
            if name.trim().is_empty() {
                None
            } else {
                Some((name.trim().to_owned(), Value::Object(body)))
            }
        };
        match element.class.as_str() {
            "RegexExtractor" => {
                let mut body = Map::new();
                match element.text("RegexExtractor.useHeaders").trim() {
                    "" | "false" => {}
                    "true" => {
                        body.insert("from".into(), json!("headers"));
                    }
                    "request_headers" => {
                        body.insert("from".into(), json!("requestHeaders"));
                    }
                    "URL" => {
                        body.insert("from".into(), json!("url"));
                    }
                    "code" => {
                        body.insert("from".into(), json!("status"));
                    }
                    "unescaped" => notes.push(
                        "JMeter unescapes HTML in the body first; the body is used as it is".into(),
                    ),
                    "as_document" => notes.push(
                        "JMeter reads the body as a document (Tika); the plain body is used".into(),
                    ),
                    "message" => {
                        notes.push("the response message is not available; the body is used".into())
                    }
                    other => notes.push(format!(
                        "extracting from `{other}` is not converted; the body is used"
                    )),
                }
                body.insert(
                    "regex".into(),
                    json!(text(element.text("RegexExtractor.regex"))),
                );
                match element.text("RegexExtractor.template").trim() {
                    "" | "$1$" => {}
                    "$0$" => {
                        body.insert("group".into(), json!(0));
                    }
                    template => match template
                        .strip_prefix('$')
                        .and_then(|t| t.strip_suffix('$'))
                        .and_then(|n| n.parse::<u32>().ok())
                    {
                        Some(group) => {
                            body.insert("group".into(), json!(group));
                        }
                        None if bt_plan::pattern::parse_template(template)
                            .iter()
                            .any(|p| matches!(p, bt_plan::pattern::TemplatePart::Group(_))) =>
                        {
                            body.insert("template".into(), json!(text(template)));
                        }
                        None => notes.push(format!(
                            "the template `{template}` names no group; group 1 is used"
                        )),
                    },
                }
                let selected = which(element.text("RegexExtractor.match_number"));
                // One match whose groups the plan reads as `${name_g1}`: JMeter's names too.
                if selected != Some(json!("all"))
                    && self
                        .group_reads
                        .contains(element.text("RegexExtractor.refname").trim())
                {
                    body.insert("compat".into(), json!("jmeterNames"));
                }
                out.extend(entry(
                    element.text("RegexExtractor.refname"),
                    body,
                    selected,
                    fallback("RegexExtractor", "RegexExtractor.default", element),
                ));
            }
            "JSONPostProcessor" => {
                let split = |name: &str| {
                    element
                        .text(name)
                        .split(';')
                        .map(str::to_owned)
                        .collect::<Vec<_>>()
                };
                let (names, paths, numbers, defaults) = (
                    split("JSONPostProcessor.referenceNames"),
                    split("JSONPostProcessor.jsonPathExprs"),
                    split("JSONPostProcessor.match_numbers"),
                    split("JSONPostProcessor.defaultValues"),
                );
                for (index, name) in names.iter().enumerate() {
                    let mut body = Map::new();
                    body.insert(
                        "jsonpath".into(),
                        json!(text(
                            paths.get(index).map(String::as_str).unwrap_or("").trim()
                        )),
                    );
                    let selected = which(numbers.get(index).map(String::as_str).unwrap_or(""));
                    let given = defaults.get(index).cloned().unwrap_or_default();
                    // The JSON extractor always writes its default, also an empty one.
                    let default = if element.flag("JSONPostProcessor.fail_on_no_match", false)
                        && given.is_empty()
                    {
                        Fallback::Required
                    } else {
                        Fallback::Default(json!(text(&given)))
                    };
                    out.extend(entry(name, body, selected, default));
                }
            }
            "BoundaryExtractor" => {
                let mut body = Map::new();
                body.insert("boundary".into(), json!({ "left": text(element.text("BoundaryExtractor.lboundary")), "right": text(element.text("BoundaryExtractor.rboundary")) }));
                let selected = which(element.text("BoundaryExtractor.match_number"));
                out.extend(entry(
                    element.text("BoundaryExtractor.refname"),
                    body,
                    selected,
                    fallback("BoundaryExtractor", "BoundaryExtractor.default", element),
                ));
            }
            "HtmlExtractor" => {
                let mut body = Map::new();
                body.insert(
                    "css".into(),
                    json!(text(element.text("HtmlExtractor.expr"))),
                );
                if let Some(attribute) = element.given("HtmlExtractor.attribute") {
                    body.insert("group".into(), json!(text(attribute)));
                }
                let selected = which(element.text("HtmlExtractor.match_number"));
                out.extend(entry(
                    element.text("HtmlExtractor.refname"),
                    body,
                    selected,
                    fallback("HtmlExtractor", "HtmlExtractor.default", element),
                ));
            }
            "XPathExtractor" | "XPath2Extractor" => {
                let prefix = if element.class == "XPath2Extractor" {
                    "XPathExtractor2"
                } else {
                    "XPathExtractor"
                };
                let mut body = Map::new();
                body.insert(
                    "xpath".into(),
                    json!(text(element.text(&format!("{prefix}.xpathQuery")))),
                );
                let selected = which(element.text(&format!("{prefix}.matchNumber")));
                let namespaces =
                    super::assert::namespaces(element.text(&format!("{prefix}.namespaces")));
                if !namespaces.is_empty() {
                    body.insert("namespaces".into(), Value::Object(namespaces));
                }
                if element.flag(&format!("{prefix}.fragment"), false) {
                    body.insert("fragment".into(), json!(true));
                }
                out.extend(entry(
                    element.text(&format!("{prefix}.refname")),
                    body,
                    selected,
                    fallback(prefix, &format!("{prefix}.default"), element),
                ));
            }
            _ => {
                self.other(element);
                return out;
            }
        }
        // "Apply to: JMeter Variable": every extractor of the element reads that variable.
        if element.text("Sample.scope").trim() == "variable" {
            let name = element.text("Scope.variable").trim();
            if name.is_empty() {
                notes.push(
                    "the extractor applies to a variable but names none; the response is used"
                        .into(),
                );
            } else {
                for (_, body) in out.iter_mut() {
                    if let Some(map) = body.as_object_mut() {
                        map.shift_remove("source");
                        map.insert("from".into(), json!({ "variable": text(name) }));
                    }
                }
            }
        }
        // Match number -1: JMeter writes `name_1` … `name_n` and leaves `name` itself at the
        // default. The plan writes all matches to `name` (a list for forEach), so a `set`
        // after the request puts the default back, unless a ForEach reads `name` as its list.
        for (name, body) in out.iter_mut() {
            if body["which"] == "all"
                && !self.foreach_inputs.contains(name.as_str())
                && let Some(map) = body.as_object_mut()
                && let Some(default) = map.shift_remove("default")
            {
                map.insert("required".into(), json!(false));
                self.restore.push((name.clone(), default));
            }
        }
        if out.is_empty() {
            notes.push("the extractor has no variable name".into());
        }
        self.record(
            element,
            if notes.is_empty() {
                Outcome::Converted
            } else {
                Outcome::Review(notes.join("; "))
            },
        );
        out
    }
}
