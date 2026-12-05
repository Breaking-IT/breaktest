//! The starter project of Studio's New Project command and `bt init`:
//! `breaktest.config.ts` with one profile and a smoke test, and the example flow
//! `flows/main.ts`. The template is
//! `packages/breaktest/templates/starter.json`, which Studio's frontend reads too.
//!
//! An import into a project that still holds the untouched starter replaces the example:
//! [`untouched`] tells such a project, [`without_example`] takes the example out of its
//! configuration.

use crate::Error;
use crate::config::{Config, Edits};
use std::{
    fs::{self, OpenOptions},
    io::{self, ErrorKind, Write},
    path::{Path, PathBuf},
    sync::OnceLock,
};

/// The example flow's file in a starter project.
pub const FLOW_FILE: &str = "flows/main.ts";
/// What the configuration imports the example flow from.
const FLOW_MODULE: &str = "./flows/main";
/// The example's test.
const TEST: &str = "smoke";
/// Where the template writes the project's name, as a string literal.
const NAME: &str = "__NAME__";

struct Template {
    config: String,
    flow: String,
    agents: String,
}

fn template() -> Result<&'static Template, String> {
    static TEMPLATE: OnceLock<Result<Template, String>> = OnceLock::new();
    TEMPLATE
        .get_or_init(|| {
            let json: serde_json::Value = serde_json::from_str(include_str!(
                "../../../packages/breaktest/templates/starter.json"
            ))
            .map_err(|e| format!("the starter template does not read: {e}"))?;
            let text = |key: &str| {
                json[key]
                    .as_str()
                    .map(str::to_owned)
                    .ok_or(format!("the starter template has no `{key}`"))
            };
            let config = text("config")?;
            if !config.contains(NAME) {
                return Err(format!("the starter configuration has no {NAME}"));
            }
            Ok(Template {
                config,
                flow: text("flow")?,
                agents: text("agents")?,
            })
        })
        .as_ref()
        .map_err(Clone::clone)
}

/// The starter's `breaktest.config.ts` for a project named `name`.
pub fn config(name: &str) -> Result<String, Error> {
    Ok(template()?
        .config
        .replacen(NAME, &bt_plan::ts_syntax::quote(name), 1))
}

/// The starter's example flow, `flows/main.ts`.
pub fn flow() -> Result<&'static str, Error> {
    Ok(&template()?.flow)
}

/// Creates the starter project `name` in a new folder of `parent`; returns its configuration.
pub fn create(parent: &Path, name: &str) -> Result<PathBuf, Error> {
    let name = name.trim();
    if name.is_empty()
        || name.ends_with('.')
        || name
            .chars()
            .any(|c| c.is_control() || "/\\:<>|\"?*".contains(c))
    {
        return Err("Enter a project name that can be used as a folder name.".into());
    }
    // Read the template before anything is made on disk.
    template()?;
    let folder = parent.join(name);
    fs::create_dir(&folder).map_err(|source| {
        if source.kind() == ErrorKind::AlreadyExists {
            Error::AlreadyExists {
                path: folder.clone(),
            }
        } else {
            Error::Io {
                action: "Cannot create",
                path: folder.clone(),
                source,
            }
        }
    })?;
    write_into(&folder, name).inspect_err(|_| {
        let _ = fs::remove_dir(&folder);
    })
}

/// Writes the starter project `name` into `folder`, which may already hold other files (a
/// repository, an editor's settings); returns its configuration. The folder is made when it
/// is not there. A folder that already has a `breaktest.config.ts` or a `flows/main.ts` is
/// left as it is.
pub fn init(folder: &Path, name: &str) -> Result<PathBuf, Error> {
    let name = name.trim();
    if name.is_empty() || name.chars().any(char::is_control) {
        return Err("Enter a project name.".into());
    }
    template()?;
    let manifest = folder.join(bt_plan::typescript::MANIFEST);
    if fs::symlink_metadata(&manifest).is_ok() {
        return Err(Error::Invalid(format!(
            "{} already holds a project ({}).",
            folder.display(),
            bt_plan::typescript::MANIFEST
        )));
    }
    fs::create_dir_all(folder).map_err(|source| Error::Io {
        action: "Cannot create",
        path: folder.to_owned(),
        source,
    })?;
    write_into(folder, name)
}

/// The starter's configuration and example flow written into the existing `folder`; on a
/// failure, what was written here is taken out again.
fn write_into(folder: &Path, name: &str) -> Result<PathBuf, Error> {
    let config = config(name)?;
    let flow = flow()?;
    let agents = &template()?.agents;
    let manifest = folder.join(bt_plan::typescript::MANIFEST);
    let flows = folder.join("flows");
    let main = folder.join(FLOW_FILE);
    let failed = |path: &Path, source: io::Error| {
        if source.kind() == ErrorKind::AlreadyExists {
            Error::AlreadyExists {
                path: path.to_owned(),
            }
        } else {
            Error::Io {
                action: "Cannot create project in",
                path: folder.to_owned(),
                source,
            }
        }
    };
    let made_flows = match fs::create_dir(&flows) {
        Ok(()) => true,
        Err(e)
            if e.kind() == ErrorKind::AlreadyExists
                && flows.symlink_metadata().is_ok_and(|meta| meta.is_dir()) =>
        {
            false
        }
        Err(source) => return Err(failed(&flows, source)),
    };
    let result = (|| {
        write_new(&main, flow).map_err(|source| failed(&main, source))?;
        write_new(&manifest, &config)
            .map_err(|source| failed(&manifest, source))
            .inspect_err(|_| {
                let _ = fs::remove_file(&main);
            })?;
        let notes = folder.join("AGENTS.md");
        match write_new(&notes, agents) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == ErrorKind::AlreadyExists && notes.is_file() => Ok(()),
            Err(source) => {
                let _ = fs::remove_file(&manifest);
                let _ = fs::remove_file(&main);
                Err(failed(&notes, source))
            }
        }
    })();
    if result.is_err() && made_flows {
        let _ = fs::remove_dir(&flows);
    }
    result.map(|()| manifest)
}

fn write_new(path: &Path, text: &str) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    let result = file.write_all(text.as_bytes());
    drop(file);
    if result.is_err() {
        let _ = fs::remove_file(path);
    }
    result
}

/// Whether the project in `root`, whose configuration is `config`, is the starter as it was
/// created: the configuration for some name, and the example flow, both unchanged.
pub fn untouched(root: &Path, config: &str) -> bool {
    let Ok(template) = template() else {
        return false;
    };
    let Some((prefix, suffix)) = template.config.split_once(NAME) else {
        return false;
    };
    let named = config
        .strip_prefix(prefix)
        .and_then(|rest| rest.strip_suffix(suffix))
        .is_some_and(|quoted| serde_json::from_str::<String>(quoted).is_ok());
    named && fs::read_to_string(root.join(FLOW_FILE)).ok().as_deref() == Some(&template.flow)
}

/// The starter configuration `config` without its example: no import of the example flow, no
/// smoke test, and no address in the default profile, which a recording brings its own of.
pub fn without_example(config: &str) -> Result<String, Error> {
    let read = Config::read(config)?;
    let missing = |what: &str| format!("the starter configuration has no {what}");
    let mut edits = Edits::default();
    edits.remove(
        read.remove_import(config, FLOW_MODULE)
            .ok_or_else(|| missing("import of the example flow"))?,
    );
    let tests = read.tests.as_ref().map_err(Clone::clone)?;
    edits.remove(
        tests
            .remove(config, TEST)
            .ok_or_else(|| missing("smoke test"))?,
    );
    let profile = &read.profile.as_ref().map_err(Clone::clone)?.object;
    if let Some(http) = profile.remove(config, "http") {
        edits.remove(http);
    }
    edits.apply(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_a_named_project_in_a_new_child_folder() {
        let parent = tempfile::tempdir().unwrap();
        let path = create(parent.path(), " BenchMart Shop ").unwrap();
        assert_eq!(
            path,
            parent.path().join("BenchMart Shop/breaktest.config.ts")
        );
        assert!(
            fs::read_to_string(&path)
                .unwrap()
                .contains("name: \"BenchMart Shop\"")
        );
        assert!(path.with_file_name("flows").join("main.ts").is_file());
        assert!(untouched(
            path.parent().unwrap(),
            &fs::read_to_string(&path).unwrap()
        ));

        fs::write(&path, "existing project").unwrap();
        assert!(!untouched(path.parent().unwrap(), "existing project"));
        let error = create(parent.path(), "BenchMart Shop").unwrap_err();
        assert!(matches!(error, Error::AlreadyExists { .. }), "{error}");
        assert!(error.to_string().contains("already exists"), "{error}");
        assert_eq!(fs::read_to_string(path).unwrap(), "existing project");
        assert!(create(parent.path(), "../elsewhere").is_err());
    }

    #[test]
    fn init_writes_the_starter_beside_existing_files_and_never_over_a_project() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("repo");
        fs::create_dir_all(folder.join("flows")).unwrap();
        fs::write(folder.join("AGENTS.md"), "team conventions").unwrap();
        fs::write(folder.join("README.md"), "mine").unwrap();
        fs::write(folder.join("flows/other.ts"), "mine").unwrap();

        let path = init(&folder, "Shop").unwrap();
        assert_eq!(path, folder.join("breaktest.config.ts"));
        assert_eq!(
            fs::read_to_string(folder.join("AGENTS.md")).unwrap(),
            "team conventions"
        );
        assert!(untouched(&folder, &fs::read_to_string(&path).unwrap()));
        assert_eq!(
            fs::read_to_string(folder.join("README.md")).unwrap(),
            "mine"
        );
        assert_eq!(
            fs::read_to_string(folder.join("flows/other.ts")).unwrap(),
            "mine"
        );

        fs::write(&path, "existing project").unwrap();
        let error = init(&folder, "Shop").unwrap_err();
        assert!(
            error.to_string().contains("already holds a project"),
            "{error}"
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), "existing project");

        // A folder with an example flow of its own keeps it, and gets no configuration.
        let other = dir.path().join("other");
        fs::create_dir_all(other.join("flows")).unwrap();
        fs::write(other.join(FLOW_FILE), "mine").unwrap();
        let error = init(&other, "Shop").unwrap_err();
        assert!(matches!(error, Error::AlreadyExists { .. }), "{error}");
        assert_eq!(fs::read_to_string(other.join(FLOW_FILE)).unwrap(), "mine");
        assert!(!other.join("breaktest.config.ts").exists());

        // A folder that is not there yet is made.
        let fresh = dir.path().join("a/b");
        init(&fresh, "Fresh").unwrap();
        assert!(fresh.join(FLOW_FILE).is_file());
        assert_eq!(
            fs::read_to_string(fresh.join("AGENTS.md")).unwrap(),
            template().unwrap().agents
        );
    }

    #[test]
    fn the_example_comes_out_of_the_starter_configuration() {
        let text = without_example(&config("Shop").unwrap()).unwrap();
        let read = Config::read(&text).unwrap();
        assert!(
            read.imports.iter().all(|i| i.source != FLOW_MODULE),
            "{text}"
        );
        assert!(read.tests.unwrap().members.is_empty(), "{text}");
        let profile = read.profile.unwrap();
        assert_eq!(profile.name, "local");
        assert!(profile.object.value("http").is_none(), "{text}");
        assert!(profile.object.value("headers").is_some(), "{text}");
        assert!(text.contains("    tests: {\n    },\n"), "{text}");
        assert!(without_example("export default defineProject({ tests: {} });").is_err());
    }
}
