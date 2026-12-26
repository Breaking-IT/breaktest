//! Optional Studio projection beside the Enterprise bundle. The bundle and local
//! run metadata identify the input, including when a directory is re-imported.
use super::{Result, dashboard};
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
};

const NAME: &str = "studio-dashboard-v1.zst";
const MAX_CACHED_SIZE: u64 = 64 * 1024 * 1024;

fn input_digest(dir: &Path) -> Option<[u8; 32]> {
    let bundle = [dir.join("data/bundle.json"), dir.join("bundle.json")]
        .into_iter()
        .find(|path| path.is_file())?;
    let mut hash = Sha256::new();
    hash.update(b"studio-dashboard-projection-8");
    for path in [bundle, dir.join("run.json")] {
        if path.is_symlink() {
            return None;
        }
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(_) => return None,
        };
        hash.update((bytes.len() as u64).to_le_bytes());
        hash.update(&bytes);
    }
    Some(hash.finalize().into())
}

fn cached(path: &Path, digest: &[u8; 32]) -> Option<Box<RawValue>> {
    if !fs::symlink_metadata(path).ok()?.is_file() {
        return None;
    }
    let mut file = fs::File::open(path).ok()?;
    let mut stored = [0; 32];
    file.read_exact(&mut stored).ok()?;
    if stored != *digest {
        return None;
    }
    let mut json = String::new();
    zstd::Decoder::new(file)
        .ok()?
        .take(MAX_CACHED_SIZE + 1)
        .read_to_string(&mut json)
        .ok()?;
    if json.len() as u64 > MAX_CACHED_SIZE {
        return None;
    }
    RawValue::from_string(json).ok()
}

fn store(path: &Path, digest: &[u8; 32], json: &[u8]) -> std::io::Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    file.write_all(digest)?;
    let mut encoder = zstd::Encoder::new(&mut file, 1)?;
    encoder.include_checksum(true)?;
    encoder.write_all(json)?;
    encoder.finish()?;
    file.persist(path)?;
    Ok(())
}

pub(super) fn get(root: &Path, id: &str) -> Result<Box<RawValue>> {
    let dir = root.join(id);
    // A flat imported directory is the Enterprise bundle itself. Keep derived
    // files in the catalog directory so exporting that bundle stays lossless.
    let path = if dir.join("bundle.json").is_file() {
        root.join(format!(".{id}-{NAME}"))
    } else {
        dir.join(NAME)
    };
    let digest = input_digest(&dir);
    if let Some(value) = digest.as_ref().and_then(|d| cached(&path, d)) {
        return Ok(value);
    }
    let result = dashboard::load(root, id, None, true)?;
    let value = serde_json::value::to_raw_value(&result).map_err(|e| e.to_string())?;
    if let Some(digest) = digest
        && value.get().len() as u64 <= MAX_CACHED_SIZE
    {
        let _ = store(&path, &digest, value.get().as_bytes());
    }
    Ok(value)
}

pub(super) fn remove_external(root: &Path, id: &str) -> Result<()> {
    match fs::remove_file(root.join(format!(".{id}-{NAME}"))) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

#[test]
fn rejects_cached_projection_without_run_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let mut previous = Sha256::new();
    previous.update(b"studio-dashboard-projection-7");
    for name in ["bundle.json", "run.json"] {
        fs::write(dir.path().join(name), b"{}").unwrap();
        previous.update(2u64.to_le_bytes());
        previous.update(b"{}");
    }
    let path = dir.path().join(NAME);
    let digest = previous.finalize().into();
    store(&path, &digest, b"{}").unwrap();
    assert!(cached(&path, &digest).is_some());
    assert!(cached(&path, &input_digest(dir.path()).unwrap()).is_none());
}
