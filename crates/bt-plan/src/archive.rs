//! Plan archives (`.btz`): a plan and every file it reads in one ZIP, made by `bt pack`.
//!
//! ```text
//! manifest.json   format, entry plan, engine version, sha256 and size per file, total size
//! plan.json       the entry plan: a TypeScript project's resolved plan
//! files/...       every other file, at its path in the plan folder
//! ```
//!
//! An archive holds a packed TypeScript project: the entry `breaktest.resolved.json`, stored
//! as `plan.json` and read as JSON.
//!
//! Running from an archive extracts nothing. Opening one mounts it: a plan inside it has
//! the path `<archive>/<entry plan name>`, so a reference such as `data/users.csv` resolves
//! to `<archive>/data/users.csv`, which [`read`] serves from `files/data/users.csv` in
//! memory. Every file read of the loader, the checker and the engine goes through [`read`]
//! and [`is_file`]; outside an archive they read the disk.

use crate::Error;
use crate::load::normalise;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, RwLock};

/// The archive format of a packed TypeScript project (a JSON entry).
pub const FORMAT: u64 = 3;
/// Where the archive keeps the entry plan.
const ENTRY_JSON: &str = "plan.json";
/// The file extension of a plan archive.
pub const EXTENSION: &str = "btz";
/// Largest total of unpacked file sizes an archive may hold.
pub const MAX_TOTAL: u64 = 2 << 30;
const MAX_ENTRIES: usize = 100_000;

/// `manifest.json`.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    /// Archive format version: [`FORMAT`].
    pub format: u64,
    /// File name of the entry plan in its folder; the archive keeps it as `plan.json`.
    pub entry: String,
    /// Version of the engine that packed it.
    pub engine: String,
    /// Every entry other than the manifest, by archive path.
    pub files: BTreeMap<String, FileEntry>,
    /// Sum of the file sizes, unpacked.
    pub total_size: u64,
    /// Data files packed without their contents (`bt pack --no-data`), by their path in the
    /// plan folder: they are read from beside the archive, at the same path.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub external: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FileEntry {
    pub size: u64,
    pub sha256: String,
}

/// An opened archive, held in memory.
pub struct Archive {
    /// Where the archive is, as given (normalised); plan paths inside start with it.
    pub path: PathBuf,
    pub manifest: Manifest,
    entries: HashMap<String, Arc<[u8]>>,
}

impl Archive {
    /// Reads and verifies an archive: its manifest, the format version and every checksum.
    pub fn open(path: &Path) -> Result<Archive, Error> {
        let bytes = std::fs::read(path).map_err(|source| Error::ReadArchive {
            path: path.to_owned(),
            source,
        })?;
        let mut archive = Archive::from_bytes(&bytes)?;
        archive.path = normalise(path);
        Ok(archive)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Archive, Error> {
        let mut zip = zip::ZipArchive::new(io::Cursor::new(bytes))
            .map_err(|e| format!("not a readable archive: {e}"))?;
        if zip.len() > MAX_ENTRIES {
            return Err(format!("the archive has more than {MAX_ENTRIES} entries").into());
        }
        let mut entries = HashMap::new();
        let mut total = 0u64;
        for index in 0..zip.len() {
            let entry = zip
                .by_index(index)
                .map_err(|e| format!("archive entry {index}: {e}"))?;
            if entry.is_dir() {
                continue;
            }
            let name = entry
                .name()
                .map_err(|e| format!("archive entry {index}: {e}"))?
                .into_owned();
            if entry.is_symlink() {
                return Err(format!(
                    "archive entry `{name}` is a link; an archive holds files only"
                )
                .into());
            }
            if !safe_name(&name) {
                return Err(format!("archive entry `{name}` is not a plain relative path").into());
            }
            // The declared size can lie; reading stops at the limit either way.
            let room = MAX_TOTAL - total;
            let mut content = Vec::with_capacity(entry.size().min(room) as usize);
            entry
                .take(room + 1)
                .read_to_end(&mut content)
                .map_err(|e| format!("archive entry `{name}`: {e}"))?;
            total += content.len() as u64;
            if total > MAX_TOTAL {
                return Err(
                    format!("the archive unpacks to more than {} MiB", MAX_TOTAL >> 20).into(),
                );
            }
            entries.insert(name, Arc::from(content));
        }
        let Some(manifest) = entries.remove("manifest.json") else {
            return Err(if entries.contains_key("testplan.jmx") {
                Error::JmeterArchive
            } else {
                "not a BreakTest plan archive: it has no manifest.json".into()
            });
        };
        let manifest: Manifest =
            serde_json::from_slice(&manifest).map_err(|e| format!("manifest.json: {e}"))?;
        if manifest.format != FORMAT {
            return Err(Error::ArchiveFormat {
                format: manifest.format,
                engine: manifest.engine,
            });
        }
        if !entries.contains_key(ENTRY_JSON) {
            return Err(format!("the archive has no {ENTRY_JSON}").into());
        }
        if let Some(bad) = manifest.external.iter().find(|name| !safe_name(name)) {
            return Err(format!(
                "manifest.json lists external data file `{bad}`, which is not a plain relative path"
            )
            .into());
        }
        if !manifest.entry.ends_with(".json") {
            return Err(format!(
                "the archive's entry plan `{}` is not JSON; an archive holds a packed TypeScript project",
                manifest.entry
            ).into());
        }
        for (name, expected) in &manifest.files {
            let Some(content) = entries.get(name) else {
                return Err(format!(
                    "the manifest lists `{name}`, which the archive does not hold"
                )
                .into());
            };
            if content.len() as u64 != expected.size || sha256(content) != expected.sha256 {
                return Err(format!(
                    "`{name}` does not match its checksum in manifest.json; the archive is damaged or was changed"
                ).into());
            }
        }
        if let Some(extra) = entries
            .keys()
            .find(|name| !manifest.files.contains_key(*name))
        {
            return Err(format!("`{extra}` is in the archive but not in manifest.json").into());
        }
        let entry_name = Path::new(&manifest.entry);
        if manifest.entry.is_empty()
            || entry_name.components().count() != 1
            || !matches!(entry_name.components().next(), Some(Component::Normal(_)))
        {
            return Err(format!(
                "manifest.json names entry plan `{}`, which is not a file name",
                manifest.entry
            )
            .into());
        }
        Ok(Archive {
            path: PathBuf::new(),
            manifest,
            entries,
        })
    }

    /// The path the entry plan has once the archive is mounted.
    pub fn plan_path(&self) -> PathBuf {
        self.path.join(&self.manifest.entry)
    }

    /// A file by its path in the plan folder (`data/users.csv`); the entry plan by its name.
    pub fn get(&self, relative: &str) -> Option<&Arc<[u8]>> {
        if relative == self.manifest.entry {
            return self.entries.get(ENTRY_JSON);
        }
        self.entries.get(&format!("files/{relative}"))
    }

    /// Paths in the plan folder of every packed file except the entry plan.
    pub fn files(&self) -> impl Iterator<Item = &str> {
        self.manifest
            .files
            .keys()
            .filter_map(|name| name.strip_prefix("files/"))
    }

    /// Where an external data file (`relative` is in the manifest's `external`) is read
    /// from: beside the archive. `None` for every other path.
    pub fn external(&self, relative: &str) -> Option<PathBuf> {
        self.manifest
            .external
            .iter()
            .any(|e| e == relative)
            .then(|| self.beside(relative))
    }

    /// Where a path inside the archive is outside it: the same path next to the archive.
    fn beside(&self, relative: &str) -> PathBuf {
        self.path.parent().unwrap_or(Path::new("")).join(relative)
    }
}

fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('/')
        && !name.contains('\\')
        && name
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

pub fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Whether a path names a plan archive by its extension.
pub fn is_archive(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION))
}

static MOUNTED: RwLock<Vec<Arc<Archive>>> = RwLock::new(Vec::new());

/// Opens an archive and makes the paths inside it readable. Opening the same path again
/// replaces what was mounted, so a re-packed archive is read anew.
pub fn mount(path: &Path) -> Result<Arc<Archive>, Error> {
    let archive = Arc::new(Archive::open(path)?);
    let mut mounted = MOUNTED.write().unwrap();
    mounted.retain(|a| a.path != archive.path);
    mounted.push(archive.clone());
    Ok(archive)
}

/// The path to load for `path`: the entry plan when it is an archive, else `path` itself.
pub fn entry_path(path: &Path) -> Result<PathBuf, Error> {
    if is_archive(path) && path.is_file() {
        Ok(mount(path)?.plan_path())
    } else {
        Ok(path.to_path_buf())
    }
}

/// The archive `path` lies in and the path inside it (`/`-separated, may start with `..`).
/// An archive that is not mounted yet is mounted when an ancestor of `path` is a `.btz` file.
pub fn find(path: &Path) -> Option<(Arc<Archive>, String)> {
    let path = normalise(path);
    let inside = |archive: &Arc<Archive>| {
        path.strip_prefix(&archive.path)
            .ok()
            .map(|rest| (archive.clone(), slash(rest)))
    };
    if let Some(found) = MOUNTED.read().unwrap().iter().rev().find_map(inside) {
        return Some(found);
    }
    let candidate = path
        .ancestors()
        .skip(1)
        .find(|a| is_archive(a) && a.is_file())?;
    let archive = mount(candidate).ok()?;
    inside(&archive)
}

/// The archive a plan path is in, if any.
pub fn of(path: &Path) -> Option<Arc<Archive>> {
    find(path).map(|(archive, _)| archive)
}

fn slash(path: &Path) -> String {
    path.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// Reads a file of a plan: from the archive it is in, or from disk.
/// A data file packed as external (`bt pack --no-data`) is read from beside the archive.
pub fn read(path: &Path) -> io::Result<Vec<u8>> {
    match find(path) {
        Some((archive, relative)) => match (archive.get(&relative), archive.external(&relative)) {
            (Some(bytes), _) => Ok(bytes.to_vec()),
            (None, Some(beside)) => std::fs::read(&beside).map_err(|e| {
                io::Error::new(e.kind(), format!("`{relative}` was packed without its data; it is read from beside the archive, {}: {e}", beside.display()))
            }),
            (None, None) => Err(io::Error::new(io::ErrorKind::NotFound, format!("`{relative}` is not in the archive {}", archive.path.display()))),
        },
        None => std::fs::read(path),
    }
}

/// A reader over a file of a plan, for files that may be large (CSV data).
pub fn reader(path: &Path) -> io::Result<Box<dyn Read + Send>> {
    match find(path) {
        Some((archive, relative))
            if archive.get(&relative).is_none() && archive.external(&relative).is_some() =>
        {
            Ok(Box::new(std::fs::File::open(
                archive.external(&relative).unwrap(),
            )?))
        }
        Some(_) => Ok(Box::new(io::Cursor::new(read(path)?))),
        None => Ok(Box::new(std::fs::File::open(path)?)),
    }
}

pub fn read_to_string(path: &Path) -> io::Result<String> {
    String::from_utf8(read(path)?).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

pub fn is_file(path: &Path) -> bool {
    match find(path) {
        Some((archive, relative)) => {
            archive.get(&relative).is_some()
                || archive
                    .external(&relative)
                    .is_some_and(|beside| beside.is_file())
        }
        None => path.is_file(),
    }
}

/// Where a script writes `path` (`files.append`): next to the archive when `path` is inside
/// one, since an archive is never changed.
pub fn writable(path: &Path) -> PathBuf {
    match find(path) {
        Some((archive, relative)) => archive.beside(&relative),
        None => path.to_path_buf(),
    }
}

/// `files.read` at run time: the packed file, or, when the archive does not hold it, the file
/// next to the archive (where `files.append` writes).
pub fn read_for_script(path: &Path) -> io::Result<Vec<u8>> {
    match find(path) {
        Some((archive, relative)) => match archive.get(&relative) {
            Some(bytes) => Ok(bytes.to_vec()),
            None => {
                let beside = archive.beside(&relative);
                std::fs::read(&beside).map_err(|e| {
                    io::Error::new(
                        e.kind(),
                        format!(
                            "`{relative}` is not in the archive, and next to it {}: {e}",
                            beside.display()
                        ),
                    )
                })
            }
        },
        None => std::fs::read(path),
    }
}

/// Writes an archive: entries in a fixed order with fixed times and permissions, so the
/// same files give the same bytes. `files` maps a path in the plan folder to its contents.
/// The entry plan is a packed TypeScript project, so its name ends in `.json`; any other
/// entry is an error.
pub fn write(
    entry: &str,
    plan: &[u8],
    files: &BTreeMap<String, Vec<u8>>,
    engine: &str,
) -> Result<Vec<u8>, Error> {
    write_with_external(entry, plan, files, engine, Vec::new())
}

/// [`write`], listing `external` data files: paths in the plan folder the archive does not
/// hold, read from beside it.
pub fn write_with_external(
    entry: &str,
    plan: &[u8],
    files: &BTreeMap<String, Vec<u8>>,
    engine: &str,
    external: Vec<String>,
) -> Result<Vec<u8>, Error> {
    if !entry.ends_with(".json") {
        return Err(format!(
            "the entry plan `{entry}` is not JSON; an archive holds a packed TypeScript project"
        )
        .into());
    }
    let mut contents: BTreeMap<String, &[u8]> = files
        .iter()
        .map(|(path, bytes)| (format!("files/{path}"), bytes.as_slice()))
        .collect();
    contents.insert(ENTRY_JSON.into(), plan);
    let manifest = Manifest {
        format: FORMAT,
        entry: entry.to_owned(),
        engine: engine.to_owned(),
        files: contents
            .iter()
            .map(|(name, bytes)| {
                (
                    name.clone(),
                    FileEntry {
                        size: bytes.len() as u64,
                        sha256: sha256(bytes),
                    },
                )
            })
            .collect(),
        total_size: contents.values().map(|b| b.len() as u64).sum(),
        external,
    };
    if manifest.total_size > MAX_TOTAL {
        return Err(format!(
            "the files add up to {} MiB; an archive holds at most {} MiB",
            manifest.total_size >> 20,
            MAX_TOTAL >> 20
        )
        .into());
    }
    let manifest = serde_json::to_vec_pretty(&manifest).expect("manifest");
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .last_modified_time(zip::DateTime::default())
        .unix_permissions(0o644)
        .large_file(manifest.len() as u64 > u32::MAX as u64);
    let mut zip = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
    let fail = |e: &dyn std::fmt::Display| format!("cannot write the archive: {e}");
    for (name, bytes) in std::iter::once(("manifest.json", manifest.as_slice()))
        .chain(contents.iter().map(|(n, b)| (n.as_str(), *b)))
    {
        zip.start_file(
            name,
            options.large_file(bytes.len() as u64 >= u32::MAX as u64),
        )
        .map_err(|e| fail(&e))?;
        zip.write_all(bytes).map_err(|e| fail(&e))?;
    }
    Ok(zip.finish().map_err(|e| fail(&e))?.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<u8> {
        let files = BTreeMap::from([("data/users.csv".to_owned(), b"name\nann\n".to_vec())]);
        write("shop.json", b"{}", &files, "0.0.0").unwrap()
    }

    #[test]
    fn same_files_give_the_same_bytes_and_read_back() {
        assert_eq!(sample(), sample());
        let archive = Archive::from_bytes(&sample()).unwrap();
        assert_eq!(archive.get("shop.json").unwrap().as_ref(), b"{}");
        assert_eq!(
            archive.get("data/users.csv").unwrap().as_ref(),
            b"name\nann\n"
        );
        assert!(archive.get("plan.json").is_none());
        assert_eq!(archive.files().collect::<Vec<_>>(), ["data/users.csv"]);
        assert_eq!(archive.manifest.total_size, 11);
    }

    #[test]
    fn a_json_entry_is_kept_as_plan_json() {
        let files = BTreeMap::from([("flows/shop.ts".to_owned(), b"export {}".to_vec())]);
        let bytes = write("breaktest.resolved.json", b"{}", &files, "0.0.0").unwrap();
        let archive = Archive::from_bytes(&bytes).unwrap();
        assert_eq!(archive.manifest.format, FORMAT);
        assert!(archive.manifest.files.contains_key("plan.json"));
        assert_eq!(
            archive.get("breaktest.resolved.json").unwrap().as_ref(),
            b"{}"
        );
        assert_eq!(archive.files().collect::<Vec<_>>(), ["flows/shop.ts"]);
    }

    #[test]
    fn writing_an_entry_that_is_not_json_is_refused() {
        let error = write("shop.yaml", b"{}", &BTreeMap::new(), "0.0.0")
            .unwrap_err()
            .to_string();
        assert!(error.contains("not JSON"), "{error}");
    }

    fn archive_error(format: u64, entry: &str) -> Error {
        let mut out = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
        let manifest = Manifest {
            format,
            entry: entry.into(),
            engine: "0".into(),
            files: BTreeMap::from([(
                "plan.json".to_owned(),
                FileEntry {
                    size: 2,
                    sha256: sha256(b"{}"),
                },
            )]),
            total_size: 2,
            external: vec![],
        };
        for (name, body) in [
            ("manifest.json", serde_json::to_vec(&manifest).unwrap()),
            ("plan.json", b"{}".to_vec()),
        ] {
            out.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            out.write_all(&body).unwrap();
        }
        Archive::from_bytes(&out.finish().unwrap().into_inner())
            .err()
            .unwrap()
    }

    #[test]
    fn an_archive_with_a_non_json_entry_is_refused() {
        let error = archive_error(FORMAT, "plan.yaml").to_string();
        assert!(error.contains("not JSON"), "{error}");
    }

    #[test]
    fn archives_with_step_based_flows_require_repacking() {
        let error = archive_error(2, "breaktest.resolved.json");
        assert!(
            matches!(&error, Error::ArchiveFormat { format: 2, .. }),
            "{error}"
        );
        let error = error.to_string();
        assert!(
            error.contains("format 2") && error.contains("bt pack"),
            "{error}"
        );
    }

    #[test]
    fn a_changed_entry_is_refused() {
        let mut zip = zip::ZipArchive::new(io::Cursor::new(sample())).unwrap();
        let manifest = {
            let mut s = String::new();
            zip.by_name("manifest.json")
                .unwrap()
                .read_to_string(&mut s)
                .unwrap();
            s
        };
        let mut out = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        for (name, body) in [
            ("manifest.json", manifest.as_bytes()),
            ("plan.json", b"[]".as_slice()),
            ("files/data/users.csv", b"name\nann\n"),
        ] {
            out.start_file(name, options).unwrap();
            out.write_all(body).unwrap();
        }
        let bytes = out.finish().unwrap().into_inner();
        let error = Archive::from_bytes(&bytes).err().unwrap().to_string();
        assert!(
            error.contains("plan.json") && error.contains("checksum"),
            "{error}"
        );
    }

    #[test]
    fn a_jmeter_archive_points_at_the_importer() {
        let mut out = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
        out.start_file("testplan.jmx", zip::write::SimpleFileOptions::default())
            .unwrap();
        out.write_all(b"<jmeterTestPlan/>").unwrap();
        let error = Archive::from_bytes(&out.finish().unwrap().into_inner())
            .err()
            .unwrap();
        assert!(matches!(error, Error::JmeterArchive), "{error}");
        assert!(error.to_string().contains("bt import-jmx"), "{error}");
    }

    #[test]
    fn unsafe_names_are_refused() {
        assert!(safe_name("files/data/a.csv"));
        for name in ["/etc/passwd", "files/../x", "files//x", "files\\x", "./x"] {
            assert!(!safe_name(name), "{name}");
        }
    }
}
