//! The explorer's file actions that name a new entry: a new empty file, and renaming a file or
//! folder within its folder. Every path stays inside the project folder: a relative path with
//! `..`, `.` or a root is refused, and so is a folder that leads outside through a link.

use std::path::{Component, Path, PathBuf};

/// A name the user typed for a file or folder: one plain path component.
fn entry_name(name: &str) -> Result<&str, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Enter a name".into());
    }
    if name == "." || name == ".." || name.contains(['/', '\\']) || name.contains('\0') {
        return Err(format!(
            "`{name}` is not a file name: use a name without `/`, `\\` or `..`"
        ));
    }
    Ok(name)
}

/// `relative` (with `/`, as the explorer names entries) checked to stay below the project
/// folder. Empty names the project folder itself.
fn relative_parts(relative: &str) -> Result<Vec<&str>, String> {
    if relative.is_empty() {
        return Ok(Vec::new());
    }
    let outside = || format!("`{relative}` is not a path inside the project folder");
    if Path::new(relative).is_absolute() || relative.starts_with(['/', '\\']) {
        return Err(outside());
    }
    let parts: Vec<&str> = relative.split(['/', '\\']).collect();
    for part in &parts {
        let mut components = Path::new(part).components();
        if !matches!(
            (components.next(), components.next()),
            (Some(Component::Normal(_)), None)
        ) {
            return Err(outside());
        }
    }
    Ok(parts)
}

/// The existing folder `relative` names under `root` (both canonical), when it is inside it.
fn project_folder(root: &Path, relative: &[&str]) -> Result<PathBuf, String> {
    let folder = relative
        .iter()
        .fold(root.to_path_buf(), |path, part| path.join(part));
    let folder = folder
        .canonicalize()
        .map_err(|e| format!("{}: {e}", relative.join("/")))?;
    if !folder.starts_with(root) || !folder.is_dir() {
        return Err(format!(
            "`{}` is not a folder of the project",
            relative.join("/")
        ));
    }
    Ok(folder)
}

fn canonical_root(root: &str) -> Result<PathBuf, String> {
    Path::new(root)
        .canonicalize()
        .map_err(|e| format!("{root}: {e}"))
}

/// Whether `a` and `b` are one entry: the same name told apart by case only on a file system
/// that ignores case.
fn same_entry(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match (a.symlink_metadata(), b.symlink_metadata()) {
            (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
            _ => false,
        }
    }
    #[cfg(not(unix))]
    {
        a.file_name()
            .zip(b.file_name())
            .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
    }
}

/// Creates the empty file `name` in `folder` (relative to the project folder `root`, empty for
/// the project folder). An existing entry of that name is left alone and the call refused.
/// Answers the new file's path relative to `root`.
#[tauri::command]
pub fn create_project_file(root: String, folder: String, name: String) -> Result<String, String> {
    let name = entry_name(&name)?;
    let parts = relative_parts(&folder)?;
    let dir = project_folder(&canonical_root(&root)?, &parts)?;
    let relative = parts
        .iter()
        .chain([&name])
        .copied()
        .collect::<Vec<_>>()
        .join("/");
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dir.join(name))
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::AlreadyExists => format!("{relative} already exists"),
            _ => format!("cannot create {relative}: {e}"),
        })?;
    Ok(relative)
}

/// Renames the file or folder `from` (relative to the project folder `root`) to `name` in the
/// same folder. Refuses a name another entry has, and the project's `manifest` (its
/// `breaktest.config.ts` or plan file) or a folder holding it. Answers the new path relative to
/// `root`.
#[tauri::command]
pub fn rename_project_entry(
    root: String,
    from: String,
    name: String,
    manifest: String,
) -> Result<String, String> {
    let name = entry_name(&name)?;
    let parts = relative_parts(&from)?;
    let Some((old, folder)) = parts.split_last() else {
        return Err("Choose a file or folder of the project".into());
    };
    let dir = project_folder(&canonical_root(&root)?, folder)?;
    let source = dir.join(old);
    source
        .symlink_metadata()
        .map_err(|e| format!("{from}: {e}"))?;
    if let Ok(manifest) = Path::new(&manifest).canonicalize()
        && manifest.starts_with(&source)
    {
        return Err("The project's configuration file keeps its name".into());
    }
    let relative = folder
        .iter()
        .chain([&name])
        .copied()
        .collect::<Vec<_>>()
        .join("/");
    if *old == name {
        return Ok(relative);
    }
    let target = dir.join(name);
    // Checked, then renamed: `rename` would replace a file of that name. A case-only rename
    // finds the entry itself under the new name where case does not count.
    if target.symlink_metadata().is_ok() && !same_entry(&source, &target) {
        return Err(format!("{relative} already exists"));
    }
    std::fs::rename(&source, &target).map_err(|e| format!("cannot rename {from}: {e}"))?;
    Ok(relative)
}

/// Removes `folder` and the folders around it below `flows/`, as far as they are empty: what an
/// explorer folder leaves behind once its flows moved or were deleted.
#[tauri::command]
pub fn prune_project_folder(root: String, folder: String) -> Result<(), String> {
    let root = canonical_root(&root)?;
    let mut parts = relative_parts(&folder)?;
    if parts.first() != Some(&"flows") {
        return Err(format!("`{folder}` is not a folder below flows/"));
    }
    while parts.len() > 1 {
        // `remove_dir` refuses a folder that still holds anything, also what Studio hides.
        if let Ok(dir) = project_folder(&root, &parts)
            && std::fs::remove_dir(dir).is_err()
        {
            break;
        }
        parts.pop();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("breaktest.config.ts"), "").unwrap();
        std::fs::create_dir_all(dir.path().join("data/nested")).unwrap();
        std::fs::write(dir.path().join("data/users.csv"), "name\n").unwrap();
        let root = dir.path().to_string_lossy().into_owned();
        (dir, root)
    }

    #[test]
    fn names_are_one_plain_component() {
        for bad in ["", "  ", ".", "..", "a/b", "a\\b", "../x", "/etc"] {
            assert!(entry_name(bad).is_err(), "{bad:?}");
        }
        assert_eq!(entry_name(" notes.txt ").unwrap(), "notes.txt");
        assert_eq!(entry_name(".env").unwrap(), ".env");
    }

    #[test]
    fn relative_paths_stay_below_the_project() {
        for bad in ["..", "../x", "a/../b", "a/./b", "/etc", "\\x", "a//b", "a/"] {
            assert!(relative_parts(bad).is_err(), "{bad:?}");
        }
        assert_eq!(relative_parts("").unwrap(), Vec::<&str>::new());
        assert_eq!(relative_parts("data/nested").unwrap(), ["data", "nested"]);
    }

    #[test]
    fn a_new_file_is_empty_and_never_replaces_one() {
        let (dir, root) = project();
        let created = create_project_file(root.clone(), "data".into(), "new.txt".into()).unwrap();
        assert_eq!(created, "data/new.txt");
        assert_eq!(std::fs::read(dir.path().join("data/new.txt")).unwrap(), b"");
        assert_eq!(
            create_project_file(root.clone(), "".into(), "top.ts".into()).unwrap(),
            "top.ts"
        );
        let taken = create_project_file(root.clone(), "data".into(), "users.csv".into());
        assert!(taken.unwrap_err().contains("already exists"));
        assert_eq!(
            std::fs::read_to_string(dir.path().join("data/users.csv")).unwrap(),
            "name\n"
        );
        assert!(create_project_file(root.clone(), "".into(), "data".into()).is_err());
        assert!(create_project_file(root.clone(), "..".into(), "out.txt".into()).is_err());
        assert!(create_project_file(root.clone(), "data".into(), "../out.txt".into()).is_err());
        assert!(create_project_file(root.clone(), "missing".into(), "a.txt".into()).is_err());
        assert!(!dir.path().parent().unwrap().join("out.txt").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_out_of_the_project_is_not_a_project_folder() {
        let (dir, root) = project();
        let outside = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), dir.path().join("link")).unwrap();
        assert!(create_project_file(root.clone(), "link".into(), "a.txt".into()).is_err());
        std::fs::write(outside.path().join("b.txt"), "").unwrap();
        assert!(
            rename_project_entry(root, "link/b.txt".into(), "c.txt".into(), String::new()).is_err()
        );
        assert!(outside.path().join("b.txt").exists());
    }

    #[test]
    fn a_rename_keeps_the_folder_and_refuses_a_taken_name() {
        let (dir, root) = project();
        let manifest = dir
            .path()
            .join("breaktest.config.ts")
            .to_string_lossy()
            .into_owned();
        let rename = |from: &str, name: &str| {
            rename_project_entry(root.clone(), from.into(), name.into(), manifest.clone())
        };
        assert_eq!(
            rename("data/users.csv", "people.csv").unwrap(),
            "data/people.csv"
        );
        assert!(dir.path().join("data/people.csv").exists());
        std::fs::write(dir.path().join("data/other.csv"), "other").unwrap();
        assert!(
            rename("data/people.csv", "other.csv")
                .unwrap_err()
                .contains("already exists")
        );
        assert!(rename("data/people.csv", "nested").is_err());
        assert_eq!(
            std::fs::read_to_string(dir.path().join("data/other.csv")).unwrap(),
            "other"
        );
        assert!(rename("data/people.csv", "../people.csv").is_err());
        assert!(rename("../x", "y").is_err());
        assert!(rename("data/missing.csv", "y.csv").is_err());
        // A case-only rename is a rename, also where the file system ignores case.
        assert_eq!(
            rename("data/people.csv", "People.csv").unwrap(),
            "data/People.csv"
        );
        assert!(
            std::fs::read_dir(dir.path().join("data"))
                .unwrap()
                .any(|e| e.unwrap().file_name() == "People.csv")
        );
        assert_eq!(rename("data", "inputs").unwrap(), "inputs");
        assert!(dir.path().join("inputs/nested").is_dir());
    }

    #[test]
    fn the_configuration_keeps_its_name() {
        let (dir, root) = project();
        let manifest = dir
            .path()
            .join("breaktest.config.ts")
            .to_string_lossy()
            .into_owned();
        assert!(
            rename_project_entry(
                root.clone(),
                "breaktest.config.ts".into(),
                "x.ts".into(),
                manifest.clone()
            )
            .is_err()
        );
        // A single-file plan in a folder: the folder holding it keeps its name too.
        std::fs::write(dir.path().join("data/plan.ts"), "").unwrap();
        let plan = dir
            .path()
            .join("data/plan.ts")
            .to_string_lossy()
            .into_owned();
        assert!(rename_project_entry(root, "data".into(), "inputs".into(), plan).is_err());
        assert!(dir.path().join("breaktest.config.ts").exists());
    }

    #[test]
    fn pruning_removes_only_empty_folders_below_flows() {
        let (dir, root) = project();
        std::fs::create_dir_all(dir.path().join("flows/a/b/c")).unwrap();
        std::fs::write(dir.path().join("flows/a/.keep"), "").unwrap();
        prune_project_folder(root.clone(), "flows/a/b/c".into()).unwrap();
        assert!(!dir.path().join("flows/a/b").exists());
        assert!(dir.path().join("flows/a/.keep").exists());
        assert!(prune_project_folder(root.clone(), "data".into()).is_err());
        assert!(prune_project_folder(root, "flows/../data".into()).is_err());
    }
}
