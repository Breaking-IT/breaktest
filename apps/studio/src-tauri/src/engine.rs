use std::path::{Path, PathBuf};

/// Development Studio uses whichever of the release and debug engines was built last, so a
/// stale build of either never serves an older plan format, script API or agent server.
/// The release engine wins when both are equally new.
pub fn find(exe: &Path, name: &str, exists: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    find_with(exe, name, exists, |p| {
        std::fs::metadata(p).and_then(|m| m.modified()).ok()
    })
}

fn find_with(
    exe: &Path,
    name: &str,
    exists: impl Fn(&Path) -> bool,
    built: impl Fn(&Path) -> Option<std::time::SystemTime>,
) -> Option<PathBuf> {
    if let Some(dir) = exe
        .parent()
        .filter(|dir| dir.file_name().is_some_and(|n| n == "debug"))
    {
        if let Some(target) = dir
            .parent()
            .filter(|dir| dir.file_name().is_some_and(|n| n == "target"))
        {
            let release = target.join("release").join(name);
            let debug = dir.join(name);
            match (exists(&release), exists(&debug)) {
                (true, true) if built(&debug) > built(&release) => return Some(debug),
                (true, _) => return Some(release),
                (false, true) => return Some(debug),
                (false, false) => {}
            }
        }
    }
    for dir in exe.ancestors().skip(1).take(6) {
        for candidate in [
            dir.join(name),
            dir.join("target/release").join(name),
            dir.join("target/debug").join(name),
        ] {
            if exists(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn development_uses_the_newer_engine_and_prefers_release_on_ties() {
        use std::time::{Duration, SystemTime};
        let exe = Path::new("/repo/target/debug/bt-studio");
        let release = Path::new("/repo/target/release/bt");
        let debug = Path::new("/repo/target/debug/bt");
        let both = |p: &Path| p == release || p == debug;
        let at = |release_age: u64, debug_age: u64| {
            move |p: &Path| {
                Some(
                    SystemTime::UNIX_EPOCH
                        + Duration::from_secs(if p == release { release_age } else { debug_age }),
                )
            }
        };
        assert_eq!(
            find_with(exe, "bt", both, at(20, 10)).as_deref(),
            Some(release)
        );
        assert_eq!(
            find_with(exe, "bt", both, at(10, 20)).as_deref(),
            Some(debug)
        );
        assert_eq!(
            find_with(exe, "bt", both, at(10, 10)).as_deref(),
            Some(release)
        );
        assert_eq!(
            find_with(exe, "bt", |p| p == debug, at(0, 0)).as_deref(),
            Some(debug)
        );
        assert_eq!(
            find_with(exe, "bt", |p| p == release, at(0, 0)).as_deref(),
            Some(release)
        );
    }

    #[test]
    fn packaged_app_still_prefers_its_bundled_engine() {
        let exe = Path::new("/Applications/Studio.app/Contents/MacOS/studio");
        let bundled = Path::new("/Applications/Studio.app/Contents/MacOS/bt");
        assert_eq!(find(exe, "bt", |p| p == bundled).as_deref(), Some(bundled));
        assert_eq!(find(exe, "bt", |_| false), None);
    }
}
