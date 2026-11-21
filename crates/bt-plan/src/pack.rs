//! `bt pack`: what packing a TypeScript project ([`crate::typescript::Project::pack`]) takes
//! and gives (see [`crate::archive`]).

use std::path::{Path, PathBuf};

#[derive(Debug, Default, Clone)]
pub struct Options {
    /// Where to write. Default: next to the plan, with the extension `.btz`.
    pub output: Option<PathBuf>,
    /// Extra files by glob, relative to the project folder (`recorded/*`, `**/*.csv`).
    pub include: Vec<String>,
    /// A parameter file (JSON name/value mapping): the configuration is evaluated with these
    /// values when packing, so `env(...)` gives them and the archive runs with them.
    pub param_file: Option<PathBuf>,
    /// Pack files that look like private keys or certificates (a warning names each one).
    pub include_secrets: bool,
    /// Leave the data files (the CSV files a project reads) out of the archive: the archive
    /// lists them, and a run reads each one from beside the archive, at its path in the project
    /// folder. For data that is large, private or supplied where the test runs.
    pub exclude_data: bool,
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
    /// Data files left out (`exclude_data`), by their path in the project folder: a run reads
    /// them from beside the archive.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub external: Vec<String>,
}

/// Why nothing was written.
#[derive(Debug, serde::Serialize)]
pub struct Refused {
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

/// File extensions of keys, certificates and key stores.
const SECRET_EXTENSIONS: &[&str] = &[
    "pem", "key", "crt", "cer", "der", "p12", "pfx", "jks", "keystore", "p8", "pk8",
];

pub(crate) fn looks_secret(relative: &str, bytes: &[u8]) -> bool {
    let extension = Path::new(relative)
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase());
    if extension.is_some_and(|e| SECRET_EXTENSIONS.contains(&e.as_str())) {
        return true;
    }
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(64 * 1024)]);
    head.contains("-----BEGIN")
        && (head.contains("PRIVATE KEY-----") || head.contains("CERTIFICATE-----"))
}

/// Adds the files of the project folder `root` that match `pattern` (`--include`), by their
/// `/`-separated path in the folder. The pattern is relative to the folder and stays inside it;
/// hidden files and folders are skipped, links to folders are not followed, and a file that is
/// a link out of the folder is refused, as the loader refuses a module that leads out of it.
/// Archives and the archive being written are never included.
pub(crate) fn include(
    root: &Path,
    pattern: &str,
    output: Option<&Path>,
    files: &mut std::collections::BTreeMap<String, Vec<u8>>,
    warnings: &mut Vec<String>,
) -> Result<(), String> {
    let pattern = pattern.replace('\\', "/");
    if pattern.is_empty()
        || Path::new(&pattern).is_absolute()
        || pattern.starts_with('/')
        || pattern.split('/').any(|p| p == "..")
    {
        return Err(format!(
            "--include `{pattern}` must be a pattern inside the project folder, relative to it"
        ));
    }
    let pattern = pattern.trim_start_matches("./");
    let real_root = root
        .canonicalize()
        .map_err(|e| format!("cannot read the project folder {}: {e}", root.display()))?;
    let mut found = Vec::new();
    walk(root, "", &mut found);
    let output = output.map(crate::load::normalise);
    let mut matched = 0;
    for relative in found {
        let path = root.join(&relative);
        if !matches(pattern, &relative)
            || crate::archive::is_archive(&path)
            || relative.ends_with(".btz.part")
            || output.as_ref() == Some(&crate::load::normalise(&path))
        {
            continue;
        }
        let real = path
            .canonicalize()
            .map_err(|e| format!("--include `{pattern}`: cannot read {relative}: {e}"))?;
        if !real.starts_with(&real_root) {
            return Err(format!(
                "--include `{pattern}`: {relative} leads outside the project folder (to {})",
                real.display()
            ));
        }
        let bytes = std::fs::read(&path)
            .map_err(|e| format!("--include `{pattern}`: cannot read {relative}: {e}"))?;
        files.entry(relative).or_insert(bytes);
        matched += 1;
    }
    if matched == 0 {
        warnings.push(format!(
            "--include `{pattern}` matches no file in the project folder"
        ));
    }
    Ok(())
}

/// Every file under `dir`, as `/`-separated paths; hidden files and folders are skipped and
/// links to folders are not followed.
fn walk(dir: &Path, prefix: &str, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let relative = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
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
            (Some(&"**"), _) => {
                parts(&pattern[1..], path) || (!path.is_empty() && parts(pattern, &path[1..]))
            }
            (Some(p), Some(name)) => {
                part(p.as_bytes(), name.as_bytes()) && parts(&pattern[1..], &path[1..])
            }
            _ => false,
        }
    }
    fn part(pattern: &[u8], name: &[u8]) -> bool {
        match (pattern.first(), name.first()) {
            (None, None) => true,
            (Some(b'*'), _) => {
                part(&pattern[1..], name) || (!name.is_empty() && part(pattern, &name[1..]))
            }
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
        assert!(matches("recorded/*", "recorded/api-home.json"));
        assert!(matches("**", "a/b/c"));
        assert!(matches("file?.txt", "file1.txt"));
        assert!(!matches("file?.txt", "file10.txt"));
    }

    #[test]
    fn secrets() {
        assert!(looks_secret("certs/client.pem", b""));
        assert!(looks_secret("x.txt", b"-----BEGIN RSA PRIVATE KEY-----\n"));
        assert!(looks_secret("x.txt", b"-----BEGIN CERTIFICATE-----\n"));
        assert!(!looks_secret("data/users.csv", b"name\nann\n"));
    }
}
