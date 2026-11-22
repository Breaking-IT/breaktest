//! Reading and changing a project's `breaktest.config.ts` as text, at positions the parser
//! gives, so its comments and layout stay. Only object literals written out in
//! `defineProject({...})` can be changed; a part that is computed (a spread, a computed key, a
//! call) is reported as an error for that part, so the caller can say what to add by hand
//! instead of guessing.
//!
//! An import reads the configuration with [`Config::read`], collects its changes as [`Edits`]
//! (each one an insertion or replacement at a position of the text it read), and applies them
//! in one step with [`Edits::apply`].

use crate::Error;
use bt_plan::ts_syntax::property;
use oxc_allocator::Allocator;
use oxc_ast::ast::{Expression, ObjectExpression, ObjectPropertyKind, Statement};
use oxc_ast_visit::Visit;
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType};
use std::collections::BTreeSet;
use std::ops::Range;

/// A member of an object literal as it is written.
#[derive(Debug, Clone)]
pub struct Member {
    pub key: String,
    /// The value as written.
    pub value: String,
    /// Where the value starts.
    pub value_start: usize,
    /// Where the member starts and ends; `comma` is the end of the comma after it, if any.
    pub start: usize,
    pub end: usize,
    pub comma: Option<usize>,
}

/// An object literal: where a member can be added, and the members it has.
#[derive(Debug, Clone)]
pub struct Object {
    /// Just after `{`.
    pub open: usize,
    /// The `}`.
    pub close: usize,
    /// The indentation of the members when they are on lines of their own.
    pub indent: Option<String>,
    pub members: Vec<Member>,
}

impl Object {
    /// Reads an object literal; one with a spread or a computed key is not known statically.
    fn read(object: &ObjectExpression, text: &str, what: &str) -> Result<Object, String> {
        let close = object.span.end as usize - 1;
        let mut members = Vec::new();
        for (index, property) in object.properties.iter().enumerate() {
            let ObjectPropertyKind::ObjectProperty(property) = property else {
                return Err(format!("{what} has a spread (`...`)"));
            };
            let key = (!property.computed)
                .then(|| property.key.static_name())
                .flatten()
                .and_then(|name| name.as_js_str().as_str().map(str::to_owned));
            let key = key.ok_or_else(|| format!("{what} has a computed key"))?;
            let value = property.value.span();
            let end = property.span.end as usize;
            let next = object
                .properties
                .get(index + 1)
                .map_or(close, |p| p.span().start as usize);
            let rest = &text[end..next];
            let comma = rest
                .trim_start()
                .starts_with(',')
                .then(|| end + rest.len() - rest.trim_start().len() + 1);
            members.push(Member {
                key,
                value: text[value.start as usize..value.end as usize].to_owned(),
                value_start: value.start as usize,
                start: property.span.start as usize,
                end,
                comma,
            });
        }
        let open = object.span.start as usize + 1;
        let indent = members.first().and_then(|first| {
            text[open..first.start].contains('\n').then(|| {
                let line = &text[text[..first.start].rfind('\n').map_or(0, |i| i + 1)..first.start];
                line.chars().take_while(|c| c.is_whitespace()).collect()
            })
        });
        Ok(Object {
            open,
            close,
            indent,
            members,
        })
    }

    fn member(&self, key: &str) -> Option<&Member> {
        self.members.iter().find(|m| m.key == key)
    }

    /// The value of `key` as written.
    pub fn value(&self, key: &str) -> Option<&str> {
        self.member(key).map(|m| m.value.as_str())
    }

    /// Where the value of `key` starts.
    pub fn value_start(&self, key: &str) -> Option<usize> {
        self.member(key).map(|m| m.value_start)
    }

    /// The edit that adds `member` after the last member, in the object's layout.
    pub fn add(&self, member: &str) -> (usize, String) {
        let last = self.members.last();
        match (last, &self.indent) {
            (None, _) => (self.open, format!(" {member} ")),
            (
                Some(Member {
                    comma: Some(comma), ..
                }),
                Some(indent),
            ) => (*comma, format!("\n{indent}{member},")),
            (
                Some(Member {
                    comma: Some(comma), ..
                }),
                None,
            ) => (*comma, format!(" {member},")),
            (Some(Member { end, .. }), Some(indent)) => (*end, format!(",\n{indent}{member}")),
            (Some(Member { end, .. }), None) => (*end, format!(", {member}")),
        }
    }

    /// The edit that adds the test `name`, running `flow` once per loop for a minute, on lines
    /// of its own in the indentation of the object, without reprinting the other tests.
    pub fn add_test(
        &self,
        text: &str,
        name: &str,
        flow: &str,
        profile: Option<&str>,
    ) -> (usize, String) {
        let line = text[..self.open].rsplit('\n').next().unwrap_or("");
        let base = &line[..line.len() - line.trim_start_matches([' ', '\t']).len()];
        let unit = self
            .indent
            .as_deref()
            .and_then(|i| i.strip_prefix(base))
            .filter(|u| !u.is_empty())
            .unwrap_or(if base.is_empty() { "    " } else { base });
        let indent = format!("{base}{unit}");
        let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
        let (at, comma) = match self.members.last() {
            Some(Member {
                comma: Some(end), ..
            }) => (*end, ""),
            Some(Member { end, .. }) => (*end, ","),
            None => (self.open, ""),
        };
        let mut insert = comma.to_owned();
        insert.push_str(&format!("{nl}{indent}{}: {{", property(name)));
        if let Some(profile) = profile {
            insert.push_str(&format!(
                "{nl}{indent}{unit}profile: {},",
                bt_plan::ts_syntax::quote(profile)
            ));
        }
        for (depth, value) in [
            (1, "duration: \"1m\",".into()),
            (1, "flows: [".into()),
            (2, "{".into()),
            (3, format!("flow: {flow},")),
            (3, "loops: 1,".into()),
            (2, "},".into()),
            (1, "],".into()),
            (0, "},".into()),
        ] {
            insert.push_str(&format!("{nl}{indent}{}{value}", unit.repeat(depth)));
        }
        let rest = &text[at..];
        let close = rest.trim_start_matches([' ', '\t']);
        if close.starts_with('}') {
            let existing = &rest[..rest.len() - close.len()];
            insert.push_str(nl);
            insert.push_str(base.strip_suffix(existing).unwrap_or(base));
        }
        (at, insert)
    }

    /// The text to remove for taking out the member `key`: its whole lines when it is on lines
    /// of its own, otherwise the member and the comma that separates it.
    pub fn remove(&self, text: &str, key: &str) -> Option<Range<usize>> {
        let index = self.members.iter().position(|m| m.key == key)?;
        let member = &self.members[index];
        let end = member.comma.unwrap_or(member.end);
        if self.indent.is_some() {
            let line = text[..member.start].rfind('\n').map_or(0, |n| n + 1);
            let rest = &text[end..];
            let newline = rest.find('\n').filter(|n| rest[..*n].trim().is_empty());
            if let Some(newline) = newline
                && text[line..member.start].trim().is_empty()
            {
                return Some(line..end + newline + 1);
            }
        }
        Some(match (index, self.members.get(index + 1)) {
            (_, Some(next)) => member.start..next.start,
            (0, None) => self.open..self.close,
            (_, None) => self.members[index - 1].end..end,
        })
    }
}

/// An `import` statement: the module it names and where it is.
#[derive(Debug, Clone)]
pub struct Import {
    pub source: String,
    pub span: Range<usize>,
}

/// The default profile: its name, how many profiles there are, and its object literal.
#[derive(Debug, Clone)]
pub struct Profile {
    pub name: String,
    pub count: usize,
    pub object: Object,
}

/// What an import needs to know of `breaktest.config.ts`.
#[derive(Debug)]
pub struct Config {
    /// Every name bound in it: a new import must not take one.
    pub names: BTreeSet<String>,
    pub imports: Vec<Import>,
    /// The `defineProject({...})` object, or why it cannot be changed.
    pub project: Result<Object, String>,
    /// Its `tests`.
    pub tests: Result<Object, String>,
    /// Its `profiles`, when it has them.
    pub profiles: Result<Option<Object>, String>,
    pub profile: Result<Profile, String>,
}

fn object<'a>(expression: &'a Expression<'a>) -> Option<&'a ObjectExpression<'a>> {
    match expression {
        Expression::ObjectExpression(object) => Some(object),
        _ => None,
    }
}

/// The value of `key` in `parent`.
fn member<'a>(parent: &'a ObjectExpression<'a>, key: &str) -> Option<&'a Expression<'a>> {
    parent.properties.iter().find_map(|p| match p {
        ObjectPropertyKind::ObjectProperty(p)
            if !p.computed && p.key.is_specific_static_name(key) =>
        {
            Some(&p.value)
        }
        _ => None,
    })
}

impl Config {
    /// Reads a project configuration; fails only when it does not parse.
    pub fn read(text: &str) -> Result<Config, Error> {
        struct Names(BTreeSet<String>);
        impl<'a> Visit<'a> for Names {
            fn visit_binding_identifier(&mut self, name: &oxc_ast::ast::BindingIdentifier<'a>) {
                self.0.insert(name.name.to_string());
            }
        }
        let allocator = Allocator::default();
        let parsed = Parser::new(&allocator, text, SourceType::ts()).parse();
        if let Some(error) = parsed.diagnostics.first() {
            return Err(Error::Syntax {
                message: error.to_string(),
            });
        }
        let mut names = Names(BTreeSet::new());
        names.visit_program(&parsed.program);
        let imports = parsed
            .program
            .body
            .iter()
            .filter_map(|s| match s {
                Statement::ImportDeclaration(d) => Some(Import {
                    source: d.source.value.as_str().unwrap_or_default().to_owned(),
                    span: d.span.start as usize..d.span.end as usize,
                }),
                _ => None,
            })
            .collect();
        let project = parsed.program.body.iter().find_map(|s| match s {
            Statement::ExportDefaultDeclaration(d) => d.declaration.as_expression(),
            _ => None,
        });
        let project = match project {
            Some(Expression::CallExpression(call)) if matches!(&call.callee, Expression::Identifier(id) if id.name == "defineProject") => {
                call.arguments
                    .first()
                    .and_then(|a| a.as_expression())
                    .and_then(object)
                    .ok_or(
                        "the argument of `defineProject(...)` is not an object literal".to_owned(),
                    )
            }
            _ => Err("its default export is not `defineProject({...})`".to_owned()),
        };
        let tests = project
            .clone()
            .and_then(|p| {
                member(p, "tests")
                    .and_then(object)
                    .ok_or("`tests` of `defineProject` is not an object literal".to_owned())
            })
            .and_then(|o| Object::read(o, text, "`tests`"));
        let fields = project
            .clone()
            .and_then(|o| Object::read(o, text, "`defineProject`"));
        let profiles = project.clone().and_then(|p| {
            member(p, "profiles")
                .map(|value| {
                    let profiles = object(value)
                        .ok_or("`profiles` of `defineProject` is not an object literal")?;
                    Object::read(profiles, text, "`profiles`")
                })
                .transpose()
        });
        let profile = project.and_then(|p| {
            let profiles = member(p, "profiles").and_then(object).ok_or("`profiles` of `defineProject` is not an object literal")?;
            let list = Object::read(profiles, text, "`profiles`")?;
            let bodies: Vec<&ObjectExpression> = profiles.properties.iter().filter_map(|p| match p {
                ObjectPropertyKind::ObjectProperty(p) => object(&p.value),
                _ => None,
            }).collect();
            if bodies.len() != list.members.len() {
                return Err("a profile is not an object literal".to_owned());
            }
            let default = bodies.iter().position(|body| matches!(member(body, "default"), Some(Expression::BooleanLiteral(b)) if b.value));
            let at = default.or((bodies.len() == 1).then_some(0)).ok_or("the project has no default profile")?;
            Ok(Profile {
                name: list.members[at].key.clone(),
                count: bodies.len(),
                object: Object::read(bodies[at], text, "the default profile")?,
            })
        });
        Ok(Config {
            names: names.0,
            imports,
            tests,
            project: fields,
            profiles,
            profile,
        })
    }

    /// The edit that adds the import statement `line`: after the last import, or at the start.
    pub fn add_import(&self, line: &str) -> (usize, String) {
        match self.imports.last() {
            Some(last) => (last.span.end, format!("\n{line}")),
            None => (0, format!("{line}\n")),
        }
    }

    /// The text to remove for taking out the import of `source`, with its line.
    pub fn remove_import(&self, text: &str, source: &str) -> Option<Range<usize>> {
        let import = self.imports.iter().find(|i| i.source == source)?;
        let end = import.span.end;
        let end = if text[end..].starts_with("\r\n") {
            end + 2
        } else if text[end..].starts_with('\n') {
            end + 1
        } else {
            end
        };
        Some(import.span.start..end)
    }
}

/// A string literal's text (a template literal without substitutions counts too), when `code`
/// is one without escapes.
pub fn literal(code: &str) -> Option<String> {
    let code = code.trim();
    let quoted = (code.starts_with('"') && code.ends_with('"'))
        || (code.starts_with('\'') && code.ends_with('\''))
        || (code.starts_with('`') && code.ends_with('`') && !code.contains("${"));
    (quoted && code.len() >= 2 && !code[1..code.len() - 1].contains('\\'))
        .then(|| code[1..code.len() - 1].to_owned())
}

/// An object literal written as a member's value (`code`), read on its own. Its positions are
/// within `(code)`: one past the position in `code`, see [`Object::shifted`].
pub fn inner(code: &str, what: &str) -> Result<Object, Error> {
    let allocator = Allocator::default();
    let wrapped = format!("({code})");
    let parsed = Parser::new(&allocator, &wrapped, SourceType::ts()).parse();
    let Some(Statement::ExpressionStatement(statement)) = parsed.program.body.first() else {
        return Err(format!("{what} is not an object literal").into());
    };
    let Expression::ParenthesizedExpression(e) = &statement.expression else {
        return Err(format!("{what} is not an object literal").into());
    };
    let o = object(&e.expression).ok_or_else(|| format!("{what} is not an object literal"))?;
    Ok(Object::read(o, &wrapped, what)?)
}

impl Object {
    /// An object read by [`inner`] from the value that starts at `start` of the configuration,
    /// with positions in the configuration.
    pub fn shifted(mut self, start: usize) -> Object {
        let shift = |at: &mut usize| *at = *at + start - 1;
        shift(&mut self.open);
        shift(&mut self.close);
        for member in &mut self.members {
            shift(&mut member.value_start);
            shift(&mut member.start);
            shift(&mut member.end);
            if let Some(comma) = &mut member.comma {
                shift(comma);
            }
        }
        self
    }
}

/// Changes of a text, each at a position of the text as it was read: applied together, from
/// the end, so every position stays right.
#[derive(Debug, Default)]
pub struct Edits(Vec<(Range<usize>, String)>);

impl Edits {
    /// Inserts `text` at `at`, as [`Object::add`] and the like return it.
    pub fn insert(&mut self, (at, text): (usize, String)) {
        self.0.push((at..at, text));
    }

    pub fn replace(&mut self, range: Range<usize>, text: impl Into<String>) {
        self.0.push((range, text.into()));
    }

    pub fn remove(&mut self, range: Range<usize>) {
        self.0.push((range, String::new()));
    }

    /// `text` with every edit made. Insertions at the same position come out in the reverse
    /// order they were added in. Fails when two edits overlap or one is outside `text`.
    pub fn apply(mut self, text: &str) -> Result<String, Error> {
        self.0
            .sort_by_key(|(range, _)| std::cmp::Reverse(range.start));
        let mut out = text.to_owned();
        let mut limit = text.len();
        for (range, insert) in self.0 {
            if range.start > range.end
                || range.end > limit
                || !text.is_char_boundary(range.start)
                || !text.is_char_boundary(range.end)
            {
                return Err(format!(
                    "{} cannot be changed: two changes overlap",
                    bt_plan::typescript::MANIFEST
                )
                .into());
            }
            out.replace_range(range.clone(), &insert);
            limit = range.start;
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "import { defineProject } from \"breaktest\";\nimport main from \"./flows/main\";\n\nexport default defineProject({\n    name: \"Shop\",\n    profiles: { local: { default: true, http: { baseUrl: \"http://localhost\" } } },\n    tests: {\n        smoke: { duration: \"1m\", flows: [{ flow: main, loops: 1 }] },\n        soak: { duration: \"1h\", flows: [{ flow: main, loops: 1 }] },\n    },\n});\n";

    #[test]
    fn reads_the_members_imports_and_default_profile() {
        let config = Config::read(TEXT).unwrap();
        let tests = config.tests.as_ref().unwrap();
        assert_eq!(tests.indent.as_deref(), Some("        "));
        assert_eq!(
            tests
                .members
                .iter()
                .map(|m| m.key.as_str())
                .collect::<Vec<_>>(),
            ["smoke", "soak"]
        );
        let profile = config.profile.as_ref().unwrap();
        assert_eq!((profile.name.as_str(), profile.count), ("local", 1));
        assert_eq!(profile.object.indent, None);
        assert_eq!(config.imports[1].source, "./flows/main");
        assert!(config.names.contains("main"));
    }

    #[test]
    fn members_and_imports_come_out_with_their_lines_or_separators() {
        let config = Config::read(TEXT).unwrap();
        let mut edits = Edits::default();
        edits.remove(config.remove_import(TEXT, "./flows/main").unwrap());
        edits.remove(
            config
                .tests
                .as_ref()
                .unwrap()
                .remove(TEXT, "smoke")
                .unwrap(),
        );
        let profile = &config.profile.as_ref().unwrap().object;
        edits.remove(profile.remove(TEXT, "http").unwrap());
        let out = edits.apply(TEXT).unwrap();
        assert_eq!(
            out,
            "import { defineProject } from \"breaktest\";\n\nexport default defineProject({\n    name: \"Shop\",\n    profiles: { local: { default: true } },\n    tests: {\n        soak: { duration: \"1h\", flows: [{ flow: main, loops: 1 }] },\n    },\n});\n"
        );
        let config = Config::read(&out).unwrap();
        let tests = config.tests.as_ref().unwrap();
        let mut edits = Edits::default();
        edits.remove(tests.remove(&out, "soak").unwrap());
        let out = edits.apply(&out).unwrap();
        assert!(out.contains("    tests: {\n    },\n"), "{out}");
        let only = inner("{ a: 1 }", "x").unwrap();
        assert_eq!(only.remove("({ a: 1 })", "a"), Some(2..8));
    }

    #[test]
    fn overlapping_edits_are_refused() {
        let mut edits = Edits::default();
        edits.replace(2..6, "x");
        edits.replace(4..8, "y");
        assert!(edits.apply("0123456789").is_err());
        let mut edits = Edits::default();
        edits.insert((3, "a".into()));
        edits.insert((3, "b".into()));
        edits.replace(5..7, "");
        assert_eq!(edits.apply("0123456789").unwrap(), "012ba34789");
    }

    #[test]
    fn computed_parts_are_reported_not_guessed() {
        let config =
            Config::read("export default defineProject({ ...base, tests: make() });").unwrap();
        assert!(config.project.unwrap_err().contains("spread"));
        assert!(config.tests.unwrap_err().contains("not an object literal"));
        assert!(Config::read("export default {").is_err());
    }
}
