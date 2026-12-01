//! Unpacking a packed project (`.btz`, see [`crate::archive`]) back into a project folder:
//! `bt unpack`, Studio's File › Open of an archive, and the archive import into an open project.
//!
//! An archive holds the project's own files under `files/` next to what `bt pack` generates:
//! a source map (`<module>.map`) per module and `breaktest.project.json`. Only the project's
//! own files come out. The archive is verified first ([`Archive::open`]: the format, every
//! file's size and sha256 against `manifest.json`, plain relative names, no links).

use crate::Error;
use crate::archive::Archive;
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

/// The metadata `bt pack` writes into the archive's files; not a project file.
pub const METADATA: &str = "breaktest.project.json";

/// The project inside an archive: its own files, without what `bt pack` generated.
pub struct ProjectFiles {
    /// Every file by its path in the project folder (`flows/shop.ts`, `data/users.csv`).
    pub files: BTreeMap<String, Arc<[u8]>>,
    /// The project's configuration module (`breaktest.config.ts`), a key of `files`.
    pub entry: String,
    /// Data files packed without their contents (`bt pack --no-data`), by their path in the
    /// project folder.
    pub external: Vec<String>,
    /// The version of the engine that packed it.
    pub engine: String,
}

/// The project files of an opened archive. A module's generated source map (`flows/a.ts.map`
/// next to `flows/a.ts`) and the pack metadata are left out.
pub fn project_files(archive: &Archive) -> Result<ProjectFiles, Error> {
    let packed: Vec<&str> = archive.files().collect();
    let mut files = BTreeMap::new();
    for &name in &packed {
        let generated = name == METADATA
            || name
                .strip_suffix(".map")
                .is_some_and(|module| is_module(module) && packed.contains(&module));
        if generated {
            continue;
        }
        if let Some(problem) = unsafe_part(name) {
            return Err(format!("archive file `{name}` {problem}").into());
        }
        let bytes = archive.get(name).expect("listed file");
        files.insert(name.to_owned(), bytes.clone());
    }
    let metadata = archive
        .get(METADATA)
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(bytes).ok());
    let entry = metadata
        .as_ref()
        .and_then(|m| m["entryModule"].as_str())
        .unwrap_or(crate::typescript::MANIFEST)
        .to_owned();
    if !files.contains_key(&entry) {
        return Err(format!(
            "the archive holds no project configuration ({entry}); it can be run, but not unpacked into a project"
        )
        .into());
    }
    Ok(ProjectFiles {
        files,
        entry,
        external: archive.manifest.external.clone(),
        engine: archive.manifest.engine.clone(),
    })
}

fn is_module(path: &str) -> bool {
    [".ts", ".mts", ".js", ".mjs"]
        .iter()
        .any(|extension| path.ends_with(extension))
}

/// Why a part of a path cannot be a file name on every system, if it cannot: a drive or stream
/// (`:`) or a control character.
fn unsafe_part(name: &str) -> Option<&'static str> {
    if name.contains(':') {
        return Some("names a drive or stream (`:`)");
    }
    if name.chars().any(char::is_control) {
        return Some("has a control character in its name");
    }
    None
}

/// What [`unpack`] did.
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Unpacked {
    /// The project folder.
    pub folder: PathBuf,
    /// The project's configuration (`<folder>/breaktest.config.ts`): the file to open.
    pub config: PathBuf,
    /// Every file written, by its path in the project folder.
    pub files: Vec<String>,
    /// Data files the archive left out that were found beside it (where a run of the archive
    /// reads them) and copied into the project.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub copied: Vec<String>,
    /// Data files the archive left out and that were not beside it: copy them into the
    /// project, at these paths, before it runs.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub missing: Vec<String>,
    /// The version of the engine that packed it.
    pub engine: String,
}

/// Where an archive unpacks by default: a folder named after it, next to it
/// (`shop.btz` → `shop/`).
pub fn default_folder(archive: &Path) -> PathBuf {
    let stem = archive
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "project".into());
    archive.with_file_name(stem)
}

/// Whether `folder` holds anything: unpacking into it then needs the user's say-so. A file at
/// that path is an error.
pub fn folder_in_use(folder: &Path) -> Result<bool, Error> {
    match std::fs::symlink_metadata(folder) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(source) => Err(Error::Io {
            path: folder.to_owned(),
            source,
        }),
        Ok(meta) if meta.is_dir() => Ok(std::fs::read_dir(folder)
            .map_err(|source| Error::Io {
                path: folder.to_owned(),
                source,
            })?
            .next()
            .is_some()),
        Ok(_) => Err(format!("{} is a file, not a folder", folder.display()).into()),
    }
}

/// Unpacks the archive `path` into the project folder `folder`. A folder that holds anything is
/// refused unless `replace`: then the archive's files are written over the files of the same
/// name, and the folder's other files stay. Nothing is written when the archive does not verify.
/// A data file the archive left out is copied from beside the archive when it is there.
pub fn unpack(path: &Path, folder: &Path, replace: bool) -> Result<Unpacked, Error> {
    let archive = Archive::open(path)?;
    let project = project_files(&archive)?;
    if !replace && folder_in_use(folder)? {
        return Err(format!(
            "{} already exists and is not empty; choose another folder, or unpack into it to replace the files of the same name",
            folder.display()
        )
        .into());
    }
    let beside = path.parent().unwrap_or(Path::new(""));
    let mut copied = Vec::new();
    let mut missing = Vec::new();
    let mut writes: Vec<(String, Arc<[u8]>)> = project
        .files
        .iter()
        .map(|(name, bytes)| (name.clone(), bytes.clone()))
        .collect();
    for name in &project.external {
        if let Some(problem) = unsafe_part(name) {
            return Err(format!("external data file `{name}` {problem}").into());
        }
        let source = beside.join(name);
        // Only a plain file beside the archive, never one inside the folder being written.
        match std::fs::symlink_metadata(&source) {
            Ok(meta) if meta.is_file() && !source.starts_with(folder) => {
                let bytes = std::fs::read(&source).map_err(|source_error| Error::Io {
                    path: source.clone(),
                    source: source_error,
                })?;
                writes.push((name.clone(), Arc::from(bytes)));
                copied.push(name.clone());
            }
            _ => missing.push(name.clone()),
        }
    }
    // A new folder is written next to where it goes and moved there when every file is
    // written, so a failure leaves nothing half unpacked.
    let fresh = std::fs::symlink_metadata(folder).is_err();
    let staging = fresh.then(|| {
        let name = folder.file_name().unwrap_or_default().to_string_lossy();
        folder.with_file_name(format!(".{name}.unpacking-{}", std::process::id()))
    });
    let written = (|| {
        let target = staging.as_deref().unwrap_or(folder);
        std::fs::create_dir_all(target).map_err(|source| Error::Io {
            path: target.to_owned(),
            source,
        })?;
        write_files(target, &writes)?;
        if let Some(staging) = &staging {
            std::fs::rename(staging, folder).map_err(|source| Error::Io {
                path: folder.to_owned(),
                source,
            })?;
        }
        Ok::<_, Error>(())
    })();
    if let Err(error) = written {
        if let Some(staging) = &staging {
            let _ = std::fs::remove_dir_all(staging);
        }
        return Err(error);
    }
    Ok(Unpacked {
        folder: folder.to_owned(),
        config: folder.join(&project.entry),
        files: writes.into_iter().map(|(name, _)| name).collect(),
        copied,
        missing,
        engine: project.engine,
    })
}

/// Writes each file under `folder`, never through a link out of it.
fn write_files(folder: &Path, writes: &[(String, Arc<[u8]>)]) -> Result<(), Error> {
    let root = folder.canonicalize().map_err(|source| Error::Io {
        path: folder.to_owned(),
        source,
    })?;
    for (name, bytes) in writes {
        let target = inside(&root, name)?;
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|source| Error::Io {
                path: parent.to_owned(),
                source,
            })?;
            let real = parent.canonicalize().map_err(|source| Error::Io {
                path: parent.to_owned(),
                source,
            })?;
            if !real.starts_with(&root) {
                return Err(format!(
                    "{name} would be written outside {}, through a link",
                    folder.display()
                )
                .into());
            }
        }
        if std::fs::symlink_metadata(&target).is_ok_and(|m| !m.is_file()) {
            return Err(format!(
                "{} is a link or a folder; the archive's {name} is not written over it",
                target.display()
            )
            .into());
        }
        std::fs::write(&target, bytes).map_err(|source| Error::Io {
            path: target.clone(),
            source,
        })?;
    }
    Ok(())
}

/// `root` joined with the archive path `name`, refused when it would lead out of `root`.
fn inside(root: &Path, name: &str) -> Result<PathBuf, Error> {
    let relative = Path::new(name);
    if name.contains('\\')
        || !relative
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
    {
        return Err(format!("archive file `{name}` is not a plain relative path").into());
    }
    let target = root.join(relative);
    if !target.starts_with(root) {
        return Err(format!("archive file `{name}` leads outside the project folder").into());
    }
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn files(entries: &[(&str, &str)]) -> BTreeMap<String, Vec<u8>> {
        entries
            .iter()
            .map(|(name, text)| ((*name).to_owned(), text.as_bytes().to_vec()))
            .collect()
    }

    fn pack(dir: &Path, external: &[&str]) -> PathBuf {
        let bytes = crate::archive::write_with_external(
            "breaktest.resolved.json",
            b"{}",
            &files(&[
                ("breaktest.config.ts", "export default {}"),
                ("breaktest.config.ts.map", "{}"),
                ("flows/shop.ts", "export {}"),
                ("flows/shop.ts.map", "{}"),
                ("data/users.csv", "name\nann\n"),
                ("notes.map", "a real file named .map"),
                (METADATA, r#"{"entryModule":"breaktest.config.ts"}"#),
            ]),
            "9.9.9",
            external.iter().map(|s| (*s).to_owned()).collect(),
        )
        .unwrap();
        let path = dir.join("shop.btz");
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn unpacks_the_project_files_without_what_pack_generated() {
        let dir = tempfile::tempdir().unwrap();
        let archive = pack(dir.path(), &[]);
        let folder = default_folder(&archive);
        assert_eq!(folder, dir.path().join("shop"));
        let unpacked = unpack(&archive, &folder, false).unwrap();
        assert_eq!(unpacked.config, folder.join("breaktest.config.ts"));
        assert_eq!(
            unpacked.files,
            [
                "breaktest.config.ts",
                "data/users.csv",
                "flows/shop.ts",
                "notes.map"
            ]
        );
        assert_eq!(unpacked.engine, "9.9.9");
        assert_eq!(
            std::fs::read_to_string(folder.join("data/users.csv")).unwrap(),
            "name\nann\n"
        );
        for generated in ["flows/shop.ts.map", "breaktest.config.ts.map", METADATA] {
            assert!(!folder.join(generated).exists(), "{generated}");
        }
        // Not again into the same folder unless replacing is allowed.
        let error = unpack(&archive, &folder, false).unwrap_err().to_string();
        assert!(error.contains("not empty"), "{error}");
        std::fs::write(folder.join("data/users.csv"), "changed").unwrap();
        std::fs::write(folder.join("mine.txt"), "kept").unwrap();
        unpack(&archive, &folder, true).unwrap();
        assert_eq!(
            std::fs::read_to_string(folder.join("data/users.csv")).unwrap(),
            "name\nann\n"
        );
        assert_eq!(
            std::fs::read_to_string(folder.join("mine.txt")).unwrap(),
            "kept"
        );
        // An empty folder is free.
        let empty = dir.path().join("empty");
        std::fs::create_dir(&empty).unwrap();
        assert!(!folder_in_use(&empty).unwrap());
        unpack(&archive, &empty, false).unwrap();
    }

    #[test]
    fn reports_left_out_data_and_copies_what_lies_beside_the_archive() {
        let dir = tempfile::tempdir().unwrap();
        let archive = pack(dir.path(), &["data/big.csv", "data/private.csv"]);
        std::fs::create_dir(dir.path().join("data")).unwrap();
        std::fs::write(dir.path().join("data/big.csv"), "id\n1\n").unwrap();
        let folder = dir.path().join("out");
        let unpacked = unpack(&archive, &folder, false).unwrap();
        assert_eq!(unpacked.copied, ["data/big.csv"]);
        assert_eq!(unpacked.missing, ["data/private.csv"]);
        assert_eq!(
            std::fs::read_to_string(folder.join("data/big.csv")).unwrap(),
            "id\n1\n"
        );
        assert!(!folder.join("data/private.csv").exists());
    }

    /// An archive of `entries` as they are, with a manifest that lists them; `tamper` gives
    /// the last one a wrong checksum.
    fn raw_archive(dir: &Path, entries: &[(&str, &[u8])], tamper: bool) -> PathBuf {
        let mut files = serde_json::Map::new();
        for (name, bytes) in entries {
            files.insert(
                (*name).to_owned(),
                serde_json::json!({"size": bytes.len(), "sha256": crate::archive::sha256(bytes)}),
            );
        }
        if tamper {
            let last = entries.last().unwrap().0;
            files[last]["sha256"] = "0".repeat(64).into();
        }
        let manifest = serde_json::json!({"format": crate::archive::FORMAT, "entry": "breaktest.resolved.json", "engine": "0", "files": files, "totalSize": 0});
        let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        out.start_file("manifest.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        out.write_all(manifest.to_string().as_bytes()).unwrap();
        for (name, bytes) in entries {
            out.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            out.write_all(bytes).unwrap();
        }
        let path = dir.join("raw.btz");
        std::fs::write(&path, out.finish().unwrap().into_inner()).unwrap();
        path
    }

    #[test]
    fn a_file_that_does_not_match_its_checksum_is_refused_and_nothing_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let entries: &[(&str, &[u8])] = &[
            ("plan.json", b"{}"),
            ("files/breaktest.config.ts", b"export default {}"),
        ];
        let folder = dir.path().join("out");
        unpack(&raw_archive(dir.path(), entries, false), &folder, false).unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
        let archive = raw_archive(dir.path(), entries, true);
        let error = unpack(&archive, &folder, false).unwrap_err().to_string();
        assert!(error.contains("checksum"), "{error}");
        assert!(!folder.exists());
    }

    #[test]
    fn paths_out_of_the_folder_and_links_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "files/../escape.ts",
            "../escape.ts",
            "/etc/escape.ts",
            "files\\..\\escape.ts",
        ] {
            let archive = raw_archive(dir.path(), &[("plan.json", b"{}"), (name, b"x")], false);
            let error = unpack(&archive, &dir.path().join("out"), false)
                .unwrap_err()
                .to_string();
            assert!(
                error.contains("not a plain relative path"),
                "{name}: {error}"
            );
        }
        let archive = raw_archive(
            dir.path(),
            &[
                ("plan.json", b"{}"),
                ("files/C:evil.ts", b"x"),
                ("files/breaktest.config.ts", b""),
            ],
            false,
        );
        let error = unpack(&archive, &dir.path().join("out"), false)
            .unwrap_err()
            .to_string();
        assert!(error.contains("drive"), "{error}");
        // A symbolic link entry.
        let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        out.add_symlink(
            "files/link.ts",
            "/etc/passwd",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        let link = dir.path().join("link.btz");
        std::fs::write(&link, out.finish().unwrap().into_inner()).unwrap();
        let error = unpack(&link, &dir.path().join("out"), false)
            .unwrap_err()
            .to_string();
        assert!(error.contains("link"), "{error}");
        assert!(!dir.path().join("out").exists());
        assert!(!dir.path().join("escape.ts").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_links_out_of_the_project_is_not_written_through() {
        let dir = tempfile::tempdir().unwrap();
        let archive = pack(dir.path(), &[]);
        let folder = dir.path().join("out");
        let elsewhere = dir.path().join("elsewhere");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, folder.join("flows")).unwrap();
        let error = unpack(&archive, &folder, true).unwrap_err().to_string();
        assert!(error.contains("outside"), "{error}");
        assert!(!elsewhere.join("shop.ts").exists());
    }
}
