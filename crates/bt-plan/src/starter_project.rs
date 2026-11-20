//! Scaffolding for Studio's New Project command.
use std::{
    fs::{self, OpenOptions},
    io::{self, ErrorKind, Write},
    path::{Path, PathBuf},
};

pub fn create(parent: &Path, name: &str) -> Result<PathBuf, String> {
    let name = name.trim();
    if name.is_empty()
        || name.ends_with('.')
        || name
            .chars()
            .any(|c| c.is_control() || "/\\:<>|\"?*".contains(c))
    {
        return Err("Enter a project name that can be used as a folder name.".into());
    }
    let folder = parent.join(name);
    fs::create_dir(&folder).map_err(|error| {
        if error.kind() == ErrorKind::AlreadyExists {
            format!(
                "{} already exists. Choose a different name or location.",
                folder.display()
            )
        } else {
            format!("Cannot create {}: {error}", folder.display())
        }
    })?;

    let template: serde_json::Value = serde_json::from_str(include_str!(
        "../../../packages/breaktest/templates/starter.json"
    ))
    .expect("starter project");
    let config = template["config"].as_str().unwrap().replacen(
        "__NAME__",
        &serde_json::Value::from(name).to_string(),
        1,
    );
    let manifest = folder.join("breaktest.config.ts");
    let flows = folder.join("flows");
    let main = flows.join("main.ts");
    let result = fs::create_dir(&flows).and_then(|()| {
        let result = write_new(&main, template["flow"].as_str().unwrap()).and_then(|()| {
            write_new(&manifest, &config).inspect_err(|_| {
                let _ = fs::remove_file(&main);
            })
        });
        if result.is_err() {
            let _ = fs::remove_dir(&flows);
        }
        result
    });
    if let Err(error) = result {
        let _ = fs::remove_dir(&folder);
        return Err(format!(
            "Cannot create project in {}: {error}",
            folder.display()
        ));
    }
    Ok(manifest)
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

        fs::write(&path, "existing project").unwrap();
        assert!(
            create(parent.path(), "BenchMart Shop")
                .unwrap_err()
                .contains("already exists")
        );
        assert_eq!(fs::read_to_string(path).unwrap(), "existing project");
        assert!(create(parent.path(), "../elsewhere").is_err());
    }
}
