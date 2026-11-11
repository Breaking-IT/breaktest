//! Running extractors on a response.

use super::*;

impl<'p> User<'p> {
    pub(super) fn extract(&self, request: &Request, seen: &Seen, problems: &mut Vec<String>) {
        let (response, text) = (seen.response, &seen.text);
        for extractor in &request.extract {
            let header_text;
            let text = match extractor.input {
                bt_plan::model::ExtractInput::Body => text.as_ref(),
                bt_plan::model::ExtractInput::ResponseHeaders => {
                    header_text = response.headers.iter().filter_map(|(name,value)| value.to_str().ok().map(|v| format!("{name}: {v}\r\n"))).collect::<String>();
                    &header_text
                }
            };
            let found: Vec<String> = match &extractor.source {
                Source::Regex(regex, group) => regex.captures_iter(&text).filter_map(|c| c.get(*group).map(|m| m.as_str().to_owned())).collect(),
                Source::JsonPath(path) => match seen.json() {
                    Some(value) => path.query(value).all().into_iter().map(json_text).collect(),
                    None => Vec::new(),
                },
                Source::Css(selector, attribute) => {
                    let document = scraper::Html::parse_document(&text);
                    document.select(selector).filter_map(|node| match attribute {
                        Some(name) => node.value().attr(name.as_str()).map(str::to_owned),
                        None => Some(node.text().collect::<String>()),
                    }).collect()
                },
                Source::Header(name) => response.headers.get_all(name).iter().filter_map(|v| v.to_str().ok().map(str::to_owned)).collect(),
                Source::Boundary(left, right) => {
                    let mut out = Vec::new();
                    let mut rest: &str = &text;
                    while let Some(start) = rest.find(left.as_str()) {
                        let after = &rest[start + left.len()..];
                        match after.find(right.as_str()) {
                            Some(end) => {
                                out.push(after[..end].to_owned());
                                rest = &after[end + right.len()..];
                            }
                            None => break,
                        }
                    }
                    out
                }
            };
            let chosen = match extractor.which {
                _ if found.is_empty() => None,
                Which::First => found.into_iter().next(),
                Which::Random => {
                    let index = self.rng.borrow_mut().usize(0..found.len());
                    found.into_iter().nth(index)
                }
                Which::Nth(n) => found.into_iter().nth(n - 1),
                Which::All => Some(found.join("\n")),
            };
            match chosen.or_else(|| extractor.default.as_ref().map(|d| self.render(d))) {
                Some(value) => self.set(extractor.slot, value),
                None => problems.push(format!("extractor `{}` found nothing", self.program.vars[extractor.slot])),
            }
        }
    }
}
