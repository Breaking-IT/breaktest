//! File output shared by Studio and the CLI.
use std::{fs, io::Write, path::Path};

fn parent(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

/// Avoid replacing the results index or files belonging to a saved run. Resolve
/// parent symlinks before checking, since file dialogs can open inside a project.
pub fn check_destination(root: &Path, path: &Path) -> Result<(), String> {
    let dir = parent(path);
    fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let dir = dir.canonicalize().map_err(|e| e.to_string())?;
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    if (dir == root
        && path
            .file_name()
            .is_some_and(|s| s.eq_ignore_ascii_case("index.json")))
        || dir
            .ancestors()
            .any(|d| d.join("run.json").is_file() && d.parent() == Some(&root))
    {
        return Err("Choose a destination outside the saved run and its catalog".into());
    }
    Ok(())
}

/// Publish only a complete file, even when replacing an older report.
pub fn write_file(path: &Path, content: &str) -> Result<(), String> {
    fn save(path: &Path, content: &str) -> std::io::Result<()> {
        fs::create_dir_all(parent(path))?;
        let mut file = tempfile::NamedTempFile::new_in(parent(path))?;
        file.write_all(content.as_bytes())?;
        file.as_file().sync_all()?;
        file.persist(path)?;
        Ok(())
    }
    save(path, content).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn protects_run_and_catalog_but_allows_sibling_reports() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let meta = root.join("bt-id/run.json");
        write_file(&meta, "{}").unwrap();
        assert!(check_destination(root, &meta).is_err());
        assert!(check_destination(root, &root.join("bt-id/data/bundle.json")).is_err());
        assert!(check_destination(root, &root.join("index.json")).is_err());
        let file = root.join("reports/summary.json");
        check_destination(root, &file).unwrap();
        write_file(&file, "one").unwrap();
        write_file(&file, "two").unwrap();
        assert_eq!(fs::read_to_string(file).unwrap(), "two");
    }
}
