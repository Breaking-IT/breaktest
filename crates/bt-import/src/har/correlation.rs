//! What the requests send and the responses hand out, for correlation.
use super::{
    Connection, Entry, Har, Options, escape, exportable_in, is_form, kept, split_url,
    without_sec_headers,
};
use crate::Error;
use std::collections::HashMap;

/// The kept requests as correlation exchanges: what each sends, as the plan will write it.
pub(super) fn exchanges(
    kept: &[&Entry],
    connection: &Connection,
) -> Vec<crate::correlate::Exchange> {
    use crate::correlate::{Context, Exchange};
    kept.iter()
        .map(|entry| {
            let (_, rest) = split_url(&entry.url);
            let mut request = vec![(Context::Raw, rest.to_owned())];
            if let Some((_, query)) = rest.split_once('?') {
                for pair in query.split('&') {
                    request.push((
                        Context::Decoded,
                        crate::percent::decode_form(
                            pair.split_once('=').map(|(_, v)| v).unwrap_or(""),
                        ),
                    ));
                }
            }
            request.extend(
                entry
                    .headers
                    .iter()
                    .filter(|(n, _)| exportable_in(n, connection))
                    .map(|(_, v)| (Context::Raw, v.clone())),
            );
            if let Some(post) = &entry.post {
                if let Some(text) = &post.text {
                    request.push((Context::Raw, text.clone()));
                    if is_form(&post.mime) {
                        request.extend(text.split('&').map(|p| {
                            (
                                Context::Decoded,
                                crate::percent::decode_form(
                                    p.split_once('=').map(|(_, v)| v).unwrap_or(""),
                                ),
                            )
                        }));
                    }
                }
                request.extend(
                    post.params
                        .iter()
                        .filter(|p| p.file_name.is_none())
                        .map(|p| (Context::Decoded, p.value.clone())),
                );
            }
            let (path, _) = rest.split_once('?').unwrap_or((rest, ""));
            Exchange {
                request,
                response_headers: entry.response_headers.clone(),
                response_body: entry.response_body.clone().filter(|_| {
                    let header = entry
                        .response_headers
                        .iter()
                        .find(|(n, _)| n.eq_ignore_ascii_case("content-type"))
                        .map(|(_, v)| v.as_str());
                    crate::correlate::scannable(header.unwrap_or(&entry.response_mime))
                }),
                label: format!("{} {path}", entry.method),
            }
        })
        .collect()
}

/// The correlations proposed for a recording with these options (hosts decide what is kept).
pub fn proposals(har: &Har, options: &Options) -> Result<Vec<crate::correlate::Proposal>, Error> {
    let stripped;
    let har = if options.include_sec_headers {
        har
    } else {
        stripped = without_sec_headers(har);
        &stripped
    };
    let rules = crate::correlate::load_rules(&options.correlation.rule_files)?;
    let (kept, _) = kept(har, options);
    Ok(crate::correlate::propose(
        &exchanges(&kept, &har.connection),
        &rules,
    ))
}

/// The applied correlations, by entry.
#[derive(Default)]
pub(super) struct Correlated {
    pub(super) applied: crate::correlate::Applied,
    /// Entry index to position among the kept entries.
    pub(super) position: HashMap<usize, usize>,
}

impl Correlated {
    pub(super) fn position(&self, entry: &Entry) -> usize {
        self.position
            .get(&entry.index)
            .copied()
            .unwrap_or(usize::MAX)
    }

    /// Entry indexes of the sources whose values this entry sends.
    pub(super) fn sources_of(&self, entry: &Entry) -> Vec<usize> {
        let sources = self.applied.sources_of(self.position(entry));
        if sources.is_empty() {
            return sources;
        }
        self.position
            .iter()
            .filter(|(_, position)| sources.contains(position))
            .map(|(index, _)| *index)
            .collect()
    }

    /// Recorded text as a plan template, correlated values replaced.
    pub(super) fn text(
        &self,
        entry: &Entry,
        text: &str,
        context: crate::correlate::Context,
    ) -> String {
        self.applied
            .substitute(self.position(entry), &escape(text), context)
    }
}
