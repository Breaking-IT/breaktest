use std::{env, fs, path::Path};
fn collect(root: &Path, dir: &Path, entries: &mut Vec<String>) {
    let Ok(files) = fs::read_dir(dir) else { return };
    let mut files: Vec<_> = files.flatten().collect();
    files.sort_by_key(|f| f.path());
    for file in files {
        let path = file.path();
        if path.is_dir() {
            collect(root, &path, entries);
        } else if let Ok(absolute) = path.canonicalize() {
            let relative = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            entries.push(format!(
                "({relative:?}, include_bytes!({:?}) as &'static [u8]),",
                absolute.to_string_lossy()
            ));
        }
    }
}
fn main() {
    let root = Path::new("../../apps/studio/dist");
    println!("cargo:rerun-if-changed={}", root.display());
    let mut entries = Vec::new();
    collect(root, root, &mut entries);
    let source = format!(
        "pub static ASSETS: &[(&str, &[u8])] = &[{}];",
        entries.join("\n")
    );
    fs::write(
        Path::new(&env::var("OUT_DIR").unwrap()).join("studio_assets.rs"),
        source,
    )
    .unwrap();
}
