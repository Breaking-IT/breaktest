//! What an import did: per element type, what needs review, what is not converted.

use serde::Serialize;
use std::collections::BTreeMap;

/// How one element fared.
pub enum Outcome {
    Converted,
    /// Converted, but someone must look at it.
    Review(String),
    /// Not converted yet: the engine feature is planned in this work package.
    Pending(&'static str),
    /// Has no meaning in a plan (listeners, recorder settings).
    Ignored,
    /// Outside what the engine does.
    Unsupported(String),
}

#[derive(Debug, Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Tally {
    pub converted: usize,
    pub review: usize,
    pub pending: usize,
    pub ignored: usize,
    pub unsupported: usize,
    pub disabled: usize,
    /// The work package that will convert this element, when it is pending.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub package: Option<&'static str>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Note {
    /// Names from the test plan down to the element.
    pub path: String,
    pub element: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Script {
    /// Hash of the source without surrounding space and with Unix line ends.
    pub hash: String,
    pub language: String,
    pub lines: usize,
    /// The file the original source was written to.
    pub file: String,
    pub status: &'static str,
    /// How many elements carry this same script.
    pub uses: usize,
    /// The first element that carries it: its JMeter class and name.
    pub element: String,
    pub name: String,
}

#[derive(Debug, Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_format: Option<&'static str>,
    /// Requests written to the plan.
    pub requests: usize,
    pub flows: usize,
    /// Per JMeter element type.
    pub elements: BTreeMap<String, Tally>,
    pub review: Vec<Note>,
    pub unsupported: Vec<Note>,
    /// JMeter functions (`${__name(...)}`) left in the plan's text, with their number of uses.
    pub functions: BTreeMap<String, usize>,
    pub scripts: Vec<Script>,
    /// Correlations applied from the recorded responses of a BreakTest archive.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub correlations: Vec<String>,
    /// Places in the TypeScript that do not say what the JMX said, each marked there with a
    /// `TODO(bt import)` or `REVIEW(bt import)` comment: to translate, approximated, left out.
    pub manual: Vec<bt_codegen::Manual>,
}

impl Report {
    pub fn record(&mut self, class: &str, path: &str, outcome: Outcome) {
        let tally = self.elements.entry(class.to_owned()).or_default();
        let note = |reason: String| Note {
            path: path.to_owned(),
            element: class.to_owned(),
            reason,
        };
        match outcome {
            Outcome::Converted => tally.converted += 1,
            Outcome::Review(reason) => {
                tally.review += 1;
                self.review.push(note(reason));
            }
            Outcome::Pending(package) => {
                tally.pending += 1;
                tally.package = Some(package);
                self.unsupported
                    .push(note(format!("not converted yet ({package})")));
            }
            Outcome::Ignored => tally.ignored += 1,
            Outcome::Unsupported(reason) => {
                tally.unsupported += 1;
                self.unsupported.push(note(reason));
            }
        }
    }

    pub fn disabled(&mut self, class: &str) {
        self.elements.entry(class.to_owned()).or_default().disabled += 1;
    }

    /// One line for a person.
    pub fn summary(&self) -> String {
        if self.source_format == Some("gatling") {
            return format!(
                "{} requests in {} flows, {} to review, {} unsupported",
                self.requests,
                self.flows,
                self.review.len(),
                self.unsupported.len()
            );
        }
        let total = |pick: fn(&Tally) -> usize| self.elements.values().map(pick).sum::<usize>();
        format!(
            "{} requests in {} flows; elements: {} converted, {} to review, {} not converted yet, {} unsupported, {} ignored, {} disabled; {} scripts to translate; {} JMeter function uses",
            self.requests,
            self.flows,
            total(|t| t.converted),
            total(|t| t.review),
            total(|t| t.pending),
            total(|t| t.unsupported),
            total(|t| t.ignored),
            total(|t| t.disabled),
            self.scripts.len(),
            self.functions.values().sum::<usize>(),
        ) + &if self.correlations.is_empty() {
            String::new()
        } else {
            format!("; {} correlations applied", self.correlations.len())
        } + &if self.manual.is_empty() {
            String::new()
        } else {
            use bt_codegen::Status;
            let count = |status: Status| self.manual.iter().filter(|m| m.status == status).count();
            format!(
                "; in the TypeScript: {} TODO, {} approximated, {} left out (search for \"(bt import)\")",
                count(Status::Todo),
                count(Status::Approximated),
                count(Status::LeftOut)
            )
        }
    }
}
