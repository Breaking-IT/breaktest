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
    for (name, content) in [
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
        ("vars.d.ts", vars.as_str()),
        ("tsconfig.json", CONFIG),
    ] {
        let path = dir.join(name);
        let custom_config = install(&path, content).map_err(io(&path))?;
        if custom_config {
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
            install(&entry, references).map_err(io(&entry))?;
        }
    }
    Ok("Editor support enabled.".into())
}

/// Returns true when the project supplies its own TypeScript configuration.
fn install(path: &Path, content: &str) -> std::io::Result<bool> {
    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
    let replace = match fs::symlink_metadata(path) {
        Ok(info) if !info.is_file() => {
            return Err(std::io::Error::other("expected a regular file"));
        }
        Ok(_) => {
            let existing = fs::read_to_string(path)?;
            if existing == content {
                return Ok(false);
            }
            if name == "tsconfig.json" {
                return Ok(serde_json::from_str::<serde_json::Value>(&existing).ok()
                    != serde_json::from_str(CONFIG).ok());
            }
            if name != "vars.d.ts" || !existing.starts_with(VARS_MARKER) {
                return Err(std::io::Error::other(
                    "existing declaration differs; kept the original",
                ));
            }
            true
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
        return install(path, content);
    }
    Ok(false)
}
