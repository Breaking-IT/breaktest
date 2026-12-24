//! Permission to use the controller's OpenSSH identity. No password, key or
//! token belongs here. The project may refer to a grant but cannot create it.
use super::{Result, project};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub(super) const PREFIX: &str = "controller-ssh:";
pub(super) fn binding(path: &Path, name: &str) -> Result<String> {
    use sha2::{Digest, Sha256};
    let root = project(path)
        .canonicalize()
        .map_err(|_| "Unknown project")?;
    Ok(hex::encode(Sha256::digest(format!(
        "{}\0{name}",
        root.display()
    ))))
}

fn location(path: &Path, name: &str) -> Result<PathBuf> {
    let id = binding(path, name)?;
    Ok(std::env::home_dir()
        .ok_or("Missing controller home directory")?
        .join(".bt")
        .join("monitoring-identities")
        .join(format!("{id}.json")))
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Approval {
    user: String,
    address: String,
    #[serde(default)]
    via: String,
    use_local_identity: bool,
}
fn approval(value: Value) -> Result<Approval> {
    let grant: Approval =
        serde_json::from_value(value).map_err(|_| "Expected only a local SSH identity")?;
    if !grant.use_local_identity
        || !matches!(grant.via.as_str(), "" | "controller")
        || grant.user.is_empty()
        || grant.address.is_empty()
    {
        return Err("Invalid local SSH approval");
    }
    Ok(grant)
}
pub(super) fn read(project: &Path, name: &str) -> Result<Value> {
    let file = location(project, name)?;
    let bytes=std::fs::read(file).map_err(|_|"Local SSH approval unavailable. Enter the SSH user in Connect and discover metrics again.")?;
    Ok(json!(approval(
        serde_json::from_slice(&bytes).map_err(|_| "Invalid local SSH approval")?
    )?))
}
pub(super) fn update(project: &Path, name: &str, value: Value) -> Result<()> {
    let file = location(project, name)?;
    if value.is_null() {
        return std::fs::remove_file(file).map_err(|_| "Cannot remove local SSH approval");
    }
    let grant = approval(value)?;
    let dir = file.parent().ok_or("Missing SSH approval directory")?;
    std::fs::create_dir_all(dir).map_err(|_| "Cannot create SSH approval directory")?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|_| "Cannot create SSH approval")?;
    serde_json::to_writer(&mut tmp, &grant).map_err(|_| "Cannot write SSH approval")?;
    tmp.persist(file).map_err(|_| "Cannot save SSH approval")?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_controller_metadata_and_project_scoped() {
        let mut v = json!({"user":"reader","address":"host","useLocalIdentity":true});
        assert!(approval(v.clone()).is_ok());
        v["via"] = json!("remote");
        assert!(approval(v.clone()).is_err());
        v["via"] = json!("");
        v["key"] = json!("unexpected");
        assert!(approval(v).is_err());
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let id = binding(a.path(), "reader").unwrap();
        assert_eq!(
            id,
            binding(&a.path().join("breaktest.config.ts"), "reader").unwrap()
        );
        assert_ne!(id, binding(b.path(), "reader").unwrap());
        assert_ne!(id, binding(a.path(), "other").unwrap());
    }
}
