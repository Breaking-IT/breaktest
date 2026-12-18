use super::{Builder, Call, Expr, args, chain, method, word};
use crate::report::Outcome;
use serde_json::{Value, json};

impl Builder<'_> {
    pub(super) fn request(&mut self, calls: &[Call<'_>]) -> Value {
        let http = &calls[0];
        let verb = method(calls).expect("indexed HTTP builder");
        let name = self.value(http.params).unwrap_or_else(|| {
            self.note(http.name, "Restore dynamic request name");
            format!("Request at line {}", http.name.line)
        });
        let mut url = self.endpoint(verb.params).unwrap_or_else(|| {
            self.note(verb.name, "Restore computed URL");
            "https://unresolved.invalid/".into()
        });
        let target =
            if url.starts_with("http://") || url.starts_with("https://") || url.starts_with("${") {
                "url"
            } else {
                if !url.starts_with('/') {
                    url.insert(0, '/')
                }
                "path"
            };
        let mut req = json!({"name":name,"method":verb.name.word.to_uppercase(),(target):url});
        let mut checks = vec![];
        for call in &calls[1..] {
            let key = call.name.word.as_str();
            let params: Vec<_> = args(call.params).collect();
            match key {
                "get" | "post" | "put" | "delete" | "patch" | "head" | "options" => continue,
                "header" | "queryParam" | "formParam" => {
                    if let [a, b] = params.as_slice()
                        && let (Some(k), Some(v)) = (self.value(a), self.value(b))
                    {
                        if key == "formParam"
                            && req.get("body").is_some_and(|body| !body.is_object())
                        {
                            self.note(call.name, "Review mixed raw and form body");
                            continue;
                        }
                        let dest = match key {
                            "header" => &mut req["headers"],
                            "queryParam" => &mut req["query"],
                            _ => &mut req["body"]["form"],
                        };
                        if dest.get(&k).is_some() {
                            self.note(call.name, "Review duplicate parameter. Last value retained")
                        }
                        dest[k] = v.into();
                        continue;
                    }
                }
                "headers" => {
                    if let Some(headers) = self.headers(call.params) {
                        for (k, v) in headers {
                            req["headers"][k] = v.into()
                        }
                        continue;
                    }
                }
                "body" if word(call.params) == "StringBody" => {
                    if let Some(body) = chain(call.params)
                        .first()
                        .and_then(|c| self.value(c.params))
                    {
                        req["body"] = body.into();
                        continue;
                    }
                }
                "asJson" | "asXml" | "asJSON" | "asXML" => {
                    let mime = if key.eq_ignore_ascii_case("asJson") {
                        "application/json"
                    } else {
                        "application/xml"
                    };
                    req["headers"]["Content-Type"] = mime.into();
                    req["headers"]["Accept"] = mime.into();
                    continue;
                }
                "disableFollowRedirect" => {
                    req["followRedirects"] = false.into();
                    continue;
                }
                "check" => {
                    for expr in params {
                        if self.check(expr, &mut req, &mut checks).is_some() {
                            self.result.report.record("check", "", Outcome::Converted);
                        } else {
                            self.note(&expr[0], "Translate response check or extractor")
                        }
                    }
                    continue;
                }
                _ => {}
            }
            self.note(call.name, "Translate request option or computed value");
        }
        if !checks.iter().any(|c| c.get("status").is_some()) {
            checks.push(json!({"status":["2xx",304]}));
        }
        req["assert"] = checks.into();
        self.result.report.requests += 1;
        self.result.report.record("http", "", Outcome::Converted);
        json!({"request":req})
    }

    fn headers(&self, expr: Expr<'_>) -> Option<Vec<(String, String)>> {
        let map = match expr {
            [name] => self.index.resolve(name, self.paths, None)?,
            _ => expr,
        };
        let calls = chain(map);
        let params = calls.last()?.params;
        match word(map) {
            "Map" if calls.len() == 1 => args(params)
                .map(|pair| {
                    let index = pair.iter().position(|t| t.word == "->")?;
                    Some((self.value(&pair[..index])?, self.value(&pair[index + 1..])?))
                })
                .collect(),
            "Map" if calls.last()?.name.word == "of" => {
                let mut values = args(params);
                let mut pairs = vec![];
                while let Some(k) = values.next() {
                    pairs.push((self.value(k)?, self.value(values.next()?)?))
                }
                Some(pairs)
            }
            _ => None,
        }
    }

    fn check(&self, expr: Expr<'_>, req: &mut Value, checks: &mut Vec<Value>) -> Option<()> {
        let calls = chain(expr);
        let first = calls.first()?;
        let kind = first.name.word.as_str();
        let mut selector = match kind {
            "jsonPath" => "jsonpath",
            "header" | "regex" | "xpath" | "css" => kind,
            "status" | "bodyString" | "substring" => "",
            _ => return None,
        };
        let mut extract = json!({});
        let mut assertion = json!({});
        if !selector.is_empty() || kind == "substring" {
            let mut params = args(first.params);
            let value = self.value(params.next()?)?;
            if !selector.is_empty() {
                extract[selector] = json!(value)
            }
            if kind == "css"
                && let Some(attr) = params.next()
            {
                extract["group"] = self.value(attr)?.into()
            }
            assertion = match kind {
                "header" => json!({"header":{"name":value}}),
                "substring" => json!({"contains":value}),
                "regex" | "jsonPath" => json!({(selector):value}),
                _ => json!({}),
            };
        }
        let mut save = None;
        let mut compare = false;
        let mut negate = false;
        for c in &calls[1..] {
            match c.name.word.as_str() {
                "saveAs" => save = Some(self.value(c.params)?),
                "find" if c.params.is_empty() => {}
                "findAll" => extract["which"] = "all".into(),
                "optional" => extract["required"] = false.into(),
                "exists" => compare = true,
                "notExists" => {
                    compare = true;
                    negate = true
                }
                "is" | "in" if kind == "status" => {
                    let codes: Vec<_> = args(c.params)
                        .map(|p| self.value(p)?.parse::<u16>().ok())
                        .collect::<Option<_>>()?;
                    if codes.is_empty() {
                        return None;
                    }
                    assertion["status"] = json!(codes);
                    compare = true;
                }
                "is" | "not" if matches!(kind, "bodyString" | "header" | "jsonPath") => {
                    negate = c.name.word == "not";
                    let value = self.value(c.params)?;
                    if kind == "header" {
                        assertion["header"]["equals"] = value.into()
                    } else {
                        assertion["equals"] = value.into()
                    }
                    compare = true;
                }
                _ => return None,
            }
        }
        if save.is_none() || compare {
            if assertion == json!({}) {
                return None;
            }
            checks.push(if negate {
                json!({"not":assertion})
            } else {
                assertion
            });
        }
        if let Some(name) = save {
            if matches!(kind, "bodyString" | "status") {
                selector = "regex";
                extract[selector] = "(?s)^(.*)$".into();
                if kind == "status" {
                    extract["from"] = "status".into()
                }
            }
            if selector.is_empty() || req["extract"].get(&name).is_some() {
                return None;
            }
            req["extract"][name] = extract;
        }
        Some(())
    }
}
