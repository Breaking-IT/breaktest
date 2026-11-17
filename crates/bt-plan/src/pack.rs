//! `bt pack`: what packing a TypeScript project ([`crate::typescript::Project::pack`]) takes
//! and gives (see [`crate::archive`]).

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

pub(crate) fn looks_secret(relative: &str, bytes: &[u8]) -> bool {
    let extension = Path::new(relative).extension().map(|e| e.to_string_lossy().to_ascii_lowercase());
    if extension.is_some_and(|e| SECRET_EXTENSIONS.contains(&e.as_str())) {
        return true;
    }
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(64 * 1024)]);
    head.contains("-----BEGIN") && (head.contains("PRIVATE KEY-----") || head.contains("CERTIFICATE-----"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets() {
        assert!(looks_secret("certs/client.pem", b""));
        assert!(looks_secret("x.txt", b"-----BEGIN RSA PRIVATE KEY-----\n"));
        assert!(looks_secret("x.txt", b"-----BEGIN CERTIFICATE-----\n"));
        assert!(!looks_secret("data/users.csv", b"name\nann\n"));
    }
}
