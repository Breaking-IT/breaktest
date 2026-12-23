//! External TypeScript editor support for a BreakTest project.
use crate::Error;
use crate::typescript::{VARS_MARKER, vars_declaration_of};
use std::{
    fs,
    io::{ErrorKind, Write},
    path::Path,
};
use tempfile::NamedTempFile;

const CONFIG: &str = r#"{
  "compilerOptions": {
    "target": "ES2022",
    "module": "ESNext",
    "moduleResolution": "Bundler",
    "strict": true,
    "noEmit": true,
    "paths": { "breaktest": ["./breaktest.d.ts"] }
  },
  "include": ["**/*.ts"],
  "exclude": ["node_modules"]
}
"#;

const DECLARATIONS: &[(&str, &str)] = &[
    (
        "breaktest.d.ts",
        include_str!("../../../packages/breaktest/index.d.ts"),
    ),
    (
        "native.d.ts",
        include_str!("../../../packages/breaktest/native.d.ts"),
    ),
    // The types of browser flows, which `breaktest.d.ts` references.
    (
        "playwright.d.ts",
        include_str!("../../../packages/breaktest/playwright.d.ts"),
    ),
    // Playwright's `expect`, which `breaktest.d.ts` references too.
    (
        "expect.d.ts",
        include_str!("../../../packages/breaktest/expect.d.ts"),
    ),
];

// Only replace complete, known copies of files shipped by Breaktest. Older
// projects have no version marker. A generated header alone can survive edits.
fn bundled(name: &str, content: &str) -> bool {
    let digest = crate::archive::sha256(content.replace("\r\n", "\n").as_bytes());
    include_str!("editor_versions.txt")
        .lines()
        .any(|line| line.split_once(' ') == Some((name, digest.as_str())))
}

/// A managed breaktest.d.ts references all three other declarations. Older
/// projects may lack some of them. Opening a project never creates a tsconfig.
pub fn refresh(dir: &Path) -> Result<String, Error> {
    let mut updated = Vec::new();
    let mut mode = Mode::Existing;
    for &(name, content) in DECLARATIONS {
        let path = dir.join(name);
        let outcome = install(&path, content, mode).map_err(|source| Error::Io { path, source })?;
        if name == "breaktest.d.ts" && matches!(outcome, Outcome::Written | Outcome::Unchanged) {
            mode = Mode::Dependency;
        }
        if matches!(outcome, Outcome::Written) {
            updated.push(name);
        }
    }
    Ok(if updated.is_empty() {
        String::new()
    } else {
        format!("Updated editor support: {}", updated.join(", "))
    })
}

pub fn enable_for_plan(plan: &Path) -> Result<String, Error> {
    enable(
        plan.parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new(".")),
    )
}

pub fn enable(dir: &Path) -> Result<String, Error> {
    let io = |path: &Path| {
        let path = path.to_owned();
        move |source| Error::Io { path, source }
    };
    fs::create_dir_all(dir).map_err(io(dir))?;
    let vars = vars_declaration_of(dir);
    let mut kept = Vec::new();
    for (name, content) in DECLARATIONS
        .iter()
        .copied()
        .chain([("vars.d.ts", vars.as_str()), ("tsconfig.json", CONFIG)])
    {
        let path = dir.join(name);
        let outcome = install(&path, content, Mode::Enable).map_err(io(&path))?;
        if matches!(outcome, Outcome::Kept) {
            kept.push(name);
        }
        if matches!(outcome, Outcome::CustomConfig) {
            // A custom include/files list can omit the root declarations. Let the
            // import itself pull them in through normal TypeScript module resolution.
            let mut package = dir.to_path_buf();
            for segment in ["node_modules", "breaktest"] {
                package.push(segment);
                match fs::create_dir(&package) {
                    Ok(()) => (),
                    Err(e)
                        if e.kind() == ErrorKind::AlreadyExists
                            && package.symlink_metadata().is_ok_and(|m| m.is_dir()) => {}
                    Err(e) => return Err(io(&package)(e)),
                }
            }
            let entry = package.join("index.d.ts");
            let references = "/// <reference path=\"../../breaktest.d.ts\" />\n/// <reference path=\"../../vars.d.ts\" />\n";
            if matches!(
                install(&entry, references, Mode::Enable).map_err(io(&entry))?,
                Outcome::Kept
            ) {
                kept.push("node_modules/breaktest/index.d.ts");
            }
        }
    }
    Ok(if kept.is_empty() {
        "Editor support enabled.".into()
    } else {
        format!(
            "Editor support enabled. Kept custom declarations: {}",
            kept.join(", ")
        )
    })
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Existing,
    Dependency,
    Enable,
}

enum Outcome {
    Written,
    Unchanged,
    Kept,
    CustomConfig,
}

fn install(path: &Path, content: &str, mode: Mode) -> std::io::Result<Outcome> {
    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
    let replace = match fs::symlink_metadata(path) {
        Ok(info) if mode != Mode::Enable && (!info.is_file() || info.len() > 8 * 1024 * 1024) => {
            return Ok(Outcome::Kept);
        }
        Ok(info) if !info.is_file() => {
            return Err(std::io::Error::other("expected a regular file"));
        }
        Ok(_) => {
            let existing = fs::read_to_string(path)?;
            if existing == content {
                return Ok(Outcome::Unchanged);
            }
            if name == "tsconfig.json" {
                return Ok(
                    if serde_json::from_str::<serde_json::Value>(&existing).ok()
                        != serde_json::from_str(CONFIG).ok()
                    {
                        Outcome::CustomConfig
                    } else {
                        Outcome::Unchanged
                    },
                );
            }
            if !(name == "vars.d.ts" && existing.starts_with(VARS_MARKER)
                || bundled(name, &existing))
            {
                return Ok(Outcome::Kept);
            }
            true
        }
        Err(e) if e.kind() == ErrorKind::NotFound && mode == Mode::Existing => {
            return Ok(Outcome::Kept);
        }
        Err(e) if e.kind() == ErrorKind::NotFound => false,
        Err(e) => return Err(e),
    };
    let mut temp = NamedTempFile::new_in(path.parent().unwrap())?;
    temp.write_all(content.as_bytes())?;
    if replace {
        temp.persist(path)?;
    } else if let Err(error) = temp.persist_noclobber(path) {
        if error.error.kind() != ErrorKind::AlreadyExists {
            return Err(error.error);
        }
        return install(path, content, mode);
    }
    Ok(Outcome::Written)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_declarations_are_recognized_by_future_upgrades() {
        for &(name, content) in DECLARATIONS {
            let hash = crate::archive::sha256(content.replace("\r\n", "\n").as_bytes());
            assert!(
                bundled(name, content),
                "Append this line to editor_versions.txt for future upgrades: {name} {hash}"
            );
        }
    }

    #[test]
    fn opening_a_managed_project_fills_missing_references_once() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("breaktest.d.ts"),
            include_str!("../../../packages/breaktest/index.d.ts"),
        )
        .unwrap();
        assert!(refresh(dir.path()).unwrap().contains("playwright.d.ts"));
        assert!(dir.path().join("expect.d.ts").exists());
        assert!(!dir.path().join("tsconfig.json").exists());
        assert!(refresh(dir.path()).unwrap().is_empty());
    }

    #[test]
    fn refresh_only_upgrades_unmodified_declarations() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("native.d.ts");
        assert!(refresh(dir.path()).unwrap().is_empty());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
        let native = include_str!("../../../packages/breaktest/native.d.ts");
        fs::write(&path, native.replace('\n', "\r\n")).unwrap();
        install(&path, "future release", Mode::Existing).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "future release");
        let custom = format!("{native}\n// local changes");
        fs::write(&path, &custom).unwrap();
        assert!(refresh(dir.path()).unwrap().is_empty());
        assert!(
            enable(dir.path())
                .unwrap()
                .contains("Kept custom declarations: native.d.ts")
        );
        assert_eq!(fs::read_to_string(path).unwrap(), custom);
        assert!(dir.path().join("playwright.d.ts").exists());
    }
}
