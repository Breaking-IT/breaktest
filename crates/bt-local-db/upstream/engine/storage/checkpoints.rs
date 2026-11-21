//! Sealed metadata container: indexed compressed checkpoint records, no payload rewrite.
use super::*;
pub(crate) const NAME:&str="sealed-manifest.bin";
const MAGIC:&[u8;8]=b"BTMETA02";
fn header(root:&Path)->(File,u64) {
    let p=root.join(NAME);let meta=fs::symlink_metadata(&p).unwrap();assert!(meta.is_file()&&!meta.file_type().is_symlink());
    let mut f=File::open(p).unwrap();let mut magic=[0;8];f.read_exact(&mut magic).unwrap();assert_eq!(&magic,MAGIC,"unsupported sealed manifest version");
    let mut b=[0;8];f.read_exact(&mut b).unwrap();let n=u64::from_be_bytes(b);assert!(n>0);assert!(n.checked_mul(16).and_then(|v|v.checked_add(16)).is_some_and(|v|v<=meta.len()));(f,n)
}
pub(crate) fn validate_bundle_version(root:&Path) {
    let path=root.join("bundle.json");
    if path.exists(){
        let marker:Value=serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert!(marker["format"]=="breaktest-run-bundle-v1" || ((marker["format"]=="breaktest-run-bundle-v2" && marker["storage_format_version"]==2) || (marker["format"]=="breaktest-run-bundle-v3" && marker["storage_format_version"]==3)),"unsupported bundle storage format version");
    }
}
pub(crate) fn count(root:&Path)->Option<u64>{root.join(NAME).exists().then(||header(root).1)}
pub(crate) fn read(root:&Path,n:u64)->Vec<u8> {
    let (mut f,count)=header(root);assert!(n<count);f.seek(SeekFrom::Start(16+16*n)).unwrap();
    let mut b=[0;8];f.read_exact(&mut b).unwrap();let offset=u64::from_be_bytes(b);f.read_exact(&mut b).unwrap();let len=u64::from_be_bytes(b);
    assert!(offset>=16+16*count && offset.checked_add(len).unwrap()<=f.metadata().unwrap().len());
    f.seek(SeekFrom::Start(offset)).unwrap();let mut bytes=vec![0;len as usize];f.read_exact(&mut bytes).unwrap();bytes
}
pub(crate) fn publish(root:&Path,n:u64) {
    if let Some(count)=count(root){assert_eq!(count,n);return;}
    assert!(n>0);
    let lengths:Vec<_>=(0..n).map(|i|fs::metadata(live::delta_path(root,i)).unwrap().len()).collect();
    let tmp=root.join("sealed-manifest.tmp");if tmp.exists(){fs::remove_file(&tmp).unwrap();}
    let mut f=File::options().write(true).create_new(true).open(&tmp).unwrap();f.write_all(MAGIC).unwrap();f.write_all(&n.to_be_bytes()).unwrap();
    let mut offset=16+16*n;
    for &len in &lengths {f.write_all(&offset.to_be_bytes()).unwrap();f.write_all(&len.to_be_bytes()).unwrap();offset+=len;}
    for (i,len) in lengths.into_iter().enumerate(){assert_eq!(std::io::copy(&mut File::open(live::delta_path(root,i as u64)).unwrap(),&mut f).unwrap(),len);}
    f.sync_all().unwrap();crate::platform::publish(tmp,root.join(NAME)).unwrap();crate::platform::sync_directory(root).unwrap();
}
pub(crate) fn cleanup(root:&Path,n:u64) {
    // Only called after the versioned bundle marker is committed. Interrupted
    // cleanup leaves harmless extra files; the inventory names the sealed pack.
    for i in 0..n {let p=live::delta_path(root,i);if p.exists(){fs::remove_file(p).unwrap();}}
    crate::platform::sync_directory(root).unwrap();
}
#[cfg(test)] mod tests {
    use super::*;
    #[test] fn indexed_pack_is_identical_and_restart_safe_before_cleanup(){
        let root=std::env::temp_dir().join(format!("bt-pack-{}",std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));fs::create_dir(&root).unwrap();
        let mut f=live::LiveFiles::new(&root,1,1024*1024);
        for i in 0..20 {f.raw(i*1_000_000,0,0,Some(i as i32),Some(true));f.checkpoint(json!({"n":i}));}
        let want:Vec<_>=(0..20).map(|i|live::read_delta(&root,i)).collect();publish(&root,20);
        for i in 0..20 {assert_eq!(live::read_delta(&root,i),want[i as usize]);}
        cleanup(&root,20);assert_eq!(live::delta_count(&root),20);
        let mut reopened=live::LiveFiles::new(&root,1,1024*1024);assert_eq!(reopened.restore_checked(false),Some(json!({"n":19})));
        let mut rows=0;reopened.scan_range("requests_raw",0,20_000_000,|_|rows+=1);assert_eq!(rows,20);
        fs::remove_dir_all(root).unwrap();
    }
}
