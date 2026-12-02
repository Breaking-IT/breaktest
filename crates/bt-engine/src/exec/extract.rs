//! Running extractors on a response.

use super::*;
use std::borrow::Cow;

impl<'p> User<'p> {
    /// The text an extractor reads or an assertion tests.
    pub(super) fn input_text<'s>(&self, input: In, seen: &'s Seen<'_>) -> Cow<'s, str> {
        let response = seen.response;
        match input {
            In::Body => Cow::Borrowed(seen.text.as_ref()),
            In::Headers => Cow::Owned(
                response
                    .headers
                    .iter()
                    .filter_map(|(name, value)| {
                        value.to_str().ok().map(|v| format!("{name}: {v}\r\n"))
                    })
                    .collect(),
            ),
            In::Status => Cow::Owned(response.status.to_string()),
            In::Url => Cow::Owned(seen.prepared.map(|p| p.url.to_string()).unwrap_or_default()),
            In::RequestHeaders => match (response.wire.as_ref(), seen.prepared) {
                (Some(wire), _) => Cow::Borrowed(wire.request.as_str()),
                (None, Some(prepared)) => {
                    let mut head = format!("{} {}\r\n", prepared.method, prepared.url);
                    for (name, value) in &prepared.headers {
                        head.push_str(&format!("{name}: {}\r\n", value.to_str().unwrap_or("")));
                    }
                    Cow::Owned(head)
                }
                (None, None) => Cow::Borrowed(""),
            },
            In::Variable(slot) => Cow::Owned(self.vars.borrow()[slot].clone().unwrap_or_default()),
        }
    }

    /// The compiled regular expression.
    pub(super) fn pattern<'r>(
        &self,
        rx: &'r Rx,
    ) -> Result<Cow<'r, bt_plan::pattern::Pattern>, String> {
        match rx {
            Rx::Static(pattern) => Ok(Cow::Borrowed(pattern)),
        }
    }

    pub(super) fn extract(&self, request: &Request, seen: &Seen, problems: &mut Vec<String>) {
        let mut html_body = None;
        for extractor in request.extract.iter() {
            let text = self.input_text(extractor.from, seen);
            let mut found: Vec<String> = Vec::new();
            // All and random need the complete match set.
            let limit = match extractor.which {
                Which::First => 1,
                Which::Nth(n) => n,
                Which::All | Which::Random => usize::MAX,
            };
            // A regex's groups of every match, for JMeter's `_N_gK` names.
            let mut groups = Vec::new();
            if extractor.jmeter_names
                && let Source::Regex(rx, _) | Source::RegexTemplate(rx, _) = &extractor.source
                && let Ok(pattern) = self.pattern(rx)
            {
                pattern.groups_of_each(&text, &mut groups);
            }
            match &extractor.source {
                Source::Regex(rx, group) => match self.pattern(rx) {
                    Ok(pattern) => {
                        let group = if pattern.captures_len() > *group {
                            *group
                        } else {
                            0
                        };
                        pattern.group_of_up_to(&text, group, limit, &mut found);
                    }
                    Err(message) => {
                        problems.push(format!(
                            "extractor `{}`: {message}",
                            self.program
                                .vars
                                .get(extractor.slot)
                                .map(String::as_str)
                                .unwrap_or("flow extraction")
                        ));
                        continue;
                    }
                },
                Source::RegexTemplate(rx, parts) => match self.pattern(rx) {
                    Ok(pattern) => pattern.template_of_up_to(&text, parts, limit, &mut found),
                    Err(message) => {
                        problems.push(format!(
                            "extractor `{}`: {message}",
                            self.program
                                .vars
                                .get(extractor.slot)
                                .map(String::as_str)
                                .unwrap_or("flow extraction")
                        ));
                        continue;
                    }
                },
                Source::JsonPath(path) => {
                    let parsed;
                    let value = if extractor.from == In::Body {
                        seen.json()
                    } else {
                        parsed = serde_json::from_str::<serde_json::Value>(&text).ok();
                        parsed.as_ref()
                    };
                    if let Some(value) = value {
                        found.extend(path.query(value).all().into_iter().map(json_text));
                    }
                }
                Source::Css(selector, attribute) => {
                    let other;
                    let document = if extractor.from == In::Body {
                        html_body.get_or_insert_with(|| scraper::Html::parse_document(&text))
                    } else {
                        other = scraper::Html::parse_document(&text);
                        &other
                    };
                    found.extend(
                        document
                            .select(selector)
                            .filter_map(|node| match attribute {
                                Some(name) => node.value().attr(name.as_str()).map(str::to_owned),
                                None => Some(node.text().collect::<String>()),
                            })
                            .take(limit),
                    );
                }
                Source::XPath(xpath) => xpath.select(&text, &mut found),
                Source::Header(name) if extractor.from == In::RequestHeaders => {
                    for line in text.lines().skip(1) {
                        if let Some((key, value)) = line.split_once(':')
                            && key.trim().eq_ignore_ascii_case(name.as_str())
                        {
                            found.push(value.trim().to_owned());
                        }
                    }
                }
                Source::Header(name) => found.extend(
                    seen.response
                        .headers
                        .get_all(name)
                        .iter()
                        .filter_map(|v| v.to_str().ok().map(str::to_owned)),
                ),
                Source::Boundary(left, right) => {
                    let mut rest: &str = &text;
                    while let Some(start) = rest.find(left.as_str()) {
                        let after = &rest[start + left.len()..];
                        match after.find(right.as_str()) {
                            Some(end) => {
                                found.push(after[..end].to_owned());
                                rest = &after[end + right.len()..];
                            }
                            None => break,
                        }
                    }
                }
                Source::Whole => found.push(text.into_owned()),
            }
            // The match taken, by its place among the matches.
            let index = match extractor.which {
                _ if found.is_empty() => None,
                Which::First => Some(0),
                Which::Random => Some(self.rng.borrow_mut().usize(0..found.len())),
                Which::Nth(n) => Some(n - 1),
                Which::All => None,
            };
            if extractor.jmeter_names {
                let mut numbered = Vec::new();
                if matches!(extractor.which, Which::All) {
                    // JMeter's names: each match (`_N`), its groups (`_N_gK`) and the count.
                    numbered.push(("_matchNr".to_owned(), found.len().to_string()));
                    for (i, value) in found.iter().enumerate() {
                        numbered.push((format!("_{}", i + 1), value.clone()));
                        for (k, group) in groups.get(i).into_iter().flatten().enumerate() {
                            numbered.push((format!("_{}_g{k}", i + 1), group.clone()));
                        }
                    }
                } else if let Some(taken) = index.and_then(|i| groups.get(i)) {
                    // One match: its groups (`_gK`) and how many there are (`_g`).
                    numbered.push(("_g".to_owned(), (taken.len() - 1).to_string()));
                    for (k, group) in taken.iter().enumerate() {
                        numbered.push((format!("_g{k}"), group.clone()));
                    }
                }
                self.numbered.borrow_mut().insert(extractor.slot, numbered);
            }
            let chosen = match extractor.which {
                Which::All if !found.is_empty() => {
                    let joined = found.join("\n");
                    self.lists.borrow_mut().insert(extractor.slot, found);
                    Some(joined)
                }
                _ => index.and_then(|i| found.into_iter().nth(i)),
            };
            if chosen.is_none() && matches!(extractor.which, Which::All) {
                self.lists.borrow_mut().remove(&extractor.slot);
            }
            match chosen.or_else(|| extractor.default.as_ref().map(|d| self.render(d))) {
                Some(value) => self.set(extractor.slot, value),
                None if extractor.required => problems.push(format!(
                    "extractor `{}` found nothing: {}",
                    self.program
                        .vars
                        .get(extractor.slot)
                        .map(String::as_str)
                        .unwrap_or("flow extraction"),
                    extractor.what
                )),
                None => {}
            }
        }
    }
}
