//! Per-turn backups of regular project files. The temporary directory belongs to Studio,
//! outside the agent workspace. Only changed files survive the end of a turn.
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    time::SystemTime,
};
use tempfile::TempDir;

type Stamp = (u64, SystemTime);
fn inventory(root: &Path, dir: &Path, files: &mut BTreeMap<PathBuf, Stamp>) -> io::Result<()> {
    for item in fs::read_dir(dir)? {
        let item = item?;
        let path = item.path();
        if matches!(
            item.file_name().to_str(),
            Some(".bt" | ".git" | "node_modules" | "target")
        ) {
            continue;
        }
        let kind = item.file_type()?;
        if kind.is_dir() {
            inventory(root, &path, files)?;
        }
        if kind.is_file() {
            let meta = item.metadata()?;
            files.insert(
                path.strip_prefix(root).unwrap().into(),
                (meta.len(), meta.modified()?),
            );
        }
    }
    Ok(())
}
fn copy(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to.parent().unwrap())?;
    fs::copy(from, to).map(|_| ())
}
pub struct Snapshot {
    root: PathBuf,
    temp: TempDir,
    files: BTreeMap<PathBuf, Stamp>,
}
pub struct Changes {
    snapshot: Snapshot,
    pub files: Vec<PathBuf>,
}
impl Snapshot {
    pub fn capture(root: &Path) -> io::Result<Self> {
        let mut files = BTreeMap::new();
        inventory(root, root, &mut files)?;
        let temp = tempfile::tempdir()?;
        for file in files.keys() {
            copy(&root.join(file), &temp.path().join("before").join(file))?;
        }
        Ok(Self {
            root: root.into(),
            temp,
            files,
        })
    }
    pub fn finish(self) -> io::Result<Changes> {
        let mut current = BTreeMap::new();
        inventory(&self.root, &self.root, &mut current)?;
        let mut files = Vec::new();
        for (file, stamp) in &current {
            let original = self.temp.path().join("before").join(file);
            if self.files.get(file) == Some(stamp)
                || (original.exists() && fs::read(&original)? == fs::read(self.root.join(file))?)
            {
                fs::remove_file(original)?;
            } else {
                copy(
                    &self.root.join(file),
                    &self.temp.path().join("after").join(file),
                )?;
                files.push(file.clone());
            }
        }
        files.extend(
            self.files
                .keys()
                .filter(|f| !current.contains_key(*f))
                .cloned(),
        );
        Ok(Changes {
            snapshot: self,
            files,
        })
    }
}
#[derive(serde::Serialize)]
pub struct FileReview {
    before: Option<String>,
    after: Option<String>,
}

impl Changes {
    // Resolve only files from this turn's inventory. Later edits on disk must not
    // change the review, and snapshot contents stay out of chat history/events.
    pub fn review(&self, index: usize) -> Result<FileReview, String> {
        let file = self.files.get(index).ok_or("Unknown changed file")?;
        let read = |version: &str| -> Result<Option<String>, String> {
            let path = self.snapshot.temp.path().join(version).join(file);
            let meta = match fs::metadata(&path) {
                Ok(meta) if meta.is_file() => meta,
                Ok(_) => return Ok(None),
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                    ) =>
                {
                    return Ok(None);
                }
                Err(e) => return Err(e.to_string()),
            };
            if meta.len() > 1024 * 1024 {
                return Err("Diff unavailable for files over 1 MiB.".into());
            }
            let bytes = fs::read(path).map_err(|e| e.to_string())?;
            let text = String::from_utf8(bytes)
                .ok()
                .filter(|s| !s.contains('\0'))
                .ok_or("Diff unavailable for binary or non-UTF-8 files.")?;
            Ok(Some(text))
        };
        let before = read("before")?;
        let after = read("after")?;
        if before.is_none() && after.is_none() {
            return Err("File snapshots unavailable.".into());
        }
        Ok(FileReview { before, after })
    }

    fn restore(&self, file: &Path, version: &str) -> io::Result<()> {
        let backup = self.snapshot.temp.path().join(version).join(file);
        let target = self.snapshot.root.join(file);
        if backup.exists() {
            fs::create_dir_all(target.parent().unwrap())?;
            let tmp = tempfile::NamedTempFile::new_in(target.parent().unwrap())?;
            fs::copy(backup, tmp.path())?;
            tmp.persist(target)?;
        } else {
            fs::remove_file(target)?;
        }
        Ok(())
    }
    pub fn undo(&self) -> Result<(), String> {
        for file in &self.files {
            let mut path = self.snapshot.root.clone();
            for component in file.components() {
                path.push(component);
                if fs::symlink_metadata(&path).is_ok_and(|m| m.is_symlink()) {
                    return Err(format!("{} is now a symbolic link", path.display()));
                }
            }
            let bytes = |p: &Path| match fs::read(p) {
                Ok(data) => Ok(Some(data)),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(e.to_string()),
            };
            if bytes(&path)? != bytes(&self.snapshot.temp.path().join("after").join(file))? {
                return Err(format!("{} changed since this turn", file.display()));
            }
        }
        for (i, file) in self.files.iter().enumerate() {
            if let Err(e) = self.restore(file, "before") {
                for applied in self.files[..i].iter().rev() {
                    self.restore(applied, "after")
                        .map_err(|r| format!("{e}; rollback: {r}"))?;
                }
                return Err(e.to_string());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn review_uses_only_turn_snapshots_and_bounds_file_reads() {
        let root = tempfile::tempdir().unwrap();
        let path = |name: &str| root.path().join(name);
        fs::write(path("flow.ts"), "before").unwrap();
        fs::write(path("removed.ts"), "gone").unwrap();
        let snapshot = Snapshot::capture(root.path()).unwrap();
        fs::write(path("flow.ts"), "after").unwrap();
        fs::write(path("added.ts"), "").unwrap();
        fs::write(path("image.png"), [0, 1]).unwrap();
        fs::write(path("large.csv"), vec![b'x'; 1024 * 1024 + 1]).unwrap();
        fs::remove_file(path("removed.ts")).unwrap();
        let changes = snapshot.finish().unwrap();
        fs::write(path("flow.ts"), "later edit").unwrap();
        let review = |name: &str| {
            changes.review(
                changes
                    .files
                    .iter()
                    .position(|f| f == Path::new(name))
                    .unwrap(),
            )
        };
        let modified = review("flow.ts").unwrap();
        assert_eq!(modified.before.as_deref(), Some("before"));
        assert_eq!(modified.after.as_deref(), Some("after"));
        let added = review("added.ts").unwrap();
        assert_eq!(added.before, None);
        assert_eq!(added.after.as_deref(), Some(""));
        let removed = review("removed.ts").unwrap();
        assert_eq!(removed.before.as_deref(), Some("gone"));
        assert_eq!(removed.after, None);
        assert!(review("image.png").is_err());
        assert!(review("large.csv").is_err());
        assert!(changes.review(usize::MAX).is_err());
    }

    #[test]
    fn a_turn_undo_restores_edits_additions_and_deletions_together() {
        let root = tempfile::tempdir().unwrap();
        let path = |file: &str| root.path().join(file);
        fs::write(path("flow.ts"), "before").unwrap();
        fs::write(path("old.csv"), "data").unwrap();
        let snapshot = Snapshot::capture(root.path()).unwrap();
        fs::write(path("flow.ts"), "after").unwrap();
        fs::write(path("new.ts"), "new").unwrap();
        fs::remove_file(path("old.csv")).unwrap();
        let changes = snapshot.finish().unwrap();
        assert_eq!(changes.files.len(), 3);
        fs::write(path("new.ts"), "later edit").unwrap();
        assert!(changes.undo().is_err());
        assert_eq!(fs::read_to_string(path("flow.ts")).unwrap(), "after");
        fs::write(path("new.ts"), "new").unwrap();
        changes.undo().unwrap();
        assert_eq!(fs::read_to_string(path("flow.ts")).unwrap(), "before");
        assert_eq!(fs::read_to_string(path("old.csv")).unwrap(), "data");
        assert!(!path("new.ts").exists());
    }
}
