//! Assertions.

use super::*;

impl Converter<'_> {
    /// One assertion element as `assert` entries.
    pub(super) fn assertion(&mut self, element: &Element) -> Vec<Value> {
        let mut out = Vec::new();
        let mut problem: Option<String> = None;
        match element.class.as_str() {
            "ResponseAssertion" => {
                let strings: Vec<&str> = element.list("Asserion.test_strings").iter().filter_map(|(_, p)| if let crate::jmx::Prop::Text(t) = p { Some(t.as_str()) } else { None }).collect();
                let kind = element.text("Assertion.test_type").trim().parse::<u32>().unwrap_or(16);
                let (negated, any) = (kind & 4 != 0, kind & 32 != 0);
                let field = element.text("Assertion.test_field").trim().trim_start_matches("Assertion.").to_owned();
                match (field.as_str(), kind & 0b11011) {
                    _ if any && strings.len() > 1 => problem = Some("\"or\" between several patterns is not converted yet (WP4)".into()),
                    ("response_data" | "", 16) => out.extend(strings.iter().map(|s| if negated { json!({ "notContains": text(s) }) } else { json!({ "contains": text(s) }) })),
                    ("response_data" | "", 2) if !negated => out.extend(strings.iter().map(|s| json!({ "regex": text(s) }))),
                    ("response_data" | "", 1) if !negated => out.extend(strings.iter().map(|s| json!({ "regex": format!("^(?s:{})$", text(s)) }))),
                    ("response_code", _) if !negated && !strings.is_empty() && strings.iter().all(|s| s.trim().parse::<u16>().is_ok()) => {
                        let codes: Vec<u16> = strings.iter().map(|s| s.trim().parse().unwrap()).collect();
                        out.push(if codes.len() == 1 { json!({ "status": codes[0] }) } else { json!({ "status": codes }) });
                    }
                    _ => problem = Some(format!("this check on `{}` (type {kind}) is not converted yet (WP4)", if field.is_empty() { "response_data" } else { &field })),
                }
            }
            "JSONPathAssertion" => {
                let path = text(element.text("JSON_PATH"));
                if element.flag("INVERT", false) || element.flag("ISREGEX", false) && element.flag("JSONVALIDATION", false) {
                    problem = Some("inverted and regex JSON checks are not converted yet (WP4)".into());
                } else if element.flag("JSONVALIDATION", false) {
                    out.push(json!({ "jsonpath": path, "equals": text(element.text("EXPECTED_VALUE")) }));
                } else {
                    out.push(json!({ "jsonpath": path }));
                }
            }
            "DurationAssertion" => match millis(element.text("DurationAssertion.duration")) {
                Some(limit) => out.push(json!({ "maxDuration": limit })),
                None => problem = Some("the duration is not a number of milliseconds".into()),
            },
            _ => {
                self.other(element);
                return out;
            }
        }
        self.record(element, match problem {
            None => Outcome::Converted,
            Some(reason) => Outcome::Review(reason),
        });
        out
    }
}
