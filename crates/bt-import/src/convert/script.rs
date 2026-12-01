//! Scripts are not translated: each is written out as it was, and the TypeScript marks where it
//! ran with a TODO(bt import) comment (a script sampler fails there as a transaction). The `.js`
//! placeholder that fails is what a plan read as data runs; a TypeScript import leaves it out.

use super::*;
use crate::report::Script;
use sha2::{Digest, Sha256};

impl Converter<'_> {
    /// Writes the script's source and placeholder, and returns the plan's reference to it.
    fn script_file(&mut self, element: &Element) -> Option<Value> {
        let source = element.text("script").replace("\r\n", "\n");
        let source = source.trim();
        if source.is_empty() {
            let reason = match element.given("filename") {
                Some(file) => format!("the script is in the file `{file}`, which is not read"),
                None => "the script is empty".to_owned(),
            };
            self.record(element, Outcome::Review(reason));
            return None;
        }
        let language = if element.class.starts_with("BeanShell") {
            "beanshell".to_owned()
        } else {
            element
                .given("scriptLanguage")
                .unwrap_or("groovy")
                .trim()
                .to_lowercase()
        };
        let hash: String = Sha256::digest(source.as_bytes())
            .iter()
            .take(8)
            .map(|b| format!("{b:02x}"))
            .collect();
        let stem = format!("scripts/{}-{}", slug(&element.name), &hash[..8]);
        let index = match self.scripts.get(&hash) {
            Some(index) => *index,
            None => {
                let extension = match language.as_str() {
                    "groovy" => "groovy",
                    "javascript" | "js" => "jmeter.js",
                    "beanshell" => "bsh",
                    _ => "txt",
                };
                let original = format!("{stem}.{extension}");
                // A script assertion fails its request through the response, not by throwing.
                let assertion = if element.class.ends_with("Assertion") {
                    "// In JMeter this was an assertion: set `response.ok = false` and `response.message` to fail the request.\n"
                } else {
                    ""
                };
                let placeholder = format!(
                    "// Not translated yet. The original {language} script is in {}.\n{assertion}// Translate it to the plan's JavaScript (see the script API), then remove this line:\nfail(\"script not translated yet: {}\");\n",
                    original.trim_start_matches("scripts/"),
                    original.trim_start_matches("scripts/")
                );
                self.files
                    .push((original.clone(), format!("{source}\n").into_bytes()));
                self.files
                    .push((format!("{stem}.js"), placeholder.into_bytes()));
                self.report.scripts.push(Script {
                    hash: hash.clone(),
                    language,
                    lines: source.lines().count(),
                    file: original,
                    status: "untranslated",
                    uses: 0,
                    element: element.class.clone(),
                    name: element.name.clone(),
                });
                self.scripts
                    .insert(hash.clone(), self.report.scripts.len() - 1);
                self.report.scripts.len() - 1
            }
        };
        self.report.scripts[index].uses += 1;
        let file = self.report.scripts[index]
            .file
            .rsplit_once('.')
            .map(|(stem, _)| stem.trim_end_matches(".jmeter").to_owned())
            .unwrap_or_default();
        let setters = if super::sample_script::sets_sample(source) {
            "; it sets the sample's times or status, which `sample.setDuration`, `setLatency` and `setStatus` do in `after`"
        } else {
            ""
        };
        self.record(element, Outcome::Review(format!("the script is not translated: the original is in {}, and a TODO(bt import) comment marks where it ran{setters}", self.report.scripts[index].file)));
        Some(json!({ "file": format!("{file}.js") }))
    }

    /// A pre- or post-processor script as a `before` / `after` hook.
    pub(super) fn hook(&mut self, element: &Element) -> Option<Value> {
        self.script_file(element)
            .map(|script| json!({ "script": script }))
    }

    /// A post-processor script as an `after` hook: written in TypeScript when all it does is
    /// set its sample's times or status (see `sample_script`), otherwise as `hook`.
    pub(super) fn after_hook(&mut self, element: &Element) -> Option<Value> {
        let source = element.text("script").replace("\r\n", "\n");
        let Some(code) = super::sample_script::translate(source.trim()) else {
            return self.hook(element);
        };
        let language = if element.class.starts_with("BeanShell") {
            "beanshell"
        } else {
            element.given("scriptLanguage").unwrap_or("groovy").trim()
        };
        self.record(element, Outcome::Converted);
        let inline = format!(
            "// The {} \"{}\" ({language}), translated by the import.\n{code}",
            element.class,
            element.name.replace(['\n', '\r'], " ")
        );
        Some(json!({ "script": { "inline": inline } }))
    }

    /// A JSR223 sampler reports its own timed sample, including placeholder failures.
    pub(super) fn script_step(&mut self, element: &Element) -> Vec<Value> {
        match self.script_file(element) {
            Some(script) => {
                vec![json!({ "sample": {"name": text(&element.name), "script": script} })]
            }
            None => vec![self.not_converted(element)],
        }
    }
}
