//! Opening a packed project (`.btz`, made by File › Export pack or `bt pack`): unpacked into a
//! project folder to open (File › Open, a drop on the window, the command line), or added to
//! the open project (Import › Packed project). The archive is verified before anything is
//! written; `bt_plan::unpack` and `bt_import::btz` do the work, as `bt unpack` does.

use serde::Serialize;
use std::path::{Path, PathBuf};

/// Where an archive would be unpacked, and whether that folder holds files already.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnpackTarget {
    folder: String,
    in_use: bool,
}

/// The folder an archive unpacks into: by default a new folder named after it, next to it. A
/// chosen folder that is empty is the project folder itself; in one that holds files, the
/// project gets a folder of its own, named after the archive.
fn target(archive: &Path, chosen: Option<&Path>) -> Result<PathBuf, String> {
    let named = bt_plan::unpack::default_folder(archive);
    Ok(match chosen {
        None => named,
        Some(chosen) if !bt_plan::unpack::folder_in_use(chosen)? => chosen.to_owned(),
        Some(chosen) => chosen.join(named.file_name().ok_or("the archive has no name")?),
    })
}

#[tauri::command]
pub fn pack_unpack_target(path: String, chosen: Option<String>) -> Result<UnpackTarget, String> {
    let folder = target(Path::new(&path), chosen.as_deref().map(Path::new))?;
    Ok(UnpackTarget {
        in_use: bt_plan::unpack::folder_in_use(&folder)?,
        folder: folder.to_string_lossy().into_owned(),
    })
}

/// Unpacks the archive into `folder`; one that holds files only with `replace`. The project
/// gets the editor declarations a new project has.
#[tauri::command(async)]
pub fn pack_unpack(
    path: String,
    folder: String,
    replace: bool,
) -> Result<bt_plan::unpack::Unpacked, String> {
    let unpacked = bt_plan::unpack::unpack(Path::new(&path), Path::new(&folder), replace)?;
    // Without the declarations the editor marks every `breaktest` import; the project itself
    // is complete either way.
    let _ = bt_plan::editor_support::enable_for_plan(&unpacked.config);
    Ok(unpacked)
}

#[derive(Serialize)]
pub struct PackImported {
    /// The first module added, to show.
    path: PathBuf,
    notes: Vec<String>,
}

/// Adds the archive's modules, data files, tests and profiles to the project of `manifest`.
#[tauri::command(async)]
pub fn pack_import(path: String, manifest: String) -> Result<PackImported, String> {
    let imported = bt_import::btz::import_into(Path::new(&path), Path::new(&manifest))
        .map_err(|e| e.to_string())?;
    let mut notes = vec![format!(
        "Added to {}: test{} {}{}.",
        imported.folder,
        if imported.tests.len() == 1 { "" } else { "s" },
        if imported.tests.is_empty() {
            "none".to_owned()
        } else {
            imported.tests.join(", ")
        },
        if imported.profiles.is_empty() {
            String::new()
        } else {
            format!(
                "; profile{} {}",
                if imported.profiles.len() == 1 {
                    ""
                } else {
                    "s"
                },
                imported.profiles.join(", ")
            )
        }
    )];
    notes.extend(imported.notes);
    Ok(PackImported {
        path: imported.module,
        notes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// The archive of a starter project, as Export pack writes it (with a `.map` per module and
    /// the pack metadata).
    fn starter_pack(dir: &Path, name: &str, external: bool) -> PathBuf {
        let config = bt_codegen::starter::config("Packed").unwrap();
        let flow = "import { csv, flow } from \"breaktest\";\nconst users = csv(\"data/users.csv\");\nexport default flow({ name: \"Main\" }, async (vu) => {\n    const user = users.next(vu);\n    await vu.get(\"/\" + user.name, { name: \"Home\" });\n});\n";
        let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::from([
            ("breaktest.config.ts".into(), config.into_bytes()),
            ("breaktest.config.ts.map".into(), b"{}".to_vec()),
            ("flows/main.ts".into(), flow.as_bytes().to_vec()),
            ("flows/main.ts.map".into(), b"{}".to_vec()),
            (
                "breaktest.project.json".into(),
                br#"{"entryModule":"breaktest.config.ts"}"#.to_vec(),
            ),
        ]);
        if !external {
            files.insert("data/users.csv".into(), b"name\nann\n".to_vec());
        }
        let bytes = bt_plan::archive::write_with_external(
            "breaktest.resolved.json",
            b"{}",
            &files,
            "0.0.3",
            if external {
                vec!["data/users.csv".into()]
            } else {
                vec![]
            },
        )
        .unwrap();
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    /// Every diagnostic, as text: none expected, warnings included.
    fn assert_clean(loaded: &bt_plan::load::Loaded) {
        let all: Vec<String> = loaded.diagnostics.iter().map(ToString::to_string).collect();
        assert!(all.is_empty(), "{all:?}");
    }

    #[test]
    fn an_archive_unpacks_next_to_itself_into_a_project_that_checks() {
        let dir = tempfile::tempdir().unwrap();
        let archive = starter_pack(dir.path(), "shop.btz", false);
        let path = archive.to_string_lossy().into_owned();
        let free = pack_unpack_target(path.clone(), None).unwrap();
        assert_eq!(PathBuf::from(&free.folder), dir.path().join("shop"));
        assert!(!free.in_use);
        let unpacked = pack_unpack(path.clone(), free.folder.clone(), false).unwrap();
        assert!(unpacked.missing.is_empty());
        assert!(dir.path().join("shop/tsconfig.json").is_file());
        let (diagnostics, resolved) =
            bt_check::project(&unpacked.config, Default::default(), &Default::default());
        assert_clean(&diagnostics);
        assert!(resolved.unwrap().plan.unwrap().tests.contains_key("smoke"));
        // The folder is in use now: unpacking again asks first; a chosen folder that holds
        // files gets the project in a folder of its own.
        assert!(pack_unpack_target(path.clone(), None).unwrap().in_use);
        assert!(pack_unpack(path.clone(), free.folder.clone(), false).is_err());
        let nested = pack_unpack_target(path.clone(), Some(free.folder.clone())).unwrap();
        assert_eq!(PathBuf::from(&nested.folder), dir.path().join("shop/shop"));
        let empty = dir.path().join("empty");
        std::fs::create_dir(&empty).unwrap();
        let chosen = pack_unpack_target(path, Some(empty.to_string_lossy().into_owned())).unwrap();
        assert_eq!(PathBuf::from(chosen.folder), empty);
    }

    #[test]
    fn a_pack_without_its_data_says_which_files_to_copy() {
        let dir = tempfile::tempdir().unwrap();
        let archive = starter_pack(dir.path(), "shop.btz", true);
        let folder = dir.path().join("out").to_string_lossy().into_owned();
        let unpacked = pack_unpack(archive.to_string_lossy().into_owned(), folder, false).unwrap();
        assert_eq!(unpacked.missing, ["data/users.csv"]);
    }

    #[test]
    fn a_pack_imported_into_a_starter_project_resolves_with_both_projects_tests() {
        let dir = tempfile::tempdir().unwrap();
        let manifest = bt_codegen::starter::create(dir.path(), "open").unwrap();
        let archive = starter_pack(dir.path(), "shop.btz", false);
        let imported = pack_import(
            archive.to_string_lossy().into_owned(),
            manifest.to_string_lossy().into_owned(),
        )
        .unwrap();
        assert_eq!(imported.path, manifest.with_file_name("flows/shop/main.ts"));
        assert!(
            imported.notes[0].contains("shop-smoke") && imported.notes[0].contains("shop-local"),
            "{:?}",
            imported.notes
        );
        let (diagnostics, resolved) =
            bt_check::project(&manifest, Default::default(), &Default::default());
        assert_clean(&diagnostics);
        let plan = resolved.unwrap().plan.unwrap();
        assert!(plan.tests.contains_key("smoke") && plan.tests.contains_key("shop-smoke"));
        assert_eq!(
            plan.tests["shop-smoke"].profile.as_deref(),
            Some("shop-local")
        );
        assert_eq!(plan.flows.len(), 2);
    }
}
