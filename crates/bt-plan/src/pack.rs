//! `bt pack`: a plan and every file it reads, into one archive (see [`crate::archive`]).

use crate::archive;
use crate::load::{Loaded, normalise};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Default, Clone)]
pub struct Options {
    /// Where to write. Default: next to the plan, with the extension `.btz`.
    pub output: Option<PathBuf>,
    /// Extra files by glob, relative to the plan folder (`data/extra/*.json`, `**/*.csv`).
    pub include: Vec<String>,
    /// A parameter file to pack; `bt run` on the archive starts from its values.
    pub params: Option<PathBuf>,
    /// Pack files that look like private keys or certificates.
    pub include_secrets: bool,
    /// Version of the engine, recorded in the manifest.
    pub engine: String,
}

#[derive(Debug, serde::Serialize)]
pub struct Packed {
    pub output: PathBuf,
    /// Paths in the plan folder of every packed file, the entry plan first.
    pub files: Vec<String>,
    /// Sum of the file sizes, unpacked.
    pub total_size: u64,
    /// Size of the archive.
    pub archive_size: u64,
    pub sha256: String,
    pub warnings: Vec<String>,
}

/// Why nothing was written.
#[derive(Debug, serde::Serialize)]
pub struct Refused {
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

/// File extensions of keys, certificates and key stores.
const SECRET_EXTENSIONS: &[&str] = &["pem", "key", "crt", "cer", "der", "p12", "pfx", "jks", "keystore", "p8", "pk8"];

/// Packs `plan` and writes the archive.
pub fn pack(plan: &Path, options: &Options) -> Result<Packed, Refused> {
    let (bytes, mut packed) = build(plan, options)?;
    // A project folder `shop/` packs to `shop.btz` beside it.
    let default = || match std::fs::canonicalize(plan) {
        Ok(folder) if folder.is_dir() => folder.with_extension(archive::EXTENSION),
        _ => plan.with_extension(archive::EXTENSION),
    };
    let output = options.output.clone().unwrap_or_else(default);
    let temporary = output.with_extension(format!("{}.part", archive::EXTENSION));
    let written = std::fs::write(&temporary, &bytes).and_then(|()| std::fs::rename(&temporary, &output));
    if let Err(e) = written {
        let _ = std::fs::remove_file(&temporary);
        return Err(Refused { errors: vec![format!("cannot write {}: {e}", output.display())], warnings: packed.warnings });
    }
    packed.output = output;
    Ok(packed)
}

/// Packs `plan` in memory: the archive bytes and what went into them.
pub fn build(plan: &Path, options: &Options) -> Result<(Vec<u8>, Packed), Refused> {
    let mut p = Packer { errors: Vec::new(), warnings: Vec::new(), files: BTreeMap::new(), folder: PathBuf::new(), real_folder: PathBuf::new() };
    if archive::is_archive(plan) {
        return Err(Refused { errors: vec![format!("{} is already an archive", plan.display())], warnings: vec![] });
    }
    // A project folder packs from its manifest; its flow and shared files come along as read.
    let plan = &crate::load::resolve(plan);
    let loaded = crate::check(plan);
    if loaded.has_errors() {
        let errors = loaded.diagnostics.iter().filter(|d| d.severity == crate::Severity::Error).map(ToString::to_string).collect();
        return Err(Refused { errors, warnings: vec!["fix the errors `bt check` reports, then pack again".into()] });
    }
    p.folder = normalise(&loaded.dir_of(0));
    p.real_folder = match std::fs::canonicalize(if p.folder.as_os_str().is_empty() { Path::new(".") } else { &p.folder }) {
        Ok(real) => real,
        Err(e) => return Err(Refused { errors: vec![format!("cannot read the plan folder {}: {e}", p.folder.display())], warnings: vec![] }),
    };
    let entry = plan.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let plan_bytes = match std::fs::read(plan) {
        Ok(bytes) => bytes,
        Err(e) => return Err(Refused { errors: vec![format!("cannot read {}: {e}", plan.display())], warnings: vec![] }),
    };

    for info in loaded.files.iter().skip(1) {
        p.add(&info.path, "included file", None);
    }
    for reference in &loaded.references {
        let place = place(&loaded, reference.file, &reference.path);
        if reference.relative.contains("${") {
            p.warnings.push(format!("{place}: {} `{}` is built at run time, so it cannot be packed; add the files it can name with --include", reference.what, reference.relative));
            continue;
        }
        if Path::new(&reference.relative).is_absolute() {
            p.errors.push(format!("{place}: {} `{}` is an absolute path; make it relative to the plan folder", reference.what, reference.relative));
            continue;
        }
        p.add(&loaded.dir_of(reference.file).join(&reference.relative), reference.what, Some(&place));
    }
    p.script_files(&loaded);
    for pattern in &options.include {
        p.glob(pattern, options.output.as_deref());
    }
    let params = options.params.as_ref().and_then(|file| p.add(file, "parameter file", None));
    if !options.include_secrets {
        for (relative, bytes) in &p.files {
            if looks_secret(relative, bytes) {
                p.errors.push(format!("`{relative}` looks like a private key or certificate; pass --include-secrets to pack it"));
            }
        }
    }
    if !p.errors.is_empty() {
        return Err(Refused { errors: p.errors, warnings: p.warnings });
    }
    let bytes = archive::write(&entry, &plan_bytes, &p.files, params, &options.engine).map_err(|e| Refused { errors: vec![e], warnings: p.warnings.clone() })?;
    let total_size = plan_bytes.len() as u64 + p.files.values().map(|b| b.len() as u64).sum::<u64>();
    let packed = Packed {
        output: PathBuf::new(),
        files: std::iter::once(entry).chain(p.files.keys().cloned()).collect(),
        total_size,
        archive_size: bytes.len() as u64,
        sha256: archive::sha256(&bytes),
        warnings: p.warnings,
    };
    Ok((bytes, packed))
}

struct Packer {
    errors: Vec<String>,
    warnings: Vec<String>,
    /// Path in the plan folder to contents.
    files: BTreeMap<String, Vec<u8>>,
    /// The plan folder as written (`normalise`d) and as it is on disk.
    folder: PathBuf,
    real_folder: PathBuf,
}

impl Packer {
    /// Adds a file by its path; returns its path in the plan folder.
    fn add(&mut self, path: &Path, what: &str, place: Option<&str>) -> Option<String> {
        let at = place.map(|p| format!("{p}: ")).unwrap_or_default();
        let shown = path.display();
        let Some(relative) = self.relative(path) else {
            self.errors.push(format!("{at}{what} {shown} is outside the plan folder {}; copy it into the folder and refer to it there", self.shown_folder()));
            return None;
        };
        // A link inside the folder may lead out of it.
        match std::fs::canonicalize(path) {
            Ok(real) if !real.starts_with(&self.real_folder) => {
                self.errors.push(format!("{at}{what} {shown} leads outside the plan folder (to {})", real.display()));
                return None;
            }
            _ => {}
        }
        if self.files.contains_key(&relative) {
            return Some(relative);
        }
        match std::fs::read(path) {
            Ok(bytes) => {
                self.files.insert(relative.clone(), bytes);
                Some(relative)
            }
            Err(e) => {
                self.errors.push(format!("{at}cannot read {what} {shown}: {e}"));
                None
            }
        }
    }

    /// The `/`-separated path of `path` in the plan folder; `None` when it is outside.
    fn relative(&self, path: &Path) -> Option<String> {
        let path = normalise(path);
        let rest = if self.folder.as_os_str().is_empty() {
            (!path.is_absolute()).then_some(path.as_path())?
        } else {
            path.strip_prefix(&self.folder).ok()?
        };
        let parts: Vec<String> = rest.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
        (!parts.is_empty() && parts.iter().all(|p| p != "..")).then(|| parts.join("/"))
    }

    fn shown_folder(&self) -> String {
        if self.folder.as_os_str().is_empty() { ".".into() } else { self.folder.display().to_string() }
    }

    /// `files.read` and `files.lines` calls in scripts and `${= ...}` expressions: a literal
    /// path is packed, any other is reported. Paths are relative to the plan folder.
    fn script_files(&mut self, loaded: &Loaded) {
        let mut texts: Vec<(String, String)> = Vec::new();
        for info in &loaded.files {
            if let Some(source) = &info.source {
                strings(&source.value, &mut |text| texts.push((info.path.display().to_string(), text.to_owned())));
            }
        }
        for (relative, bytes) in &self.files {
            if relative.ends_with(".js") || loaded.references.iter().any(|r| r.what == "script file" && normalise(&loaded.dir_of(r.file).join(&r.relative)) == self.folder.join(relative)) {
                texts.push((relative.clone(), String::from_utf8_lossy(bytes).into_owned()));
            }
        }
        let mut seen = std::collections::BTreeSet::new();
        for (from, code) in texts {
            for call in file_reads(&code) {
                if !seen.insert((from.clone(), call.clone())) {
                    continue;
                }
                match call {
                    FileRead::Literal(relative) => {
                        if Path::new(&relative).is_absolute() {
                            self.errors.push(format!("{from}: files.read(`{relative}`) is an absolute path; make it relative to the plan folder"));
                            continue;
                        }
                        let path = self.folder.join(&relative);
                        if path.is_file() {
                            self.add(&path, "file read by a script", Some(&from));
                        } else {
                            self.warnings.push(format!("{from}: files.read(`{relative}`): the file does not exist, so it is not packed (a file the run writes with files.append is read next to the archive)"));
                        }
                    }
                    FileRead::Computed(argument) => self.warnings.push(format!("{from}: files.read({argument}) builds its path at run time, so the file cannot be packed; add it with --include")),
                }
            }
        }
    }

    fn glob(&mut self, pattern: &str, output: Option<&Path>) {
        let pattern = pattern.replace('\\', "/");
        if Path::new(&pattern).is_absolute() || pattern.split('/').any(|p| p == "..") {
            self.errors.push(format!("--include `{pattern}` must be a pattern inside the plan folder, relative to it"));
            return;
        }
        let pattern = pattern.trim_start_matches("./").to_owned();
        let mut found = Vec::new();
        walk(&if self.folder.as_os_str().is_empty() { PathBuf::from(".") } else { self.folder.clone() }, "", &mut found);
        let output = output.map(normalise);
        let mut matched = 0;
        for relative in found {
            let path = self.folder.join(&relative);
            if !matches(&pattern, &relative) || archive::is_archive(&path) || output.as_ref() == Some(&normalise(&path)) {
                continue;
            }
            matched += 1;
            self.add(&path, "file", None);
        }
        if matched == 0 {
            self.warnings.push(format!("--include `{pattern}` matches no file in the plan folder"));
        }
    }
}

/// `file:line` of a place in a loaded file.
fn place(loaded: &Loaded, file: usize, path: &[String]) -> String {
    let info = &loaded.files[file];
    let (line, _) = info.source.as_ref().map(|s| s.position(path)).unwrap_or((0, 0));
    format!("{}:{line}", info.path.display())
}

fn strings(value: &serde_json::Value, out: &mut impl FnMut(&str)) {
    match value {
        serde_json::Value::String(s) => out(s),
        serde_json::Value::Array(items) => items.iter().for_each(|v| strings(v, out)),
        serde_json::Value::Object(map) => map.values().for_each(|v| strings(v, out)),
        _ => {}
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum FileRead {
    Literal(String),
    Computed(String),
}

/// The first argument of every `files.read(` and `files.lines(` in `code`.
fn file_reads(code: &str) -> Vec<FileRead> {
    let mut out = Vec::new();
    let mut rest = code;
    while let Some(start) = ["files.read(", "files.lines("].iter().filter_map(|n| rest.find(n).map(|i| (i, n.len()))).min() {
        rest = &rest[start.0 + start.1..];
        let argument = rest.trim_start();
        let literal = argument.chars().next().filter(|q| matches!(q, '"' | '\'' | '`')).and_then(|quote| {
            let body = &argument[1..];
            let end = body.find(quote)?;
            let text = &body[..end];
            let after = body[end + 1..].trim_start();
            let plain = !text.contains('\\') && !(quote == '`' && text.contains("${"));
            (plain && (after.starts_with(')') || after.starts_with(','))).then(|| text.to_owned())
        });
        out.push(match literal {
            Some(path) => FileRead::Literal(path),
            None => FileRead::Computed(first_argument(argument)),
        });
    }
    out
}

/// Text up to the `)` or `,` that ends the first argument, on one line.
fn first_argument(code: &str) -> String {
    let mut depth = 0usize;
    let end = code
        .char_indices()
        .find(|&(_, c)| match c {
            '(' | '[' | '{' => { depth += 1; false }
            ')' | ']' | '}' if depth > 0 => { depth -= 1; false }
            ')' | ',' => depth == 0,
            '\n' | ';' => true,
            _ => false,
        })
        .map_or(code.len(), |(i, _)| i);
    code[..end].trim().to_owned()
}

pub(crate) fn looks_secret(relative: &str, bytes: &[u8]) -> bool {
    let extension = Path::new(relative).extension().map(|e| e.to_string_lossy().to_ascii_lowercase());
    if extension.is_some_and(|e| SECRET_EXTENSIONS.contains(&e.as_str())) {
        return true;
    }
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(64 * 1024)]);
    head.contains("-----BEGIN") && (head.contains("PRIVATE KEY-----") || head.contains("CERTIFICATE-----"))
}

/// Every file under `dir`, as `/`-separated paths; hidden files and folders are skipped and
/// links to folders are not followed.
fn walk(dir: &Path, prefix: &str, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let relative = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
        match entry.file_type() {
            Ok(t) if t.is_dir() => walk(&entry.path(), &relative, out),
            Ok(_) if entry.path().is_file() => out.push(relative),
            _ => {}
        }
    }
}

/// Glob match on `/`-separated paths: `*` and `?` within one part, `**` across parts.
pub(crate) fn matches(pattern: &str, path: &str) -> bool {
    fn parts(pattern: &[&str], path: &[&str]) -> bool {
        match (pattern.first(), path.first()) {
            (None, None) => true,
            (Some(&"**"), _) => parts(&pattern[1..], path) || (!path.is_empty() && parts(pattern, &path[1..])),
            (Some(p), Some(name)) => part(p.as_bytes(), name.as_bytes()) && parts(&pattern[1..], &path[1..]),
            _ => false,
        }
    }
    fn part(pattern: &[u8], name: &[u8]) -> bool {
        match (pattern.first(), name.first()) {
            (None, None) => true,
            (Some(b'*'), _) => part(&pattern[1..], name) || (!name.is_empty() && part(pattern, &name[1..])),
            (Some(b'?'), Some(_)) => part(&pattern[1..], &name[1..]),
            (Some(a), Some(b)) => a == b && part(&pattern[1..], &name[1..]),
            _ => false,
        }
    }
    let pattern: Vec<&str> = pattern.split('/').filter(|p| !p.is_empty()).collect();
    let path: Vec<&str> = path.split('/').collect();
    parts(&pattern, &path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs() {
        assert!(matches("data/*.csv", "data/users.csv"));
        assert!(!matches("data/*.csv", "data/sub/users.csv"));
        assert!(matches("data/**/*.csv", "data/sub/users.csv"));
        assert!(matches("data/**/*.csv", "data/users.csv"));
        assert!(matches("**", "a/b/c"));
        assert!(matches("file?.txt", "file1.txt"));
        assert!(!matches("file?.txt", "file10.txt"));
    }

    #[test]
    fn file_reads_in_code() {
        let code = "const a = files.read('data/a.txt'); files.lines(\"b.csv\"); files.read(`c`);\nfiles.read(`x/${n}.json`); files.read(name); files.lines( 'd' , 'x')";
        assert_eq!(
            file_reads(code),
            [
                FileRead::Literal("data/a.txt".into()),
                FileRead::Literal("b.csv".into()),
                FileRead::Literal("c".into()),
                FileRead::Computed("`x/${n}.json`".into()),
                FileRead::Computed("name".into()),
                FileRead::Literal("d".into()),
            ]
        );
    }

    #[test]
    fn secrets() {
        assert!(looks_secret("certs/client.pem", b""));
        assert!(looks_secret("x.txt", b"-----BEGIN RSA PRIVATE KEY-----\n"));
        assert!(looks_secret("x.txt", b"-----BEGIN CERTIFICATE-----\n"));
        assert!(!looks_secret("data/users.csv", b"name\nann\n"));
    }
}
