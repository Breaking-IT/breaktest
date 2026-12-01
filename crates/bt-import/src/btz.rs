//! Adding a packed project (`.btz`, made by `bt pack` or Studio's Export pack) to an open
//! project: its modules, data files, tests and profiles.
//!
//! The pack's modules go into a folder of their own, `flows/<pack>/`, laid out as in the pack
//! (without a folder all of them share), so their imports of each other stay right. Its other
//! files (data files, recordings) keep their paths in the project, since the code names them
//! by their path in the project folder: a file that is already there with the same contents is
//! used as it is, and one with other contents stops the import, which then writes nothing.
//! Its configuration's imports, tests and profiles are added to the open project's
//! `breaktest.config.ts` as they are written; a test or profile whose name the project already
//! has is added under another name, and an imported name the project already binds is
//! imported under another one. Each such change is a note of the result.

use crate::Error;
use bt_codegen::config::{Config, Edits, Object, inner, literal};
use bt_plan::ts_syntax::{property, quote};
use oxc_allocator::Allocator;
use oxc_ast::ast::{
    Expression, IdentifierReference, ImportDeclarationSpecifier, ObjectProperty, Statement,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

/// What the import added.
#[derive(Debug, serde::Serialize)]
pub struct Imported {
    /// The first module added (a flow module), to show.
    pub module: PathBuf,
    /// The folder of the pack's modules, relative to the project (`flows/shop`).
    pub folder: String,
    /// Every file written, relative to the project, with `/`.
    pub files: Vec<String>,
    /// The tests and profiles added, by their name in the project.
    pub tests: Vec<String>,
    pub profiles: Vec<String>,
    /// Renames, files already there, left-out data and parts not carried over.
    pub notes: Vec<String>,
}

/// One name an `import` statement binds.
#[derive(Debug, Clone)]
enum Binding {
    Default,
    Named(String),
    Namespace,
}

#[derive(Debug, Clone)]
struct ImportOf {
    source: String,
    binding: Binding,
    local: String,
}

/// The value imports of a module (`import type` left out).
fn imports_of(text: &str) -> Result<Vec<ImportOf>, Error> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, text, SourceType::ts()).parse();
    if let Some(error) = parsed.diagnostics.first() {
        return Err(format!("{error}").into());
    }
    let mut out = Vec::new();
    for statement in &parsed.program.body {
        let Statement::ImportDeclaration(import) = statement else {
            continue;
        };
        if import.import_kind.is_type() {
            continue;
        }
        let source = import.source.value.as_str().unwrap_or_default().to_owned();
        for specifier in import.specifiers.iter().flatten() {
            let (binding, local) = match specifier {
                ImportDeclarationSpecifier::ImportSpecifier(s) => {
                    if s.import_kind.is_type() {
                        continue;
                    }
                    (Binding::Named(s.imported.name().to_string()), &s.local)
                }
                ImportDeclarationSpecifier::ImportDefaultSpecifier(s) => {
                    (Binding::Default, &s.local)
                }
                ImportDeclarationSpecifier::ImportNamespaceSpecifier(s) => {
                    (Binding::Namespace, &s.local)
                }
            };
            out.push(ImportOf {
                source: source.clone(),
                binding,
                local: local.name.to_string(),
            });
        }
    }
    Ok(out)
}

/// Every identifier the code refers to, with where it is and whether it is a shorthand property
/// (`{ flow }`), whose rename must keep the key.
fn references(text: &str) -> Vec<(String, std::ops::Range<usize>, bool)> {
    struct Refs {
        found: Vec<(String, std::ops::Range<usize>, bool)>,
        shorthand: BTreeSet<usize>,
    }
    impl<'a> Visit<'a> for Refs {
        fn visit_object_property(&mut self, property: &ObjectProperty<'a>) {
            if property.shorthand {
                self.shorthand.insert(property.value.span().start as usize);
            }
            walk::walk_object_property(self, property);
        }
        fn visit_identifier_reference(&mut self, reference: &IdentifierReference<'a>) {
            let span = reference.span.start as usize..reference.span.end as usize;
            let shorthand = self.shorthand.contains(&span.start);
            self.found
                .push((reference.name.to_string(), span, shorthand));
        }
    }
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, text, SourceType::ts()).parse();
    let mut refs = Refs {
        found: Vec::new(),
        shorthand: BTreeSet::new(),
    };
    refs.visit_program(&parsed.program);
    refs.found
}

/// The names declared at the top of a module, other than by imports.
fn declared(text: &str) -> BTreeSet<String> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, text, SourceType::ts()).parse();
    let mut names = BTreeSet::new();
    for statement in &parsed.program.body {
        match statement {
            Statement::VariableDeclaration(d) => {
                for declarator in &d.declarations {
                    for id in declarator.id.get_binding_identifiers() {
                        names.insert(id.name.to_string());
                    }
                }
            }
            Statement::FunctionDeclaration(f) => {
                names.extend(f.id.as_ref().map(|id| id.name.to_string()));
            }
            Statement::ClassDeclaration(c) => {
                names.extend(c.id.as_ref().map(|id| id.name.to_string()));
            }
            _ => {}
        }
    }
    names
}

/// The strings of an array literal of string literals, as written in `code`.
fn string_list(code: &str) -> Option<Vec<String>> {
    let allocator = Allocator::default();
    let wrapped = format!("({code})");
    let parsed = Parser::new(&allocator, &wrapped, SourceType::ts()).parse();
    let Some(Statement::ExpressionStatement(statement)) = parsed.program.body.first() else {
        return None;
    };
    let Expression::ParenthesizedExpression(e) = &statement.expression else {
        return None;
    };
    let Expression::ArrayExpression(array) = &e.expression else {
        return None;
    };
    array
        .elements
        .iter()
        .map(|element| match element.as_expression() {
            Some(Expression::StringLiteral(s)) => s.value.as_str().map(str::to_owned),
            _ => None,
        })
        .collect()
}

/// The indentation of the line `at` is on, up to `at`.
fn indentation(text: &str, at: usize) -> &str {
    let line = &text[text[..at].rfind('\n').map_or(0, |n| n + 1)..at];
    &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
}

/// A member's value, written at the indentation `from` of a configuration laid out with its
/// own unit, re-indented for a member at `to`: the lines after the first keep their depth
/// relative to the member, in the unit of the configuration it goes into. Both members are
/// two levels deep (`defineProject({ tests: { name: … } })`).
fn reindent(value: &str, from: &str, to: &str) -> String {
    let spaces =
        |s: &str| s.chars().all(|c| c == ' ') && !s.is_empty() && s.len().is_multiple_of(2);
    let scale = (spaces(from) && spaces(to)).then_some((from.len() / 2, to.len() / 2));
    let mut lines = value.split('\n');
    let mut out = lines.next().unwrap_or_default().to_owned();
    for line in lines {
        out.push('\n');
        let width = line.len() - line.trim_start_matches(' ').len();
        match (line.strip_prefix(from), scale) {
            (Some(_), Some((from_unit, to_unit))) => {
                let deeper =
                    (width - from.len()) / from_unit * to_unit + (width - from.len()) % from_unit;
                out.push_str(&" ".repeat(to.len() + deeper));
                out.push_str(&line[width..]);
            }
            (Some(rest), None) => {
                out.push_str(to);
                out.push_str(rest);
            }
            (None, _) => out.push_str(line),
        }
    }
    out
}

/// A name for the pack: its file name, as lowercase letters, digits and dashes.
fn pack_name(source: &Path) -> String {
    let stem = source
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut name = String::new();
    for ch in stem.chars().take(48) {
        if ch.is_ascii_alphanumeric() {
            name.push(ch.to_ascii_lowercase());
        } else if !name.ends_with('-') {
            name.push('-');
        }
    }
    let name = name.trim_matches('-');
    if name.is_empty() || name == "breaktest-config" {
        "pack".into()
    } else {
        name.to_owned()
    }
}

/// `base`, or `base` with a number, that `free` accepts.
fn free_name(base: &str, mut free: impl FnMut(&str) -> bool) -> String {
    (1..)
        .map(|n| {
            if n == 1 {
                base.to_owned()
            } else {
                format!("{base}-{n}")
            }
        })
        .find(|name| free(name))
        .expect("a free name")
}

fn is_module(path: &str) -> bool {
    [".ts", ".mts", ".js", ".mjs"]
        .iter()
        .any(|extension| path.ends_with(extension))
        && !path.ends_with(".d.ts")
}

/// `path` with `.` and `..` parts resolved, `/`-separated; `None` when it leads up out of the
/// folder it is relative to.
fn resolve(path: &str) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

/// Where the module that `resolved` (an import's path from the project folder, without `./`)
/// names is once moved, written as the import wrote it: with its extension or without, or as
/// the folder of an `index` module.
fn pack_module<'a>(
    resolved: &str,
    files: impl Iterator<Item = &'a String> + Clone,
    moved: &impl Fn(&str) -> String,
) -> Option<String> {
    let stem = |p: &str| {
        p.rsplit_once('.')
            .map_or(p.to_owned(), |(s, _)| s.to_owned())
    };
    let modules = files.filter(|p| is_module(p));
    if let Some(exact) = modules.clone().find(|p| p.as_str() == resolved) {
        return Some(moved(exact));
    }
    // `./flows/main` or `./flows/main.js` for `flows/main.ts`.
    if let Some(module) = modules
        .clone()
        .find(|p| stem(p) == resolved || stem(p) == stem(resolved))
    {
        let to = stem(&moved(module));
        return Some(
            match resolved
                .rsplit_once('/')
                .map_or(resolved, |(_, f)| f)
                .rsplit_once('.')
            {
                Some((_, extension)) => format!("{to}.{extension}"),
                None => to,
            },
        );
    }
    // `./flows` for `flows/index.ts`.
    modules
        .clone()
        .find(|p| stem(p) == format!("{resolved}/index"))
        .map(|module| stem(&moved(module)).trim_end_matches("/index").to_owned())
}

/// Adds the packed project `source` to the project whose configuration is `manifest`.
pub fn import_into(source: &Path, manifest: &Path) -> Result<Imported, Error> {
    let archive = bt_plan::archive::Archive::open(source)?;
    let pack = bt_plan::unpack::project_files(&archive)?;
    let config_path = manifest
        .canonicalize()
        .map_err(|e| format!("cannot open {}: {e}", manifest.display()))?;
    let root = config_path.parent().ok_or("the project has no folder")?;
    let original = fs::read_to_string(&config_path).map_err(|e| e.to_string())?;
    let target = Config::read(&original)?;
    let target_tests = target.tests.as_ref().map_err(Clone::clone)?;
    let target_profiles = target.profiles.as_ref().map_err(Clone::clone)?;
    let target_project = target.project.as_ref().map_err(Clone::clone)?;
    let target_imports = imports_of(&original)?;

    let pack_text = std::str::from_utf8(&pack.files[&pack.entry])
        .map_err(|_| format!("the pack's {} is not UTF-8 text", pack.entry))?;
    let read = Config::read(pack_text)?;
    let unreadable = |e: &String| {
        format!("the pack's configuration cannot be added: {e}; open the pack as a project instead")
    };
    let pack_project = read.project.as_ref().map_err(unreadable)?;
    let pack_tests = read.tests.as_ref().map_err(unreadable)?;
    let pack_profiles = read.profiles.as_ref().map_err(unreadable)?.clone();
    let mut notes = Vec::new();
    for member in &pack_project.members {
        if !["name", "tests", "profiles", "secrets", "assets"].contains(&member.key.as_str()) {
            notes.push(format!(
                "The pack's `{}` was not added; add it to breaktest.config.ts by hand if the project needs it.",
                member.key
            ));
        }
    }

    // Where the pack's modules go: `flows/<pack>/`, laid out as in the pack without the folder
    // they all share.
    let name = pack_name(source);
    let namespace = free_name(&name, |candidate| {
        !root.join("flows").join(candidate).exists()
            && !root.join("flows").join(format!("{candidate}.ts")).exists()
    });
    let folder = format!("flows/{namespace}");
    let modules: Vec<&String> = pack
        .files
        .keys()
        .filter(|p| **p != pack.entry && is_module(p))
        .collect();
    let shared = modules
        .first()
        .and_then(|first| first.split_once('/').map(|(dir, _)| format!("{dir}/")))
        .filter(|dir| modules.iter().all(|m| m.starts_with(dir.as_str())));
    let moved = |path: &str| -> String {
        let rest = shared
            .as_deref()
            .and_then(|dir| path.strip_prefix(dir))
            .unwrap_or(path);
        format!("{folder}/{rest}")
    };
    let entry_dir = pack
        .entry
        .rsplit_once('/')
        .map_or(String::new(), |(dir, _)| format!("{dir}/"));

    // The files to write, and the data files that are there already.
    let mut writes: Vec<(String, Vec<u8>)> = Vec::new();
    let mut conflicts = Vec::new();
    let mut same = Vec::new();
    for (path, bytes) in &pack.files {
        if *path == pack.entry {
            continue;
        }
        if is_module(path) {
            writes.push((moved(path), bytes.to_vec()));
            continue;
        }
        match fs::read(root.join(path)) {
            Ok(existing) if existing == **bytes => same.push(path.clone()),
            Ok(_) => conflicts.push(path.clone()),
            Err(_) if root.join(path).exists() => conflicts.push(path.clone()),
            Err(_) => writes.push((path.clone(), bytes.to_vec())),
        }
    }
    let beside = source.parent().unwrap_or(Path::new(""));
    let mut missing = Vec::new();
    for path in &pack.external {
        if root.join(path).exists() {
            continue;
        }
        match fs::symlink_metadata(beside.join(path)) {
            Ok(meta) if meta.is_file() => {
                let bytes = fs::read(beside.join(path)).map_err(|e| e.to_string())?;
                notes.push(format!(
                    "{path} was left out of the pack; it was copied from beside the pack."
                ));
                writes.push((path.clone(), bytes));
            }
            _ => missing.push(path.clone()),
        }
    }
    if !conflicts.is_empty() {
        return Err(format!(
            "The project already has {} with other contents than the pack's, so nothing was added. Rename or move {} in the project, or open the pack as a project of its own.",
            conflicts.join(", "),
            if conflicts.len() == 1 { "it" } else { "them" }
        )
        .into());
    }
    if !same.is_empty() {
        notes.push(format!(
            "Already in the project with the same contents, so used as they are: {}.",
            same.join(", ")
        ));
    }
    if !missing.is_empty() {
        notes.push(format!(
            "The pack was exported without its data files; copy {} into the project folder at {} before the tests run.",
            missing.join(", "),
            if missing.len() == 1 { "that path" } else { "those paths" }
        ));
    }

    // The pack's imports, under names the project does not bind yet.
    let pack_imports = imports_of(pack_text)?;
    let copied: Vec<std::ops::Range<usize>> = pack_tests
        .members
        .iter()
        .chain(pack_profiles.iter().flat_map(|p| &p.members))
        .chain(
            pack_project
                .members
                .iter()
                .filter(|m| m.key == "secrets" || m.key == "assets"),
        )
        .map(|m| m.value_start..m.value_start + m.value.len())
        .collect();
    let used: Vec<_> = references(pack_text)
        .into_iter()
        .filter(|(_, span, _)| {
            copied
                .iter()
                .any(|c| c.start <= span.start && span.end <= c.end)
        })
        .collect();
    let local_names: BTreeSet<&str> = pack_imports.iter().map(|i| i.local.as_str()).collect();
    let own: Vec<String> = declared(pack_text)
        .into_iter()
        .filter(|name| {
            used.iter().any(|(used, _, _)| used == name) && !local_names.contains(name.as_str())
        })
        .collect();
    if !own.is_empty() {
        return Err(format!(
            "The pack's tests or profiles use {}, declared in its breaktest.config.ts, so they cannot be added to this project as they are. Open the pack as a project instead.",
            own.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ")
        )
        .into());
    }
    let mut taken = target.names.clone();
    let mut renames: BTreeMap<String, String> = BTreeMap::new();
    let mut new_imports: Vec<String> = Vec::new();
    for import in &pack_imports {
        let relative = import.source.starts_with('.');
        let source_path = if relative {
            let resolved = resolve(&format!("{entry_dir}{}", import.source))
                .ok_or_else(|| format!("the pack imports {}, outside of it", import.source))?;
            let to = pack_module(&resolved, pack.files.keys(), &moved).ok_or_else(|| {
                format!("the pack imports {}, which it does not hold", import.source)
            })?;
            format!("./{to}")
        } else {
            // A package import is needed only for what the copied code uses.
            if !used.iter().any(|(name, _, _)| *name == import.local) {
                continue;
            }
            import.source.clone()
        };
        let same_import = target_imports.iter().find(|existing| {
            existing.source == source_path
                && match (&existing.binding, &import.binding) {
                    (Binding::Default, Binding::Default)
                    | (Binding::Namespace, Binding::Namespace) => true,
                    (Binding::Named(a), Binding::Named(b)) => a == b,
                    _ => false,
                }
        });
        let local = if let Some(existing) = same_import {
            existing.local.clone()
        } else {
            let local = if taken.contains(&import.local) {
                bt_codegen::identifier(&format!("{namespace}-{}", import.local), &taken)
            } else {
                import.local.clone()
            };
            taken.insert(local.clone());
            let source = quote(&source_path);
            new_imports.push(match &import.binding {
                Binding::Default => format!("import {local} from {source};"),
                Binding::Namespace => format!("import * as {local} from {source};"),
                Binding::Named(name) if *name == local => {
                    format!("import {{ {local} }} from {source};")
                }
                Binding::Named(name) => format!("import {{ {name} as {local} }} from {source};"),
            });
            local
        };
        if local != import.local {
            renames.insert(import.local.clone(), local);
        }
    }

    // Profiles: under a name the project does not have yet. The project keeps its own default.
    let target_has_profiles = target_profiles
        .as_ref()
        .is_some_and(|p| !p.members.is_empty());
    let mut profile_names: BTreeMap<String, String> = BTreeMap::new();
    let mut existing_profiles: BTreeSet<String> = target_profiles
        .iter()
        .flat_map(|p| p.members.iter().map(|m| m.key.clone()))
        .collect();
    for member in pack_profiles.iter().flat_map(|p| &p.members) {
        let wanted = if existing_profiles.contains(&member.key) {
            format!("{namespace}-{}", member.key)
        } else {
            member.key.clone()
        };
        let name = free_name(&wanted, |n| !existing_profiles.contains(n));
        existing_profiles.insert(name.clone());
        if name != member.key {
            notes.push(format!(
                "The project already has a profile `{}`; the pack's was added as `{name}`.",
                member.key
            ));
        }
        profile_names.insert(member.key.clone(), name);
    }
    let pack_default = read.profile.as_ref().ok().map(|p| p.name.clone());
    if target_has_profiles && profile_names.is_empty() && !pack_tests.members.is_empty() {
        notes.push(
            "The pack has no profiles: its tests run with this project's default profile.".into(),
        );
    }

    // The pack's text with the renames made, its tests pinned to their profile and its default
    // profile no longer the default, read again to copy its members.
    let mut edits = Edits::default();
    for (name, span, shorthand) in &used {
        if let Some(new) = renames.get(name) {
            edits.replace(
                span.clone(),
                if *shorthand {
                    format!("{name}: {new}")
                } else {
                    new.clone()
                },
            );
        }
    }
    for test in &pack_tests.members {
        let object = inner(&test.value, &format!("the pack's test `{}`", test.key))?
            .shifted(test.value_start);
        match (object.value("profile"), object.value_start("profile")) {
            (Some(value), Some(at)) => match literal(value).and_then(|p| profile_names.get(&p)) {
                Some(name) if literal(value).as_deref() != Some(name) => {
                    edits.replace(at..at + value.len(), quote(name));
                }
                Some(_) => {}
                None if literal(value).is_some() => {}
                None => notes.push(format!(
                    "The pack's test `{}` names its profile with an expression; check that it names a profile of this project.",
                    test.key
                )),
            },
            _ => {
                // It ran with the pack's default profile: it keeps it.
                if let Some(name) = pack_default.as_ref().and_then(|d| profile_names.get(d))
                    && target_has_profiles
                {
                    edits.insert(object.add(&format!("profile: {}", quote(name))));
                }
            }
        }
    }
    if target_has_profiles {
        for member in pack_profiles.iter().flat_map(|p| &p.members) {
            let object = inner(
                &member.value,
                &format!("the pack's profile `{}`", member.key),
            )?
            .shifted(member.value_start);
            if object.value("default").is_some()
                && let Some(range) = object.remove(pack_text, "default")
            {
                edits.remove(range);
            }
        }
    }
    let edited = edits.apply(pack_text)?;
    let edited_config = Config::read(&edited)?;
    let edited_project = edited_config.project.map_err(|e| unreadable(&e))?;
    let edited_tests = edited_config.tests.map_err(|e| unreadable(&e))?;
    let edited_profiles = edited_config.profiles.map_err(|e| unreadable(&e))?;

    // The changes of the project's configuration.
    let mut changes = Edits::default();
    if !new_imports.is_empty() {
        changes.insert(target.add_import(&new_imports.join("\n")));
    }
    let indent = |object: &Object| object.indent.clone().unwrap_or_else(|| "    ".into());
    let mut existing_tests: BTreeSet<String> =
        target_tests.members.iter().map(|m| m.key.clone()).collect();
    let mut tests = Vec::new();
    let mut test_members = Vec::new();
    for member in &edited_tests.members {
        let wanted = if existing_tests.contains(&member.key) {
            format!("{namespace}-{}", member.key)
        } else {
            member.key.clone()
        };
        let name = free_name(&wanted, |n| !existing_tests.contains(n));
        existing_tests.insert(name.clone());
        if name != member.key {
            notes.push(format!(
                "The project already has a test `{}`; the pack's was added as `{name}`.",
                member.key
            ));
        }
        let value = reindent(
            &member.value,
            indentation(&edited, member.start),
            &indent(target_tests),
        );
        test_members.push(format!("{}: {value}", property(&name)));
        tests.push(name);
    }
    if !test_members.is_empty() {
        changes
            .insert(target_tests.add(&test_members.join(&format!(",\n{}", indent(target_tests)))));
    }
    let mut profiles = Vec::new();
    let mut profile_members = Vec::new();
    for member in edited_profiles.iter().flat_map(|p| &p.members) {
        let name = profile_names[&member.key].clone();
        let into = target_profiles
            .as_ref()
            .map_or_else(|| "    ".to_owned(), indent);
        let value = reindent(&member.value, indentation(&edited, member.start), &into);
        profile_members.push(format!("{}: {value}", property(&name)));
        profiles.push(name);
    }
    if !profile_members.is_empty() {
        match target_profiles {
            Some(existing) => {
                // A project of one profile that is not marked the default has it as the
                // default only while it is the only one.
                if let [only] = existing.members.as_slice() {
                    let implicit =
                        inner(&only.value, "the project's profile")?.shifted(only.value_start);
                    match (implicit.value("default"), implicit.value_start("default")) {
                        (Some("true"), _) => {}
                        (Some(current), Some(at)) => {
                            changes.replace(at..at + current.len(), "true")
                        }
                        _ => changes.insert(implicit.add("default: true")),
                    }
                }
                changes.insert(
                    existing.add(&profile_members.join(&format!(",\n{}", indent(existing)))),
                );
            }
            None => {
                changes.insert(
                    target_project.add(&format!("profiles: {{ {} }}", profile_members.join(", "))),
                );
            }
        }
    }
    // `secrets` and `assets`: the project's and the pack's together.
    for key in ["secrets", "assets"] {
        let Some(added) = edited_project.value(key) else {
            continue;
        };
        let Some(added_list) = string_list(added) else {
            notes.push(format!("The pack's `{key}` is not a list of strings; add it to breaktest.config.ts by hand."));
            continue;
        };
        match (target_project.value(key), target_project.value_start(key)) {
            (None, _) => changes.insert(target_project.add(&format!("{key}: {added}"))),
            (Some(current), Some(at)) => match string_list(current) {
                Some(mut list) => {
                    let before = list.len();
                    for item in added_list {
                        if !list.contains(&item) {
                            list.push(item);
                        }
                    }
                    if list.len() != before {
                        let text = list.iter().map(|s| quote(s)).collect::<Vec<_>>().join(", ");
                        changes.replace(at..at + current.len(), format!("[{text}]"));
                    }
                }
                None => notes.push(format!("The project's `{key}` is not a list of strings; add the pack's {added} by hand.")),
            },
            _ => {}
        }
    }
    let updated = changes.apply(&original)?;

    // Write the files, check the project with its new configuration, then put it in place.
    // Under the project folder as the caller named it, which is how Studio knows its files.
    let given = manifest.parent().unwrap_or(root);
    let module = writes
        .iter()
        .map(|(p, _)| p)
        .find(|p| p.starts_with(&format!("{folder}/")))
        .map_or_else(|| given.join(&folder), |p| given.join(p));
    let paths: Vec<(PathBuf, Vec<u8>)> = writes
        .iter()
        .map(|(relative, bytes)| (root.join(relative), bytes.clone()))
        .collect();
    for (path, _) in &paths {
        keep_within(root, path)?;
    }
    let staged = root.join(format!(".{namespace}-manifest.tmp"));
    let mut all = paths.clone();
    all.push((staged.clone(), updated.as_bytes().to_vec()));
    let written = crate::har_project::write_all(&all)?;
    let finish = (|| {
        let buffers = bt_plan::load::Buffers::from([(config_path.clone(), updated.clone())]);
        bt_plan::typescript::prepare_buffers(&config_path, buffers).map_err(|issues| {
            issues
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        })?;
        if fs::read_to_string(&config_path).map_err(|e| e.to_string())? != original {
            return Err("the project configuration changed during the import".to_owned());
        }
        fs::set_permissions(
            &staged,
            fs::metadata(&config_path)
                .map_err(|e| e.to_string())?
                .permissions(),
        )
        .map_err(|e| e.to_string())?;
        fs::rename(&staged, &config_path).map_err(|e| e.to_string())
    })();
    if let Err(error) = finish {
        written.undo();
        return Err(format!("the pack was not added: {error}").into());
    }
    if let Err(error) = bt_plan::editor_support::enable_for_plan(&config_path) {
        notes.push(format!("Editor support: {error}"));
    }
    Ok(Imported {
        module,
        folder,
        files: writes.into_iter().map(|(p, _)| p).collect(),
        tests,
        profiles,
        notes,
    })
}

/// Refuses a path out of the project, also through a link.
fn keep_within(root: &Path, path: &Path) -> Result<(), String> {
    let relative = path.strip_prefix(root).map_err(|e| e.to_string())?;
    if relative
        .components()
        .any(|part| !matches!(part, std::path::Component::Normal(_)))
    {
        return Err(format!("invalid imported path {}", path.display()));
    }
    let ancestor = path
        .ancestors()
        .find(|parent| parent.symlink_metadata().is_ok())
        .ok_or("missing project folder")?;
    if !ancestor
        .canonicalize()
        .map_err(|e| e.to_string())?
        .starts_with(root)
    {
        return Err(format!("{} is outside the project", path.display()));
    }
    Ok(())
}
