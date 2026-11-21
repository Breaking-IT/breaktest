//! Filesystem operations used at the embedded engine's publication boundaries.
use std::{fs, io, path::Path};

pub(crate) fn private_options() -> fs::OpenOptions {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let mut options = fs::File::options();
        options.mode(0o600);
        options
    }
    #[cfg(windows)]
    {
        fs::File::options()
    } // New files inherit the store's ACL.
}

pub(crate) fn sync_directory(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        fs::File::open(path)?.sync_all()
    }
    // Windows flushes the files before publishing them with a write-through rename.
    #[cfg(windows)]
    {
        let _ = path;
        Ok(())
    }
}

#[cfg(unix)]
pub(crate) use fs::rename as publish;

#[cfg(windows)]
pub(crate) use windows::publish;

#[cfg(windows)]
pub(crate) mod windows {
    use super::*;
    use serde_json::{Value, json};
    use std::os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::{
        Foundation::FILETIME,
        Storage::FileSystem::*,
        System::{ProcessStatus::*, SystemInformation::*, Threading::*},
    };

    fn wide(path: &Path) -> io::Result<Vec<u16>> {
        let mut text: Vec<_> = path.as_os_str().encode_wide().collect();
        if text.contains(&0) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        text.push(0);
        Ok(text)
    }

    /// Exchange two complete directory trees on the same NTFS volume. Closing
    /// the last uncommitted transaction handle rolls back all three renames,
    /// including when the editing process exits between moves.
    pub(crate) fn exchange(staged: &Path, published: &Path) -> io::Result<()> {
        use std::os::windows::io::{FromRawHandle, OwnedHandle};
        use std::ptr::{null, null_mut};
        use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;

        let staged = wide(staged)?;
        let old = wide(&published.with_file_name(format!(".swap-{}", std::process::id())))?;
        let published = wide(published)?;
        let handle = unsafe { CreateTransaction(null_mut(), null_mut(), 0, 0, 0, 0, null()) };
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let txn = unsafe { OwnedHandle::from_raw_handle(handle) };
        for (from, to) in [(&published, &old), (&staged, &published), (&old, &staged)] {
            if unsafe {
                MoveFileTransactedW(
                    from.as_ptr(),
                    to.as_ptr(),
                    None,
                    null(),
                    0,
                    txn.as_raw_handle(),
                )
            } == 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        if unsafe { CommitTransaction(txn.as_raw_handle()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub(crate) fn publish(from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<()> {
        let from = wide(from.as_ref())?;
        let to = wide(to.as_ref())?;
        if unsafe {
            MoveFileExW(
                from.as_ptr(),
                to.as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub(crate) fn directory_identity(path: &Path) -> Option<(u64, u64)> {
        let directory = fs::File::options()
            .access_mode(FILE_READ_ATTRIBUTES)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)
            .ok()?;
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        if unsafe { GetFileInformationByHandle(directory.as_raw_handle(), &mut info) } == 0 {
            return None;
        }
        Some((
            u64::from(info.dwVolumeSerialNumber),
            u64::from(info.nFileIndexHigh) << 32 | u64::from(info.nFileIndexLow),
        ))
    }

    fn seconds(t: FILETIME) -> f64 {
        ((u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)) as f64 / 10_000_000.0
    }
    pub(crate) fn thread_cpu() -> f64 {
        let [mut start, mut end, mut kernel, mut user] = [FILETIME::default(); 4];
        unsafe {
            GetThreadTimes(
                GetCurrentThread(),
                &mut start,
                &mut end,
                &mut kernel,
                &mut user,
            )
        };
        seconds(kernel) + seconds(user)
    }
    /// Physical memory in bytes (total, available).
    pub fn host_memory_bytes() -> Option<(u64, u64)> {
        let mut info = MEMORYSTATUSEX {
            dwLength: size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        (unsafe { GlobalMemoryStatusEx(&mut info) } != 0)
            .then_some((info.ullTotalPhys, info.ullAvailPhys))
    }

    pub(crate) fn process_memory() -> PROCESS_MEMORY_COUNTERS {
        let mut memory = PROCESS_MEMORY_COUNTERS::default();
        unsafe {
            K32GetProcessMemoryInfo(
                GetCurrentProcess(),
                &mut memory,
                size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
            );
        }
        memory
    }

    pub(crate) fn usage() -> Value {
        let [mut start, mut end, mut kernel, mut user] = [FILETIME::default(); 4];
        unsafe {
            GetProcessTimes(
                GetCurrentProcess(),
                &mut start,
                &mut end,
                &mut kernel,
                &mut user,
            );
        }
        json!({"cpu_seconds":seconds(kernel)+seconds(user),"peak_rss_bytes":process_memory().PeakWorkingSetSize})
    }

    pub(crate) fn disk(path: &Path) -> Value {
        let Ok(path) = wide(path) else {
            return Value::Null;
        };
        let (mut free, mut total) = (0, 0);
        if unsafe {
            GetDiskFreeSpaceExW(path.as_ptr(), &mut free, &mut total, std::ptr::null_mut())
        } == 0
        {
            return Value::Null;
        }
        json!({"available_bytes":free,"total_bytes":total})
    }
}
