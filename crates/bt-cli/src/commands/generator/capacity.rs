//! Apply the strictest CPU quota, CPU set and memory limit visible in Linux
//! cgroup v1 and v2. A namespaced mount can expose just the root.
use std::path::Path;
fn cpu_count(ranges: &str) -> usize {
    ranges
        .trim()
        .split(',')
        .filter_map(|s| {
            let (start, end) = s.split_once('-').unwrap_or((s, s));
            end.parse::<usize>()
                .ok()?
                .checked_sub(start.parse().ok()?)?
                .checked_add(1)
        })
        .sum()
}
#[cfg(target_os = "linux")]
pub fn limited(cpu: f64, memory: u64) -> (f64, u64) {
    // available_parallelism can floor a 1.5 CPU quota to 1. Start with
    // scheduler affinity, then apply fractional quotas and inherited limits.
    let cpu = std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            status
                .lines()
                .find_map(|line| line.strip_prefix("Cpus_allowed_list:").map(cpu_count))
        })
        .filter(|&n| n > 0)
        .map_or(cpu, |n| n as f64);
    let groups = std::fs::read_to_string("/proc/self/cgroup").unwrap_or_default();
    read_limits(Path::new("/sys/fs/cgroup"), &groups, cpu, memory)
}
fn read_limits(root: &Path, groups: &str, mut cpu: f64, mut memory: u64) -> (f64, u64) {
    for line in groups.lines().chain(["0::/"]) {
        let mut record = line.splitn(3, ':');
        record.next();
        let group = record.next().unwrap_or("");
        let relative = record.next().unwrap_or("").trim_start_matches('/');
        if relative.split('/').any(|p| p == "..") {
            continue;
        }
        for prefix in [group, "cpu", "memory", "cpuset"] {
            let base = root.join(prefix);
            for parent in base
                .join(relative)
                .ancestors()
                .take_while(|p| p.starts_with(&base))
            {
                let read =
                    |file: &str| std::fs::read_to_string(parent.join(file)).unwrap_or_default();
                let number = |file: &str| read(file).trim().parse::<u64>().unwrap_or(0);
                for file in ["cpuset.cpus.effective", "cpuset.cpus"] {
                    let count: usize = cpu_count(&read(file));
                    if count > 0 {
                        cpu = cpu.min(count as f64)
                    }
                }
                let limit = read("cpu.max");
                let mut pair = limit.split_whitespace();
                let quota = pair
                    .next()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or_else(|| number("cpu.cfs_quota_us"));
                let period = pair
                    .next()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or_else(|| number("cpu.cfs_period_us"));
                if quota > 0 && period > 0 {
                    cpu = cpu.min(quota as f64 / period as f64)
                }
                for m in [number("memory.max"), number("memory.limit_in_bytes")] {
                    if m > 0 {
                        memory = if memory == 0 { m } else { memory.min(m) }
                    }
                }
            }
        }
    }

    (cpu, memory)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quota_and_inherited_limits() {
        assert_eq!(cpu_count("0-2,5,7-9"), 7);
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path();
        std::fs::create_dir(p.join("child")).unwrap();
        std::fs::write(p.join("cpu.max"), "150000 100000").unwrap();
        std::fs::write(p.join("child/memory.max"), "2147483648").unwrap();
        assert_eq!(read_limits(p, "0::/child", 12., 1 << 35), (1.5, 1 << 31));
        std::fs::write(p.join("child/cpuset.cpus.effective"), "2").unwrap();
        assert_eq!(read_limits(p, "0::/child", 12., 1 << 35).0, 1.);
    }
}
