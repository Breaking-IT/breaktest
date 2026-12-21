//! Whole-host counters. Unlike process CPU, 100% covers all CPUs together.
#[derive(Default)]
pub(super) struct Sampler(Option<[u64; 3]>);

impl Sampler {
    pub(super) fn sample(&mut self) -> Option<(f64, f64, f64)> {
        self.update(read()?)
    }

    fn update(&mut self, ticks: [u64; 3]) -> Option<(f64, f64, f64)> {
        let last = self.0.replace(ticks)?;
        // Re-prime on reset or wrap instead of showing a spike.
        let user = ticks[0].checked_sub(last[0])? as f64;
        let system = ticks[1].checked_sub(last[1])? as f64;
        let busy = user + system;
        let total = busy + ticks[2].checked_sub(last[2])? as f64;
        if total == 0.0 {
            return None;
        }
        Some((
            100.0 * busy / total,
            100.0 * user / total,
            100.0 * system / total,
        ))
    }
}

#[cfg(target_os = "macos")]
fn read() -> Option<[u64; 3]> {
    // Keep a single Mach send right for the process lifetime.
    static HOST: std::sync::OnceLock<libc::mach_port_t> = std::sync::OnceLock::new();
    let mut ticks = [0i32; libc::HOST_CPU_LOAD_INFO_COUNT as usize];
    let mut count = libc::HOST_CPU_LOAD_INFO_COUNT;
    // SAFETY: HOST_CPU_LOAD_INFO writes count integer words to our sized buffer.
    #[allow(deprecated)] // libc recommends mach2 for the same Mach API.
    let result = unsafe {
        libc::host_statistics(
            *HOST.get_or_init(|| libc::mach_host_self()),
            libc::HOST_CPU_LOAD_INFO,
            ticks.as_mut_ptr(),
            &mut count,
        )
    };
    if result != libc::KERN_SUCCESS || count != libc::HOST_CPU_LOAD_INFO_COUNT {
        return None;
    }
    let [user, system, idle, nice] = ticks.map(|v| u64::from(v as u32));
    Some([user + nice, system, idle])
}

#[cfg(target_os = "linux")]
fn read() -> Option<[u64; 3]> {
    parse(&std::fs::read_to_string("/proc/stat").ok()?)
}

#[cfg(any(target_os = "linux", test))]
fn parse(stat: &str) -> Option<[u64; 3]> {
    let mut fields = stat.lines().next()?.split_whitespace();
    if fields.next()? != "cpu" {
        return None;
    }
    let mut next = || fields.next()?.parse::<u64>().ok();
    // Guest time is already counted in user and nice. Neither I/O wait
    // nor time stolen by the hypervisor is CPU execution on this guest.
    let user = next()? + next()?;
    let system = next()?;
    let idle = next()? + next()?;
    Some([user, system + next()? + next()?, idle + next()?])
}

#[cfg(windows)]
fn read() -> Option<[u64; 3]> {
    use windows_sys::Win32::{Foundation::FILETIME, System::Threading::GetSystemTimes};
    let [mut idle, mut kernel, mut user] = [FILETIME::default(); 3];
    // SAFETY: each output points to a distinct writable FILETIME.
    if unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } == 0 {
        return None;
    }
    let ticks = |v: FILETIME| (u64::from(v.dwHighDateTime) << 32) | u64::from(v.dwLowDateTime);
    let idle = ticks(idle);
    Some([ticks(user), ticks(kernel).checked_sub(idle)?, idle])
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn read() -> Option<[u64; 3]> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_percentages_use_interval_deltas() {
        let mut sampler = Sampler::default();
        assert_eq!(sampler.update([100, 100, 100]), None);
        assert_eq!(sampler.update([106, 103, 101]), Some((90., 60., 30.)));
        assert_eq!(sampler.update([106, 103, 101]), None);
        assert_eq!(sampler.update([1, 2, 3]), None);
        assert_eq!(sampler.update([1, 4, 3]), Some((100., 0., 100.)));
    }

    #[test]
    fn linux_includes_interrupts_without_double_counting_guest_time() {
        assert_eq!(
            parse("cpu 10 2 3 4 5 6 7 8 9 2\ncpu0 1"),
            Some([12, 16, 17])
        );
        assert_eq!(parse("cpu 10 2"), None);
    }
}
