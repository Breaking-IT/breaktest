//! Immutable handoff marker. Data files and computed aggregates are already final.
use super::*;
const MARKER: &str = "bundle.json";
fn plain_file(root: &Path, name: &str) -> Result<PathBuf> {
    if name.is_empty() || !matches!(Path::new(name).components().collect::<Vec<_>>().as_slice(), [std::path::Component::Normal(_)]) || name == "." || name == ".." {
        return Err("400 invalid bundle file".into());
    }
    let path = root.join(name);
    let meta = fs::symlink_metadata(&path).map_err(|_| "409 incomplete bundle")?;
    if !meta.is_file() || meta.file_type().is_symlink() {
        return Err("409 invalid bundle file".into());
    }
    Ok(path)
}
pub(super) fn locate(root: &Path) -> Option<PathBuf> {
    if fs::symlink_metadata(root).ok()?.file_type().is_symlink() {
        return None;
    }
    for p in [root.to_path_buf(), root.join("data")] {
        if fs::symlink_metadata(&p).is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink())
            && p.join(MARKER).is_file()
        {
            return Some(p);
        }
    }
    None
}
pub(super) fn inspect(root: &Path, id: &str) -> Result<Value> {
    let path = plain_file(root, MARKER)?;
    let marker: Value = serde_json::from_slice(&fs::read(path).map_err(|_| "409 marker")?)
        .map_err(|_| "409 invalid marker")?;
    let v3=marker["format"]=="breaktest-run-bundle-v3";
    let v2=marker["format"]=="breaktest-run-bundle-v2" || v3;
    if (!v2 && marker["format"]!="breaktest-run-bundle-v1") || (v2 && marker["storage_format_version"]!=if v3 {3}else{2}) {
        return Err("409 unsupported bundle storage format version".into());
    }
    if marker["run_id"] != id {
        return Err("409 bundle identity or version".into());
    }
    if marker["sealed"] != true { return Err("409 unfinished bundle".into()); }
    let generation = marker["generation"].as_u64().filter(|n| *n > 0).ok_or("409 bundle generation")?;
    let mut names = std::collections::BTreeSet::new();
    for file in marker["files"].as_array().ok_or("409 bundle inventory")? {
        let name = file["name"].as_str().ok_or("409 file name")?;
        if name == MARKER || !names.insert(name.to_string()) { return Err("409 duplicate bundle file".into()); }
        if (name == "manifest.json" || name.starts_with("delta-") || name==storage::checkpoints::NAME || name == sealed_summary::NAME || name == sealed_summary::HARDWARE || name == retained::NAME) && file["metadata"] != true {
            return Err("409 unchecked checkpoint metadata".into());
        }
        let path = plain_file(root, file["name"].as_str().ok_or("409 file name")?)?;
        if fs::metadata(&path).map_err(|_| "409 file")?.len()
            != file["bytes"].as_u64().ok_or("409 file size")?
        {
            return Err("409 incomplete bundle file".into());
        }
        // Checkpoint metadata is validated before making the run visible. Payload
        // columns validate their own checksums when queried; transfer checks all hashes.
        if file["metadata"] == true
            && storage::live::range_hash(&path,0,file["bytes"].as_u64().unwrap())
                != file["sha256"].as_str().ok_or("409 checksum")?
        {
            return Err("409 bundle metadata checksum".into());
        }
    }
    if root.join(sealed_summary::HARDWARE).exists() && !names.contains(sealed_summary::HARDWARE) {
        return Err("409 unlisted hardware snapshot".into());
    }
    if v3 != names.contains(retained::NAME) || root.join(retained::NAME).exists() != v3 {return Err("409 retained snapshot inventory/version mismatch".into());}
    let complete=if v2 {names.contains(storage::checkpoints::NAME) && std::panic::catch_unwind(||storage::checkpoints::count(root)).map_err(|_|"409 invalid sealed manifest")?==Some(generation)}
        else {generation<=names.len() as u64 && (0..generation).all(|n| names.contains(&format!("delta-{n:012}.json.zstd")))};
    if !names.contains("manifest.json") || !complete {
        return Err("409 incomplete checkpoint inventory".into());
    }
    Ok(marker)
}
pub(super) fn publish(s: &State) -> Result<Value> {
    if !s.sealed || !s.pending.is_empty() {
        return Err("409 seal before publication".into());
    }
    let id = s.config["run_id"].as_str().ok_or("409 run identity")?;
    if s.root.join(MARKER).exists() {
        let marker=inspect(&s.root,id)?;
        if marker["format"]!="breaktest-run-bundle-v1" {storage::checkpoints::cleanup(&s.root,s.generation);}
        return Ok(marker);
    }
    sealed_summary::publish(s)?;
    storage::checkpoints::publish(&s.root,s.generation);
    let manifest = storage::live::reader_manifest(
        &s.root,
        serde_json::from_slice(
            &fs::read(s.root.join("manifest.json")).map_err(|_| "503 manifest")?,
        )
        .map_err(|_| "503 manifest JSON")?,
    )
    .0;
    let mut files = BTreeMap::<String, Value>::new();
    for file in manifest["files"].as_array().ok_or("503 inventory")? {
        let name = file["file"].as_str().ok_or("503 inventory file")?;
        // Delta hashes cover appended extents; a portable sealed bundle names
        // each physical segment once, with a full-file transfer checksum.
        let hash=if let Some(h)=file["full_sha256"].as_str() {h.to_string()} else if file["extent_start"].is_number() {
            storage::live::range_hash(&plain_file(&s.root,name)?,0,file["bytes"].as_u64().ok_or("503 segment size")?)
        } else {file["sha256"].as_str().ok_or("503 file checksum")?.to_string()};
        files.insert(
            name.into(),
            json!({"name":name,"bytes":file["bytes"],"sha256":hash,"metadata":false}),
        );
    }
    for name in std::iter::once("manifest.json".to_string())
        .chain(std::iter::once(storage::checkpoints::NAME.to_string()))
        .chain(std::iter::once(sealed_summary::NAME.to_string()))
        .chain(s.root.join(retained::NAME).exists().then(||retained::NAME.to_string()))
        .chain(s.root.join(sealed_summary::HARDWARE).exists().then(||sealed_summary::HARDWARE.to_string()))
    {
        let path = plain_file(&s.root, &name)?;
        let bytes=fs::metadata(&path).map_err(|_|"503 metadata")?.len();
        files.insert(name.clone(),json!({"name":name,"bytes":bytes,"sha256":storage::live::range_hash(&path,0,bytes),"metadata":true}));
    }
    let retained=s.root.join(retained::NAME).exists();
    let marker = json!({"format":if retained {"breaktest-run-bundle-v3"}else{"breaktest-run-bundle-v2"},"storage_format_version":if retained {3}else{2},"run_id":id,"origin_us":s.config["origin_us"],"frontier_us":s.frontier*1_000_000,"sealed":true,"gaps":s.gaps,"unknown":s.unknown,"generation":s.generation,"files":files.into_values().collect::<Vec<_>>()});
    let tmp = s.root.join("bundle.json.tmp");
    if tmp.exists() {fs::remove_file(&tmp).map_err(|_| "503 stale publication staging")?;}
    let mut f = File::options()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .map_err(|_| "503 publication file")?;
    f.write_all(&serde_json::to_vec(&marker).unwrap())
        .and_then(|_| f.sync_all())
        .map_err(|_| "503 publication sync")?;
    crate::platform::publish(tmp, s.root.join(MARKER)).map_err(|_| "503 publication rename")?;
    crate::platform::sync_directory(&s.root)
        .map_err(|_| "503 publication directory")?;
    storage::checkpoints::cleanup(&s.root,s.generation);
    Ok(marker)
}

#[cfg(test)] mod version_tests {
    use super::*;
    #[test] fn unsupported_bundle_version_is_explicit() {
        let root=std::env::temp_dir().join(format!("bt-version-{}",now_inc()));fs::create_dir(&root).unwrap();
        for marker in [json!({"format":"breaktest-run-bundle-v99","run_id":"x"}),json!({"format":"breaktest-run-bundle-v2","storage_format_version":99,"run_id":"x"})] {
            fs::write(root.join(MARKER),serde_json::to_vec(&marker).unwrap()).unwrap();
            assert_eq!(inspect(&root,"x").unwrap_err(),"409 unsupported bundle storage format version");
        }
        fs::remove_dir_all(root).unwrap();
    }
}
