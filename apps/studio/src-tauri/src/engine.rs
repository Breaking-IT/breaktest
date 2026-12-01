use std::path::{Path, PathBuf};

/// Starts `command` without a console window on Windows. Studio has no console of its own, so
/// Windows opens one for every console program it starts (`bt`, an agent's CLI) unless asked
/// not to; `bt`'s own children (Node for the browser) share that hidden console.
pub fn without_console(command: &mut std::process::Command) -> &mut std::process::Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// The engine Studio runs: for its live project checks (on every project it opens, with the
/// unsaved files), Validate and Run alike. Only two places are trusted:
///
/// - next to Studio's own executable: a packaged install (on Linux `/usr/bin/bt`, the
///   package's link to `/usr/lib/breaktest/bt`, beside Studio in `/usr/bin`);
/// - the Cargo target directory Studio itself was built into (marked by Cargo's
///   `CACHEDIR.TAG`), also when Studio is an app bundled inside it. A debug Studio uses
///   whichever of the release and debug engines was built last, so a stale build of either
///   never serves an older plan format, script API or agent server; the release engine wins
///   when both are equally new.
///
/// A `bt` elsewhere on the way up, in a folder Studio merely sits under, is not Studio's.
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
    let sibling = exe.parent()?.join(name);
    let built_into = exe.ancestors().skip(1).find_map(|dir| {
        let profile = dir.file_name()?.to_str()?;
        let target = dir.parent()?;
        (matches!(profile, "release" | "debug") && exists(&target.join("CACHEDIR.TAG")))
            .then_some((target, profile))
    });
    let Some((target, profile)) = built_into else {
        return exists(&sibling).then_some(sibling);
    };
    let release = target.join("release").join(name);
    let debug = target.join("debug").join(name);
    if sibling != release && sibling != debug && exists(&sibling) {
        // An app bundled in the target directory with its own engine.
        return Some(sibling);
    }
    match (exists(&release), exists(&debug)) {
        (true, true) if profile == "debug" && built(&debug) > built(&release) => Some(debug),
        (true, _) => Some(release),
        (false, true) => Some(debug),
        (false, false) => None,
    }
}

/// The engine as a shell would find it on `PATH`, as a full path: what runs it and what
/// notices that it was replaced must look at the same file.
pub fn on_path(name: &str) -> Option<PathBuf> {
    search(&std::env::var_os("PATH")?, name)
}

fn search(path: &std::ffi::OsStr, name: &str) -> Option<PathBuf> {
    std::env::split_paths(path)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .find(|file| runnable(file))
}

/// A file this process may run: a shell skips the others on its way through `PATH`. On Unix
/// the system decides (an execute bit of another user's file is no permission for Studio).
fn runnable(file: &Path) -> bool {
    if !file.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let Ok(file) = std::ffi::CString::new(file.as_os_str().as_bytes()) else {
            return false;
        };
        // SAFETY: `file` is a NUL-terminated path that lives through the call.
        unsafe { libc::access(file.as_ptr(), libc::X_OK) == 0 }
    }
    #[cfg(not(unix))]
    {
        true
    }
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
        let tag = Path::new("/repo/target/CACHEDIR.TAG");
        let both = |p: &Path| p == release || p == debug || p == tag;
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
            find_with(exe, "bt", |p| p == debug || p == tag, at(0, 0)).as_deref(),
            Some(debug)
        );
        assert_eq!(
            find_with(exe, "bt", |p| p == release || p == tag, at(0, 0)).as_deref(),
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

    #[test]
    fn linux_package_uses_the_link_beside_studio() {
        // The .deb, .rpm and Arch packages install Studio in /usr/bin and bt as
        // /usr/lib/breaktest/bt, with /usr/bin/bt a link to it.
        let exe = Path::new("/usr/bin/bt-studio");
        let link = Path::new("/usr/bin/bt");
        let installed = Path::new("/usr/lib/breaktest/bt");
        assert_eq!(
            find(exe, "bt", |p| p == link || p == installed).as_deref(),
            Some(link)
        );
        // Only what lies beside Studio counts, not the installation folder by itself.
        assert_eq!(find(exe, "bt", |p| p == installed), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_beside_studio_is_an_engine_and_a_dangling_one_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        let lib = dir.path().join("lib/breaktest");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&lib).unwrap();
        let exe = bin.join("bt-studio");
        std::fs::write(&exe, "").unwrap();
        std::os::unix::fs::symlink("../lib/breaktest/bt", bin.join("bt")).unwrap();
        // The link is there, the engine it names not yet.
        assert_eq!(find(&exe, "bt", Path::is_file), None);
        std::fs::write(lib.join("bt"), "").unwrap();
        assert_eq!(find(&exe, "bt", Path::is_file), Some(bin.join("bt")));
    }

    #[test]
    fn an_app_bundled_in_the_target_directory_uses_its_engine() {
        let exe = Path::new("/repo/target/release/side/Studio.app/Contents/MacOS/bt-studio");
        let tag = Path::new("/repo/target/CACHEDIR.TAG");
        let release = Path::new("/repo/target/release/bt");
        let debug = Path::new("/repo/target/debug/bt");
        let found = |present: &[&Path]| find(exe, "bt", |p| p == tag || present.contains(&p));
        assert_eq!(found(&[release, debug]).as_deref(), Some(release));
        assert_eq!(found(&[debug]).as_deref(), Some(debug));
        let bundled = Path::new("/repo/target/release/side/Studio.app/Contents/MacOS/bt");
        assert_eq!(found(&[bundled, release]).as_deref(), Some(bundled));
        // Side builds go to another target directory: Cargo's tag is what marks one.
        let side = Path::new("/repo/target-bisect/release/bt-studio");
        let side_engine = Path::new("/repo/target-bisect/release/bt");
        let side_tag = Path::new("/repo/target-bisect/CACHEDIR.TAG");
        assert_eq!(
            find(side, "bt", |p| p == side_engine || p == side_tag).as_deref(),
            Some(side_engine)
        );
    }

    #[test]
    fn an_engine_in_a_folder_studio_merely_sits_under_is_not_used() {
        // A portable Studio under a shared folder: neither the folder's own `bt` nor a build
        // that happens to lie beside it belongs to Studio.
        let exe = Path::new("/shared/portable/Studio/bt-studio");
        let strangers = [
            Path::new("/shared/portable/bt"),
            Path::new("/shared/bt"),
            Path::new("/shared/target/release/bt"),
            Path::new("/shared/target/debug/bt"),
            Path::new("/shared/target/CACHEDIR.TAG"),
        ];
        assert_eq!(find(exe, "bt", |p| strangers.contains(&p)), None);
        // A folder named like a profile is no target directory without Cargo's tag.
        let exe = Path::new("/shared/release/Studio/bt-studio");
        assert_eq!(
            find(exe, "bt", |p| p == Path::new("/shared/release/bt")),
            None
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_path_gives_the_first_engine_that_can_run() {
        use std::os::unix::fs::PermissionsExt;
        let dirs = [(); 3].map(|_| tempfile::tempdir().unwrap());
        let put = |dir: &tempfile::TempDir, mode: u32| {
            let file = dir.path().join("bt");
            std::fs::write(&file, "").unwrap();
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode)).unwrap();
            file
        };
        put(&dirs[0], 0o644);
        let runs = put(&dirs[1], 0o755);
        put(&dirs[2], 0o755);
        let path = std::env::join_paths([
            Path::new("relative"),
            dirs[0].path(),
            dirs[1].path(),
            dirs[2].path(),
        ])
        .unwrap();
        assert_eq!(search(&path, "bt"), Some(runs));
        assert_eq!(search(&path, "absent"), None);
    }
}
