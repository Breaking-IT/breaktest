//! File › Save As…: the open project written to another folder, where Studio then continues.
//!
//! Everything in the project folder goes along, with the editor's unsaved text in place of the
//! files it belongs to, and the saved runs (`results/`) when asked. The folder the project is
//! in is only read: its files on disk stay as they are, unsaved changes included.
//!
//! Left out is what is made again where it is needed: Studio's own working folder (`.bt/`:
//! the running Studio's address, the agents' scratch files and chats), `node_modules/`, cache
//! folders (those marked with a `CACHEDIR.TAG`), the results store's locks and staging, and a
//! run the engine is still writing. Links are copied as links, never followed.
//!
//! The copy is written next to where it goes and moved there when it is complete, so a copy
//! that fails leaves nothing at the chosen place and Studio stays in the project it has open.

use serde::Serialize;
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use tauri::{AppHandle, Emitter};

/// What [`save`] wrote.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Saved {
    /// The project's configuration in the new folder: the file to open.
    config: String,
    files: u64,
    bytes: u64,
    /// Saved runs copied.
    runs: usize,
    /// Runs the engine was still writing, which were left out.
    runs_left_out: Vec<String>,
    notes: Vec<String>,
}

/// The folder of a project's configuration (`breaktest.config.ts`), with links resolved. A plan
/// in a single file has no folder of its own to copy.
fn project_root(plan: &Path) -> Result<PathBuf, String> {
    let is_project = plan
        .file_name()
        .is_some_and(|name| name.to_string_lossy().starts_with("breaktest.config."));
    if !is_project {
        return Err(format!(
            "{} is a plan in one file, not a project folder",
            plan.display()
        ));
    }
    let folder = plan.parent().ok_or("the project has no folder")?;
    folder
        .canonicalize()
        .map_err(|e| format!("{}: {e}", folder.display()))
}

/// `path` with its links resolved as far as it exists; what does not exist yet is appended.
fn resolved(path: &Path) -> PathBuf {
    let mut rest = Vec::new();
    let mut at = path;
    loop {
        if let Ok(real) = at.canonicalize() {
            return rest.iter().rev().fold(real, |path, part| path.join(part));
        }
        match (at.parent(), at.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_owned());
                at = parent;
            }
            _ => return path.to_owned(),
        }
    }
}

/// Files a file manager leaves in a folder it showed; a folder with only these is empty.
fn desktop_file(name: &str) -> bool {
    matches!(name, ".DS_Store" | "Thumbs.db" | "desktop.ini")
}

/// Whether `folder` holds anything: a project is never written into such a folder. A file at
/// that path is an error.
fn in_use(folder: &Path) -> Result<bool, String> {
    match std::fs::symlink_metadata(folder) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("{}: {error}", folder.display())),
        Ok(meta) if meta.is_dir() => Ok(std::fs::read_dir(folder)
            .map_err(|e| format!("{}: {e}", folder.display()))?
            .flatten()
            .any(|entry| !desktop_file(&entry.file_name().to_string_lossy()))),
        Ok(_) => Err(format!("{} is not a folder", folder.display())),
    }
}

/// Why the project of `source` cannot be saved into `folder`, if it cannot: the folder holds
/// files, or it is the project's own folder or lies inside it.
fn refused(source: &Path, folder: &Path) -> Result<(), String> {
    let real = resolved(folder);
    if real == source {
        return Err(format!(
            "{} is the folder the project is in; choose another name or location",
            folder.display()
        ));
    }
    if real.starts_with(source) {
        return Err(format!(
            "{} is inside the project's own folder; choose a location outside it",
            folder.display()
        ));
    }
    if in_use(folder)? {
        return Err(format!(
            "{} already exists and is not empty; choose another name or location",
            folder.display()
        ));
    }
    Ok(())
}

/// The folder the project of `source` is saved as: the new folder `name` in the folder
/// `location`. The name is one folder name, as typed; a folder of that name that holds files is
/// refused, an empty one is used.
fn target(source: &Path, location: &Path, name: &str) -> Result<PathBuf, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Enter a name for the project's folder".into());
    }
    if name == "." || name == ".." || name.contains(['/', '\\', ':', '\0']) {
        return Err(format!(
            "`{name}` is not a folder name: use a name without `/`, `\\`, `:` or `..`"
        ));
    }
    if location.as_os_str().is_empty() {
        return Err("Choose where to save the project".into());
    }
    if std::fs::symlink_metadata(location).is_ok() && !location.is_dir() {
        return Err(format!("{} is not a folder", location.display()));
    }
    let folder = location.join(name);
    refused(source, &folder)?;
    Ok(folder)
}

/// Where the project of `plan` is saved as `name` in the folder `location`, or why it cannot.
#[tauri::command]
pub fn save_as_target(plan: String, location: String, name: String) -> Result<String, String> {
    let source = project_root(Path::new(&plan))?;
    let folder = target(&source, Path::new(&location), &name)?;
    Ok(folder.to_string_lossy().into_owned())
}

enum Kind {
    Folder,
    File(u64),
    Link,
}

/// What a copy of the project takes, parents before what they hold.
#[derive(Default)]
struct Listed {
    entries: Vec<(PathBuf, Kind)>,
    bytes: u64,
    runs: usize,
}

/// A saved run's folder, directly inside the results directory.
fn run_folder(root: &Path, path: &Path) -> bool {
    bt_plan::stored_result_entry(root, path) || path.join("run.json").is_file()
}

/// The dashboard Studio keeps beside a run that was imported as a flat bundle.
fn run_cache(name: &str) -> bool {
    name.starts_with('.') && name.ends_with("-studio-dashboard-v1.zst")
}

struct Walk<'a> {
    root: &'a Path,
    /// The runs to copy, by id; `None` leaves the saved runs out.
    runs: Option<&'a bt_results::HeldRuns>,
    listed: Listed,
}

impl Walk<'_> {
    fn folder(&mut self, relative: &Path) -> Result<(), String> {
        let dir = self.root.join(relative);
        let results = relative == Path::new("results");
        let mut entries: Vec<_> = std::fs::read_dir(&dir)
            .map_err(|e| format!("{}: {e}", dir.display()))?
            .collect::<Result<_, _>>()
            .map_err(|e| format!("{}: {e}", dir.display()))?;
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = entry.path();
            let meta = match std::fs::symlink_metadata(&path) {
                Ok(meta) => meta,
                // Gone since the folder was read: a temporary file.
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(format!("{}: {e}", path.display())),
            };
            if name == "node_modules"
                || desktop_file(&name)
                || name.ends_with(".btz.part")
                || (relative.as_os_str().is_empty() && name == ".bt")
            {
                continue;
            }
            let below = relative.join(&name);
            if meta.is_symlink() {
                self.listed.entries.push((below, Kind::Link));
                continue;
            }
            if results {
                if bt_results::working_entry(&name) {
                    continue;
                }
                let run = meta.is_dir() && run_folder(self.root, &path);
                let stored =
                    run || run_cache(&name) || bt_plan::stored_result_entry(self.root, &path);
                match self.runs {
                    None if stored => continue,
                    Some(held) if run && !held.saved.contains(&name) => continue,
                    Some(_) if run => self.listed.runs += 1,
                    _ => {}
                }
            }
            if meta.is_dir() {
                if path.join("CACHEDIR.TAG").is_file() {
                    continue;
                }
                self.listed.entries.push((below.clone(), Kind::Folder));
                self.folder(&below)?;
            } else if meta.is_file() {
                self.listed.bytes += meta.len();
                self.listed.entries.push((below, Kind::File(meta.len())));
            }
        }
        Ok(())
    }
}

#[cfg(unix)]
fn link(to: &Path, at: &Path, _source: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(to, at)
}

#[cfg(windows)]
fn link(to: &Path, at: &Path, source: &Path) -> std::io::Result<()> {
    if source.is_dir() {
        std::os::windows::fs::symlink_dir(to, at)
    } else {
        std::os::windows::fs::symlink_file(to, at)
    }
}

/// Where the unsaved text of the file `path` (as Studio names it) goes in the copy: its path
/// in the project folder `given` (as Studio names that), which is `source` with links resolved.
fn buffer_place(given: &Path, source: &Path, path: &Path) -> Result<PathBuf, String> {
    let relative = path
        .strip_prefix(given)
        .or_else(|_| path.strip_prefix(source))
        .map_err(|_| format!("{} is not a file of the project", path.display()))?;
    let plain = !relative.as_os_str().is_empty()
        && relative
            .components()
            .all(|part| matches!(part, Component::Normal(_)));
    if !plain {
        return Err(format!("{} is not a file of the project", path.display()));
    }
    Ok(relative.to_owned())
}

/// Writes the project of `plan` into the new or empty folder `folder`: its files, `buffers`
/// (unsaved text by the file's path) in place of the files they belong to, and the saved runs
/// with `include_results`. `progress` hears the bytes copied so far and their total.
fn save(
    plan: &Path,
    folder: &Path,
    buffers: &HashMap<String, String>,
    include_results: bool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<Saved, String> {
    let source = project_root(plan)?;
    refused(&source, folder)?;
    let given = plan.parent().unwrap_or(Path::new(""));
    let places = buffers
        .iter()
        .map(|(path, text)| Ok((buffer_place(given, &source, Path::new(path))?, text)))
        .collect::<Result<Vec<_>, String>>()?;

    // No edit, import or recovery changes the saved runs while they are copied.
    let held = if include_results {
        bt_results::hold(&source.join("results"))?
    } else {
        None
    };
    let runs = held.as_ref().map(|held| held.runs()).transpose()?;
    let mut walk = Walk {
        root: &source,
        runs: include_results.then(|| runs.as_ref().unwrap_or(&NO_RUNS)),
        listed: Listed::default(),
    };
    walk.folder(Path::new(""))?;
    let listed = walk.listed;

    let name = folder
        .file_name()
        .ok_or("choose a folder with a name")?
        .to_string_lossy();
    let parent = folder.parent().ok_or("choose a folder with a name")?;
    std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    let staging = parent.join(format!(".{name}.saving-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&staging);
    let mut notes = Vec::new();
    let written = (|| {
        std::fs::create_dir(&staging).map_err(|e| format!("{}: {e}", staging.display()))?;
        let mut copied = 0;
        let mut files = 0;
        progress(0, listed.bytes);
        for (relative, kind) in &listed.entries {
            let from = source.join(relative);
            let to = staging.join(relative);
            let fail = |e: std::io::Error| format!("cannot copy {}: {e}", relative.display());
            match kind {
                Kind::Folder => std::fs::create_dir(&to).map_err(fail)?,
                Kind::File(size) => {
                    match std::fs::copy(&from, &to) {
                        Ok(_) => files += 1,
                        // Gone since it was listed: a temporary file.
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound && !from.exists() => {}
                        Err(e) => return Err(fail(e)),
                    }
                    copied += size;
                    progress(copied, listed.bytes);
                }
                Kind::Link => {
                    let aim = std::fs::read_link(&from).map_err(fail)?;
                    if let Err(error) = link(&aim, &to, &from) {
                        notes.push(format!(
                            "The link {} was not copied: {error}",
                            relative.display()
                        ));
                    }
                }
            }
        }
        for (relative, text) in &places {
            let to = staging.join(relative);
            let fail = |e: std::io::Error| format!("cannot write {}: {e}", relative.display());
            if let Some(dir) = to.parent() {
                std::fs::create_dir_all(dir).map_err(fail)?;
            }
            // The text replaces what is at the file's place: never written through a link,
            // nor refused by a copied file that cannot be written.
            match std::fs::symlink_metadata(&to) {
                Ok(meta) if !meta.is_dir() => std::fs::remove_file(&to).map_err(fail)?,
                Ok(_) => {}
                Err(_) => files += 1,
            }
            std::fs::write(&to, text).map_err(fail)?;
        }
        // `node_modules` holds only what the editor support wrote there; it is made again.
        if source.join("node_modules/breaktest/index.d.ts").is_file()
            && let Err(error) = bt_plan::editor_support::enable(&staging)
        {
            notes.push(format!(
                "Editor support was not set up in the new folder ({error}); Tools › Enable editor support does it."
            ));
        }
        // An empty folder at the place makes way; one that got files meanwhile stays.
        if std::fs::symlink_metadata(folder).is_ok() {
            for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
                if desktop_file(&entry.file_name().to_string_lossy()) {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
            std::fs::remove_dir(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        }
        std::fs::rename(&staging, folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        Ok::<_, String>(files)
    })();
    let files = match written {
        Ok(files) => files,
        Err(error) => {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(error);
        }
    };
    Ok(Saved {
        config: folder
            .join(plan.file_name().unwrap_or_default())
            .to_string_lossy()
            .into_owned(),
        files,
        bytes: listed.bytes,
        runs: listed.runs,
        runs_left_out: runs.map(|runs| runs.writing).unwrap_or_default(),
        notes,
    })
}

static NO_RUNS: bt_results::HeldRuns = bt_results::HeldRuns {
    saved: Vec::new(),
    writing: Vec::new(),
};

/// Saves the project of `plan` into `folder` (from [`save_as_target`]); the window hears the
/// bytes copied as `save-as-progress` events.
#[tauri::command]
pub async fn save_as(
    app: AppHandle,
    plan: String,
    folder: String,
    buffers: HashMap<String, String>,
    include_results: bool,
) -> Result<Saved, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut told = None::<std::time::Instant>;
        save(
            Path::new(&plan),
            Path::new(&folder),
            &buffers,
            include_results,
            &mut |copied, total| {
                let now = std::time::Instant::now();
                if copied < total && told.is_some_and(|at| now.duration_since(at).as_millis() < 100)
                {
                    return;
                }
                told = Some(now);
                let _ = app.emit(
                    "save-as-progress",
                    serde_json::json!({"copied": copied, "total": total}),
                );
            },
        )
    })
    .await
    .map_err(|e| format!("saving stopped: {e}"))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// A project with a flow, a data file, saved runs and what a copy leaves out.
    fn project(dir: &Path) -> PathBuf {
        let root = dir.join("shop");
        for folder in [
            "flows",
            "data",
            ".bt/chats",
            "node_modules/breaktest",
            "cache",
            "results/run-1/data",
            "results/run-2/data",
            "results/.bt-result-stage-x",
            "results/notes",
        ] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        for (file, text) in [
            ("breaktest.config.ts", "config on disk"),
            ("flows/main.ts", "flow on disk"),
            ("data/users.csv", "name\nann\n"),
            (".gitignore", "results/\n"),
            // The project's own TypeScript configuration: the editor support then keeps its
            // declarations in node_modules.
            ("tsconfig.json", r#"{"include":["flows"]}"#),
            (".bt/studio.json", "{}"),
            ("node_modules/breaktest/index.d.ts", "// types"),
            (
                "cache/CACHEDIR.TAG",
                "Signature: 8a477f597d28d172789f06886806bc55",
            ),
            ("cache/blob", "cached"),
            ("shop.btz.part", "half"),
            ("results/index.json", "[]"),
            ("results/.index.lock", ""),
            ("results/.edit.lock", ""),
            ("results/.publish-run-1.lock", ""),
            ("results/run-1/run.json", r#"{"id":"run-1"}"#),
            ("results/run-1/data/bundle.json", "{}"),
            ("results/run-1/data/writer.lock", ""),
            ("results/run-2/run.json", r#"{"id":"run-2"}"#),
            ("results/run-2/data/writer.lock", ""),
            ("results/.bt-result-stage-x/.bt-stage", ""),
            ("results/notes/readme.txt", "mine"),
        ] {
            fs::write(root.join(file), text).unwrap();
        }
        root
    }

    fn plan(root: &Path) -> PathBuf {
        root.join("breaktest.config.ts")
    }

    fn quiet() -> impl FnMut(u64, u64) {
        |_, _| {}
    }

    fn text(path: PathBuf) -> String {
        fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    }

    #[test]
    fn the_copy_has_the_unsaved_text_and_the_original_stays_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let root = project(dir.path());
        let out = dir.path().join("copy");
        let buffers = HashMap::from([
            (
                plan(&root).to_string_lossy().into_owned(),
                "config in the editor".to_owned(),
            ),
            (
                root.join("flows/new.ts").to_string_lossy().into_owned(),
                "a flow never saved".to_owned(),
            ),
        ]);
        let mut heard = Vec::new();
        let saved = save(&plan(&root), &out, &buffers, true, &mut |copied, total| {
            heard.push((copied, total))
        })
        .unwrap();
        assert_eq!(
            PathBuf::from(&saved.config),
            out.join("breaktest.config.ts")
        );
        assert_eq!(
            text(out.join("breaktest.config.ts")),
            "config in the editor"
        );
        assert_eq!(text(out.join("flows/new.ts")), "a flow never saved");
        assert_eq!(text(out.join("flows/main.ts")), "flow on disk");
        assert_eq!(text(out.join("data/users.csv")), "name\nann\n");
        assert_eq!(text(out.join(".gitignore")), "results/\n");
        // The saved runs, without the store's locks and staging; other files there too.
        assert_eq!(saved.runs, 2);
        assert!(saved.runs_left_out.is_empty());
        assert_eq!(
            text(out.join("results/run-1/run.json")),
            r#"{"id":"run-1"}"#
        );
        assert!(out.join("results/run-1/data/writer.lock").is_file());
        assert!(out.join("results/run-2/run.json").is_file());
        assert!(out.join("results/index.json").is_file());
        assert_eq!(text(out.join("results/notes/readme.txt")), "mine");
        for left_out in [
            "results/.index.lock",
            "results/.edit.lock",
            "results/.publish-run-1.lock",
            "results/.bt-result-stage-x",
            ".bt",
            "cache",
            "shop.btz.part",
        ] {
            assert!(!out.join(left_out).exists(), "{left_out}");
        }
        // The editor support is made again in the copy.
        assert!(out.join("node_modules/breaktest/index.d.ts").is_file());
        assert!(out.join("breaktest.d.ts").is_file());
        // The original: what was on disk, and no new file.
        assert_eq!(text(plan(&root)), "config on disk");
        assert!(!root.join("flows/new.ts").exists());
        assert!(!root.join("breaktest.d.ts").exists());
        // Nothing is left beside the copy, and the progress ends at the total.
        let beside: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(beside.len(), 2, "{beside:?}");
        let (copied, total) = *heard.last().unwrap();
        assert_eq!(copied, total);
        assert_eq!(heard[0], (0, total));
        assert_eq!(saved.bytes, total);
    }

    #[test]
    fn without_results_the_saved_runs_stay_behind() {
        let dir = tempfile::tempdir().unwrap();
        let root = project(dir.path());
        let out = dir.path().join("copy");
        let saved = save(&plan(&root), &out, &HashMap::new(), false, &mut quiet()).unwrap();
        assert_eq!(saved.runs, 0);
        assert!(!out.join("results/run-1").exists());
        assert!(!out.join("results/run-2").exists());
        assert!(!out.join("results/index.json").exists());
        assert_eq!(text(out.join("results/notes/readme.txt")), "mine");
        assert_eq!(text(out.join("breaktest.config.ts")), "config on disk");
        assert!(root.join("results/run-1/run.json").is_file());
    }

    #[test]
    fn a_run_the_engine_is_writing_is_left_out_and_named() {
        let dir = tempfile::tempdir().unwrap();
        let root = project(dir.path());
        let writer = fs::File::options()
            .write(true)
            .open(root.join("results/run-2/data/writer.lock"))
            .unwrap();
        writer.lock().unwrap();
        let out = dir.path().join("copy");
        let saved = save(&plan(&root), &out, &HashMap::new(), true, &mut quiet()).unwrap();
        assert_eq!(saved.runs, 1);
        assert_eq!(saved.runs_left_out, ["run-2"]);
        assert!(out.join("results/run-1/run.json").is_file());
        assert!(!out.join("results/run-2").exists());
    }

    #[test]
    fn the_project_is_saved_as_a_named_folder_in_the_chosen_location() {
        let dir = tempfile::tempdir().unwrap();
        let root = project(dir.path()).canonicalize().unwrap();
        let location = dir.path().join("backups");
        // The location need not exist yet; the name is taken as typed, without its edges.
        let fresh = location.join("shop v2");
        assert_eq!(target(&root, &location, "  shop v2 ").unwrap(), fresh);
        // An empty folder of that name is used, also with a file manager's file in it.
        fs::create_dir_all(&fresh).unwrap();
        fs::write(fresh.join(".DS_Store"), "").unwrap();
        assert_eq!(target(&root, &location, "shop v2").unwrap(), fresh);
        save(&plan(&root), &fresh, &HashMap::new(), false, &mut quiet()).unwrap();
        assert!(fresh.join("breaktest.config.ts").is_file());
        assert!(!fresh.join(".DS_Store").exists());
        // Now it holds a project: the same name is refused, another name beside it is free.
        let error = target(&root, &location, "shop v2").unwrap_err();
        assert!(error.contains("not empty"), "{error}");
        assert_eq!(
            target(&root, &location, "shop v3").unwrap(),
            location.join("shop v3")
        );
        // Saving into a folder that holds files is refused, and its files stay.
        fs::write(fresh.join("kept.txt"), "kept").unwrap();
        let error = save(&plan(&root), &fresh, &HashMap::new(), false, &mut quiet()).unwrap_err();
        assert!(error.contains("not empty"), "{error}");
        assert_eq!(text(fresh.join("kept.txt")), "kept");
    }

    #[test]
    fn a_name_is_one_folder_name_and_the_location_a_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = project(dir.path()).canonicalize().unwrap();
        for (name, says) in [
            ("", "Enter a name"),
            ("   ", "Enter a name"),
            ("..", "not a folder name"),
            ("a/b", "not a folder name"),
            ("a\\b", "not a folder name"),
            ("c:copy", "not a folder name"),
        ] {
            let error = target(&root, dir.path(), name).unwrap_err();
            assert!(error.contains(says), "{name:?}: {error}");
        }
        let error = target(&root, Path::new(""), "copy").unwrap_err();
        assert!(error.contains("Choose where"), "{error}");
        fs::write(dir.path().join("file.txt"), "").unwrap();
        let error = target(&root, &dir.path().join("file.txt"), "copy").unwrap_err();
        assert!(error.contains("is not a folder"), "{error}");
    }

    #[test]
    fn the_projects_own_folder_and_folders_inside_it_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let root = project(dir.path()).canonicalize().unwrap();
        for (location, name, says) in [
            (root.join("data"), "copy", "inside the project's own folder"),
            (root.join("copies"), "a", "inside the project's own folder"),
            (root.clone(), "copy", "inside the project's own folder"),
            // The project's own name, where the project is.
            (
                root.parent().unwrap().to_owned(),
                "shop",
                "the folder the project is in",
            ),
        ] {
            let error = target(&root, &location, name).unwrap_err();
            assert!(error.contains(says), "{}: {error}", location.display());
        }
        let error = save(
            &plan(&root),
            &root.join("copies/a"),
            &HashMap::new(),
            false,
            &mut quiet(),
        )
        .unwrap_err();
        assert!(error.contains("inside the project's own folder"), "{error}");
        assert!(!root.join("copies").exists());
    }

    #[test]
    fn a_copy_that_fails_leaves_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        let root = project(dir.path());
        let out = dir.path().join("copy");
        // Unsaved text of a file outside the project: refused before anything is written.
        let outside = HashMap::from([(
            dir.path()
                .join("elsewhere.ts")
                .to_string_lossy()
                .into_owned(),
            String::new(),
        )]);
        let error = save(&plan(&root), &out, &outside, false, &mut quiet()).unwrap_err();
        assert!(error.contains("not a file of the project"), "{error}");
        // Unsaved text where the copy has a folder: the write fails after the files were copied.
        let clash = HashMap::from([(
            root.join("flows").to_string_lossy().into_owned(),
            String::new(),
        )]);
        assert!(save(&plan(&root), &out, &clash, false, &mut quiet()).is_err());
        assert!(!out.exists());
        let beside: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(beside, ["shop"]);
    }

    #[test]
    fn a_plan_in_one_file_has_no_folder_to_save_as() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("plan.ts"), "").unwrap();
        let error = save(
            &dir.path().join("plan.ts"),
            &dir.path().join("copy"),
            &HashMap::new(),
            true,
            &mut quiet(),
        )
        .unwrap_err();
        assert!(error.contains("not a project folder"), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn links_are_copied_as_links_and_unsaved_text_is_not_written_through_one() {
        let dir = tempfile::tempdir().unwrap();
        let root = project(dir.path());
        let outside = dir.path().join("outside.csv");
        fs::write(&outside, "outside").unwrap();
        std::os::unix::fs::symlink(&outside, root.join("data/linked.csv")).unwrap();
        std::os::unix::fs::symlink("users.csv", root.join("data/alias.csv")).unwrap();
        let out = dir.path().join("copy");
        let buffers = HashMap::from([(
            root.join("data/linked.csv").to_string_lossy().into_owned(),
            "edited".to_owned(),
        )]);
        save(&plan(&root), &out, &buffers, false, &mut quiet()).unwrap();
        assert_eq!(
            fs::read_link(out.join("data/alias.csv")).unwrap(),
            Path::new("users.csv")
        );
        assert_eq!(text(out.join("data/alias.csv")), "name\nann\n");
        // The edited file is a file of the copy; what the link named is untouched.
        assert!(!out.join("data/linked.csv").is_symlink());
        assert_eq!(text(out.join("data/linked.csv")), "edited");
        assert_eq!(text(outside), "outside");
    }
}
