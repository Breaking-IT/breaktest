//! Per-user Studio recorder preferences.
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecorderSettings {
    ca_dir: String,
    ca_days: u16,
}

impl RecorderSettings {
    fn validate(&self) -> Result<(), String> {
        if !(1..=365).contains(&self.ca_days) {
            return Err("Choose a certificate lifetime between 1 and 365 days".into());
        }
        if !self.ca_dir.is_empty() && !Path::new(&self.ca_dir).is_absolute() {
            return Err("Choose an absolute certificate folder".into());
        }
        Ok(())
    }
}

fn path() -> Result<PathBuf, String> {
    std::env::home_dir()
        .map(|home| home.join(".bt").join("recorder-settings.json"))
        .ok_or_else(|| "Cannot locate the user home directory".into())
}

fn write(path: &Path, settings: &RecorderSettings, replace: bool) -> Result<(), String> {
    settings.validate()?;
    let dir = path.parent().expect("preferences have a parent directory");
    let save = || -> io::Result<()> {
        fs::create_dir_all(dir)?;
        let mut temp = NamedTempFile::new_in(dir)?;
        serde_json::to_writer_pretty(temp.as_file_mut(), settings)?;
        temp.as_file().sync_all()?;
        if replace {
            temp.persist(path)?;
        } else if let Err(error) = temp.persist_noclobber(path) {
            if error.error.kind() != io::ErrorKind::AlreadyExists {
                return Err(error.error);
            }
        }
        Ok(())
    };
    save().map_err(|e| format!("Cannot save {}: {e}", path.display()))
}

fn load(path: &Path, initial: RecorderSettings) -> Result<RecorderSettings, String> {
    let data = match fs::read(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            write(path, &initial, false)?;
            fs::read(path)
        }
        result => result,
    }
    .map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let settings: RecorderSettings =
        serde_json::from_slice(&data).map_err(|e| format!("Invalid {}: {e}", path.display()))?;
    settings
        .validate()
        .map_err(|e| format!("Invalid {}: {e}", path.display()))?;
    Ok(settings)
}

#[tauri::command]
pub fn recorder_settings_load(initial: RecorderSettings) -> Result<RecorderSettings, String> {
    load(&path()?, initial)
}

#[tauri::command]
pub fn recorder_settings_save(settings: RecorderSettings) -> Result<(), String> {
    write(&path()?, &settings, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrates_once_and_preserves_existing_settings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".bt/recorder-settings.json");
        let settings = |days| RecorderSettings {
            ca_days: days,
            ca_dir: String::new(),
        };
        assert_eq!(load(&path, settings(4)).unwrap().ca_days, 4);
        write(&path, &settings(6), true).unwrap();
        assert!(write(&path, &settings(0), true).is_err());
        assert_eq!(load(&path, settings(1)).unwrap().ca_days, 6);
        fs::write(&path, "invalid").unwrap();
        assert!(load(&path, settings(1)).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "invalid");
    }
}
