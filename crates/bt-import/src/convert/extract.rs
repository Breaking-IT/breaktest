//! Extractors.

use super::*;

/// JMeter's match number: 1 or blank is the first match, 0 a random one, negative all.
fn which(raw: &str, notes: &mut Vec<String>) -> Option<Value> {
    match raw.trim().parse::<i64>() {
        Ok(0) => Some(json!("random")),
        Ok(n) if n < 0 => {
            notes.push("all matches: the variables name_1, name_2, … and name_matchNr are not created yet (WP4)".into());
            Some(json!("all"))
        }
        Ok(n) if n > 1 => Some(json!(n)),
        _ => None,
    }
}

impl Converter<'_> {
    /// One extractor element as `name: {...}` entries.
    pub(super) fn extractor(&mut self, element: &Element) -> Vec<(String, Value)> {
        let mut notes: Vec<String> = Vec::new();
        let mut out = Vec::new();
        // JMeter leaves the variable alone when nothing matches; a plan extractor without a
        // default fails the request. Until `required` exists (WP4), a default keeps the
        // request passing unless the JMX asks for a failure.
        let fallback = |prefix: &str, default_key: &str, element: &Element| -> Option<Value> {
            let given = element.text(default_key);
            if element.flag(&format!("{prefix}.fail_on_no_match"), false) && given.is_empty() { None } else { Some(json!(text(given))) }
        };
        let entry = |name: &str, mut body: Map<String, Value>, selected: Option<Value>, default: Option<Value>| {
            if let Some(selected) = selected {
                body.insert("match".into(), selected);
            }
            if let Some(default) = default {
                body.insert("default".into(), default);
            }
            if name.trim().is_empty() { None } else { Some((name.trim().to_owned(), Value::Object(body))) }
        };
        match element.class.as_str() {
            "RegexExtractor" => {
                let mut body = Map::new();
                match element.text("RegexExtractor.useHeaders").trim() {
                    "" | "false" => {}
                    "true" => {
                        body.insert("source".into(), json!("responseHeaders"));
                    }
                    other => notes.push(format!("extracting from `{other}` is not converted yet (WP4); the body is used")),
                }
                body.insert("regex".into(), json!(text(element.text("RegexExtractor.regex"))));
                match element.text("RegexExtractor.template").trim() {
                    "" | "$1$" => {}
                    "$0$" => {
                        body.insert("group".into(), json!(0));
                    }
                    template => match template.strip_prefix('$').and_then(|t| t.strip_suffix('$')).and_then(|n| n.parse::<u32>().ok()) {
                        Some(group) => {
                            body.insert("group".into(), json!(group));
                        }
                        None => notes.push(format!("the template `{template}` joins several groups; group 1 is used")),
                    },
                }
                let selected = which(element.text("RegexExtractor.match_number"), &mut notes);
                out.extend(entry(element.text("RegexExtractor.refname"), body, selected, fallback("RegexExtractor", "RegexExtractor.default", element)));
            }
            "JSONPostProcessor" => {
                let split = |name: &str| element.text(name).split(';').map(str::to_owned).collect::<Vec<_>>();
                let (names, paths, numbers, defaults) = (split("JSONPostProcessor.referenceNames"), split("JSONPostProcessor.jsonPathExprs"), split("JSONPostProcessor.match_numbers"), split("JSONPostProcessor.defaultValues"));
                for (index, name) in names.iter().enumerate() {
                    let mut body = Map::new();
                    body.insert("jsonpath".into(), json!(text(paths.get(index).map(String::as_str).unwrap_or("").trim())));
                    let selected = which(numbers.get(index).map(String::as_str).unwrap_or(""), &mut notes);
                    let given = defaults.get(index).cloned().unwrap_or_default();
                    let default = if element.flag("JSONPostProcessor.fail_on_no_match", false) && given.is_empty() { None } else { Some(json!(text(&given))) };
                    out.extend(entry(name, body, selected, default));
                }
            }
            "BoundaryExtractor" => {
                let mut body = Map::new();
                body.insert("boundary".into(), json!({ "left": text(element.text("BoundaryExtractor.lboundary")), "right": text(element.text("BoundaryExtractor.rboundary")) }));
                let selected = which(element.text("BoundaryExtractor.match_number"), &mut notes);
                out.extend(entry(element.text("BoundaryExtractor.refname"), body, selected, fallback("BoundaryExtractor", "BoundaryExtractor.default", element)));
            }
            "HtmlExtractor" => {
                let mut body = Map::new();
                body.insert("css".into(), json!(text(element.text("HtmlExtractor.expr"))));
                if let Some(attribute) = element.given("HtmlExtractor.attribute") {
                    body.insert("group".into(), json!(text(attribute)));
                }
                let selected = which(element.text("HtmlExtractor.match_number"), &mut notes);
                out.extend(entry(element.text("HtmlExtractor.refname"), body, selected, fallback("HtmlExtractor", "HtmlExtractor.default", element)));
            }
            "XPathExtractor" | "XPath2Extractor" => {
                let prefix = if element.class == "XPath2Extractor" { "XPathExtractor2" } else { "XPathExtractor" };
                let mut body = Map::new();
                body.insert("xpath".into(), json!(text(element.text(&format!("{prefix}.xpathQuery")))));
                let selected = which(element.text(&format!("{prefix}.matchNumber")), &mut notes);
                if element.given(&format!("{prefix}.namespaces")).is_some() {
                    notes.push("namespaces are not converted (WP4)".into());
                }
                out.extend(entry(element.text(&format!("{prefix}.refname")), body, selected, fallback(prefix, &format!("{prefix}.default"), element)));
            }
            _ => {
                self.other(element);
                return out;
            }
        }
        if element.text("Sample.scope").trim() == "variable" {
            notes.push("extracting from a variable is not converted yet (WP4); the response is used".into());
        }
        if out.is_empty() {
            notes.push("the extractor has no variable name".into());
        }
        self.record(element, if notes.is_empty() { Outcome::Converted } else { Outcome::Review(notes.join("; ")) });
        out
    }
}
