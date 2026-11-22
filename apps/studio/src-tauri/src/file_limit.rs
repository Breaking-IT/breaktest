//! Set Studio's soft descriptor limit before it creates threads or launches engines.
use std::io;

pub(super) fn raise() -> io::Result<()> {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: getrlimit writes one rlimit to the supplied mutable reference.
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let target = limit.rlim_max;
    #[cfg(target_os = "macos")]
    let target = target.min(max_files_per_process()?);
    if target > limit.rlim_cur {
        limit.rlim_cur = target;
        // SAFETY: limit is initialized and only its soft limit has changed.
        if unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &limit) } != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

// Darwin can report an unlimited hard limit but requires a finite soft limit.
#[cfg(target_os = "macos")]
fn max_files_per_process() -> io::Result<libc::rlim_t> {
    let mut ceiling: libc::c_int = 0;
    let mut size = std::mem::size_of_val(&ceiling);
    // SAFETY: this read-only sysctl writes an integer into a buffer of that size.
    if unsafe {
        libc::sysctlbyname(
            c"kern.maxfilesperproc".as_ptr(),
            (&raw mut ceiling).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(ceiling as libc::rlim_t)
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    #[test]
    fn studio_children_inherit_raised_descriptor_limit() {
        // Run in an isolated copy of the test process so other tests retain their limits.
        const CHILD: &str = "BT_TEST_DESCRIPTOR_LIMIT";
        if std::env::var_os(CHILD).is_none() {
            let output = Command::new("/bin/sh")
                .args(["-ec", r#"ulimit -Sn 32; ulimit -Hn 128; exec "$0" studio_children_inherit_raised_descriptor_limit"#])
                .arg(std::env::current_exe().unwrap())
                .env(CHILD, "1")
                .output().unwrap();
            assert!(
                output.status.success(),
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        let child_limits = || {
            let out = Command::new("/bin/sh")
                .args(["-ec", "ulimit -Sn; ulimit -Hn"])
                .output()
                .unwrap();
            assert!(out.status.success());
            String::from_utf8(out.stdout).unwrap()
        };
        assert_eq!(child_limits(), "32\n128\n");
        super::raise().unwrap();
        assert_eq!(child_limits(), "128\n128\n");
    }
}
