use std::path::{Path, PathBuf};

/// Development Studio uses the optimized engine documented in the startup instructions,
/// even when a stale CLI happens to sit beside the debug Studio executable.
pub fn find(exe: &Path, name: &str, exists: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    if let Some(dir) = exe.parent().filter(|dir| dir.file_name().is_some_and(|n| n == "debug")) {
        if let Some(target) = dir.parent().filter(|dir| dir.file_name().is_some_and(|n| n == "target")) {
            let release = target.join("release").join(name);
            if exists(&release) { return Some(release); }
        }
    }
    for dir in exe.ancestors().skip(1).take(6) {
        for candidate in [dir.join(name), dir.join("target/release").join(name), dir.join("target/debug").join(name)] {
            if exists(&candidate) { return Some(candidate); }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn development_prefers_release_and_falls_back_to_debug() {
        let exe = Path::new("/repo/target/debug/bt-studio");
        let release = Path::new("/repo/target/release/bt");
        let debug = Path::new("/repo/target/debug/bt");
        assert_eq!(find(exe, "bt", |p| p == release || p == debug).as_deref(), Some(release));
        assert_eq!(find(exe, "bt", |p| p == debug).as_deref(), Some(debug));
    }

    #[test]
    fn packaged_app_still_prefers_its_bundled_engine() {
        let exe = Path::new("/Applications/Studio.app/Contents/MacOS/studio");
        let bundled = Path::new("/Applications/Studio.app/Contents/MacOS/bt");
        assert_eq!(find(exe, "bt", |p| p == bundled).as_deref(), Some(bundled));
        assert_eq!(find(exe, "bt", |_| false), None);
    }
}
