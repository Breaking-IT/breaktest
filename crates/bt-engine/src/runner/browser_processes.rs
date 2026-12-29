//! The CPU and memory of the browsers a run started itself: the Node launchers and every
//! process below them (Chromium's browser process and its GPU, network, renderer and utility
//! processes). Renderers come and go during a run, so the set is found again at every sample,
//! by following parent links down from the launchers.
//!
//! A process found once stays in the set while it lives, also when it is reparented (to
//! `init`/`launchd` when its parent exits before it), and its own children are followed too. A
//! process is known by its pid and start time, so a pid the system reuses for an unrelated
//! process is not taken for the member that had it.
//!
//! CPU is the CPU time the members used since the previous sample: the increase of each member
//! seen both times, and all of the CPU time of a member that is new (it started since). What a
//! process used between the previous sample and its exit is lost, as is a process that started
//! and exited between two samples; the sum never goes negative.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

/// What one sample of the browser processes found.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Sample {
    /// Percent of one logical CPU since the previous sample; none at the first sample.
    pub cpu_percent: Option<f64>,
    /// [`MEMORY`] summed over the members, in bytes.
    pub memory: u64,
    pub processes: usize,
}

/// The processes of the system, as the sampler reads them.
pub(super) trait Table {
    /// Called once at the start of every sample.
    fn refresh(&mut self) {}
    /// The start time of a running process, in any unit that tells two processes with the
    /// same pid apart; none for one that is gone.
    fn start(&mut self, pid: u32) -> Option<u64>;
    /// The pids whose parent is `pid`.
    fn children(&mut self, pid: u32) -> Vec<u32>;
    /// The CPU time each of `pids` used so far, in nanoseconds (none for one that is gone),
    /// and their memory summed, in bytes.
    fn measure(&mut self, pids: &[u32]) -> (Vec<Option<u64>>, u64);
}

/// Follows the launchers' process trees from sample to sample.
pub(super) struct Tree {
    roots: Vec<u32>,
    /// The members of the last sample: pid → (start time, CPU nanoseconds then).
    previous: HashMap<u32, (u64, u64)>,
    last: Option<Instant>,
}

impl Tree {
    pub(super) fn new(roots: Vec<u32>) -> Tree {
        Tree {
            roots,
            previous: HashMap::new(),
            last: None,
        }
    }

    /// The members now: the launchers and their descendants, then the members of the last
    /// sample not reached that way (reparented) that are still the same process, and theirs.
    fn members(&self, table: &mut impl Table) -> Vec<(u32, u64)> {
        fn follow(
            mut queue: Vec<u32>,
            seen: &mut HashSet<u32>,
            members: &mut Vec<(u32, u64)>,
            table: &mut impl Table,
        ) {
            while let Some(pid) = queue.pop() {
                if !seen.insert(pid) {
                    continue;
                }
                let Some(start) = table.start(pid) else {
                    continue;
                };
                members.push((pid, start));
                queue.extend(table.children(pid));
            }
        }
        let mut seen = HashSet::new();
        let mut members = Vec::new();
        follow(self.roots.clone(), &mut seen, &mut members, table);
        let mut earlier: Vec<_> = self.previous.iter().collect();
        earlier.sort();
        for (&pid, &(start, _)) in earlier {
            if seen.contains(&pid) || table.start(pid) != Some(start) {
                continue;
            }
            follow(vec![pid], &mut seen, &mut members, table);
        }
        members
    }

    /// One sample: none when no browser process is left.
    pub(super) fn sample(&mut self, table: &mut impl Table, now: Instant) -> Option<Sample> {
        table.refresh();
        let members = self.members(table);
        let pids: Vec<u32> = members.iter().map(|m| m.0).collect();
        let (cpu, memory) = table.measure(&pids);
        let mut used = 0u64;
        let mut current = HashMap::with_capacity(members.len());
        for (&(pid, start), cpu) in members.iter().zip(cpu) {
            let Some(cpu) = cpu else { continue };
            used += match self.previous.get(&pid) {
                Some(&(before, then)) if before == start => cpu.saturating_sub(then),
                // New since the last sample: all of its CPU time is in this interval.
                _ => cpu,
            };
            current.insert(pid, (start, cpu));
        }
        let cpu_percent = self.last.and_then(|at| {
            let seconds = now.duration_since(at).as_secs_f64();
            (seconds > 0.0).then_some(used as f64 / 1e7 / seconds)
        });
        let processes = current.len();
        self.previous = current;
        self.last = Some(now);
        (processes > 0).then_some(Sample {
            cpu_percent,
            memory,
            processes,
        })
    }
}

/// The resource name of the memory figure: what this platform measures.
#[cfg(target_os = "linux")]
pub(super) const MEMORY: &str = "browser_pss_bytes";
/// The resource name of the memory figure: what this platform measures.
#[cfg(target_os = "macos")]
pub(super) const MEMORY: &str = "browser_footprint_bytes";
/// The resource name of the memory figure: what this platform measures.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(super) const MEMORY: &str = "browser_rss_bytes";

/// This platform's process table.
pub(super) fn system() -> Option<System> {
    platform::System::new()
}

pub(super) use platform::System;

/// `/proc/<pid>/stat` after the command: (parent, start in clock ticks since boot, user and
/// system CPU in clock ticks, resident pages).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn parse_stat(stat: &str) -> Option<(u32, u64, u64, u64)> {
    let rest = &stat[stat.rfind(')')? + 1..];
    let fields: Vec<&str> = rest.split_ascii_whitespace().collect();
    let number = |field: usize| fields.get(field - 3)?.parse::<u64>().ok();
    Some((
        number(4)? as u32,
        number(22)?,
        number(14)? + number(15)?,
        number(24)?,
    ))
}

/// The `Pss` line of `/proc/<pid>/smaps_rollup`, in bytes.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn parse_pss(rollup: &str) -> Option<u64> {
    let line = rollup.lines().find(|l| l.starts_with("Pss:"))?;
    let kb: u64 = line["Pss:".len()..]
        .trim()
        .strip_suffix("kB")?
        .trim()
        .parse()
        .ok()?;
    Some(kb * 1024)
}

/// Linux: one read of `/proc/<pid>/stat` per process of the system gives the parent links,
/// start times and CPU times; memory is the proportional set size (`smaps_rollup`), which
/// divides a shared page among the processes that share it.
#[cfg(target_os = "linux")]
mod platform {
    use std::collections::HashMap;
    use std::io::Read;
    use std::time::{Duration, Instant};

    /// The share of one CPU the PSS reads may take: the next full pass waits this many times
    /// as long as the last one took, at least a sample. A process found since is read at once.
    const PSS_BUDGET: u32 = 100;

    pub(in super::super) struct System {
        /// pid → (parent, start, CPU ticks, resident pages)
        stats: HashMap<u32, (u32, u64, u64, u64)>,
        children: HashMap<u32, Vec<u32>>,
        tick_ns: u64,
        page: u64,
        /// The last PSS of each member: (start, bytes).
        pss: HashMap<u32, (u64, u64)>,
        next_pss: Instant,
        /// False when this kernel has no `smaps_rollup` (before 4.14): resident memory then.
        rollup: bool,
        buffer: String,
    }

    impl System {
        pub(in super::super) fn new() -> Option<System> {
            let ticks = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
            let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
            (ticks > 0 && page > 0).then(|| System {
                stats: HashMap::new(),
                children: HashMap::new(),
                tick_ns: 1_000_000_000 / ticks as u64,
                page: page as u64,
                pss: HashMap::new(),
                next_pss: Instant::now(),
                rollup: std::path::Path::new("/proc/self/smaps_rollup").exists(),
                buffer: String::new(),
            })
        }

        fn read(&mut self, path: &str) -> bool {
            self.buffer.clear();
            std::fs::File::open(path)
                .and_then(|mut f| f.read_to_string(&mut self.buffer))
                .is_ok()
        }
    }

    impl super::Table for System {
        fn refresh(&mut self) {
            self.stats.clear();
            self.children.clear();
            let Ok(entries) = std::fs::read_dir("/proc") else {
                return;
            };
            for entry in entries.flatten() {
                let Some(pid) = entry
                    .file_name()
                    .to_str()
                    .and_then(|n| n.parse::<u32>().ok())
                else {
                    continue;
                };
                if !self.read(&format!("/proc/{pid}/stat")) {
                    continue;
                }
                if let Some(stat) = super::parse_stat(&self.buffer) {
                    self.children.entry(stat.0).or_default().push(pid);
                    self.stats.insert(pid, stat);
                }
            }
        }
        fn start(&mut self, pid: u32) -> Option<u64> {
            self.stats.get(&pid).map(|s| s.1)
        }
        fn children(&mut self, pid: u32) -> Vec<u32> {
            self.children.get(&pid).cloned().unwrap_or_default()
        }
        fn measure(&mut self, pids: &[u32]) -> (Vec<Option<u64>>, u64) {
            let cpu = pids
                .iter()
                .map(|pid| self.stats.get(pid).map(|s| s.2 * self.tick_ns))
                .collect();
            if !self.rollup {
                let rss = pids
                    .iter()
                    .filter_map(|pid| self.stats.get(pid))
                    .map(|s| s.3 * self.page)
                    .sum();
                return (cpu, rss);
            }
            let started = Instant::now();
            let full = started >= self.next_pss;
            let mut pss = HashMap::with_capacity(pids.len());
            for &pid in pids {
                let Some(&(_, start, _, _)) = self.stats.get(&pid) else {
                    continue;
                };
                let known = self.pss.get(&pid).filter(|p| p.0 == start).map(|p| p.1);
                let bytes = match known {
                    Some(bytes) if !full => Some(bytes),
                    _ if self.read(&format!("/proc/{pid}/smaps_rollup")) => {
                        super::parse_pss(&self.buffer)
                    }
                    _ => known,
                };
                if let Some(bytes) = bytes {
                    pss.insert(pid, (start, bytes));
                }
            }
            if full {
                self.next_pss = Instant::now()
                    + (started.elapsed() * PSS_BUDGET).max(Duration::from_millis(500));
            }
            let total = pss.values().map(|p| p.1).sum();
            self.pss = pss;
            (cpu, total)
        }
    }
}

/// macOS: the children of each member from `proc_listpids`, and its start, CPU time and
/// physical footprint (what Activity Monitor shows as Memory: private and compressed memory,
/// without the shared pages resident memory counts once per process) from `proc_pid_rusage`.
#[cfg(target_os = "macos")]
mod platform {
    use std::collections::HashMap;

    /// `PROC_PPID_ONLY` of `<sys/proc_info.h>`: the processes whose parent is the argument.
    const PROC_PPID_ONLY: u32 = 6;

    pub(in super::super) struct System {
        /// pid → (CPU nanoseconds, footprint) read with its start in this sample.
        usage: HashMap<u32, (u64, u64)>,
        numer: u64,
        denom: u64,
        buffer: Vec<libc::pid_t>,
    }

    impl System {
        // libc deprecates the Mach bindings in favour of the `mach2` crate, which bt does
        // not depend on; the call itself is stable.
        #[allow(deprecated)]
        pub(in super::super) fn new() -> Option<System> {
            // The rusage times are in Mach absolute time units.
            let mut timebase = libc::mach_timebase_info { numer: 0, denom: 0 };
            let status = unsafe { libc::mach_timebase_info(&mut timebase) };
            (status == 0 && timebase.denom > 0).then(|| System {
                usage: HashMap::new(),
                numer: timebase.numer.into(),
                denom: timebase.denom.into(),
                buffer: vec![0; 256],
            })
        }
    }

    impl super::Table for System {
        fn refresh(&mut self) {
            self.usage.clear();
        }
        fn start(&mut self, pid: u32) -> Option<u64> {
            let mut info = std::mem::MaybeUninit::<libc::rusage_info_v2>::uninit();
            let status = unsafe {
                libc::proc_pid_rusage(pid as _, libc::RUSAGE_INFO_V2, info.as_mut_ptr() as _)
            };
            if status != 0 {
                return None;
            }
            let info = unsafe { info.assume_init() };
            let ticks = info.ri_user_time.saturating_add(info.ri_system_time);
            let ns = (u128::from(ticks) * u128::from(self.numer) / u128::from(self.denom)) as u64;
            self.usage.insert(pid, (ns, info.ri_phys_footprint));
            Some(info.ri_proc_start_abstime)
        }
        fn children(&mut self, pid: u32) -> Vec<u32> {
            loop {
                let size = std::mem::size_of_val(self.buffer.as_slice());
                let bytes = unsafe {
                    libc::proc_listpids(
                        PROC_PPID_ONLY,
                        pid,
                        self.buffer.as_mut_ptr() as _,
                        size as _,
                    )
                };
                if bytes <= 0 {
                    return Vec::new();
                }
                // A full buffer may have cut the list short.
                if bytes as usize >= size {
                    self.buffer.resize(self.buffer.len() * 2, 0);
                    continue;
                }
                let count = bytes as usize / std::mem::size_of::<libc::pid_t>();
                return self.buffer[..count]
                    .iter()
                    .filter(|&&p| p > 0)
                    .map(|&p| p as u32)
                    .collect();
            }
        }
        fn measure(&mut self, pids: &[u32]) -> (Vec<Option<u64>>, u64) {
            let cpu = pids
                .iter()
                .map(|pid| self.usage.get(pid).map(|u| u.0))
                .collect();
            let footprint = pids
                .iter()
                .filter_map(|pid| self.usage.get(pid))
                .map(|u| u.1)
                .sum();
            (cpu, footprint)
        }
    }
}

/// Elsewhere (Windows): sysinfo's process list for the parent links, and the members' CPU
/// time and resident memory (the working set), summed: pages the processes share count once
/// per process, so the sum overstates what the browsers take.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
mod platform {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate};

    pub(in super::super) struct System {
        system: sysinfo::System,
        children: std::collections::HashMap<u32, Vec<u32>>,
    }

    impl System {
        pub(in super::super) fn new() -> Option<System> {
            Some(System {
                system: sysinfo::System::new().ok()?,
                children: Default::default(),
            })
        }
    }

    impl super::Table for System {
        fn refresh(&mut self) {
            self.system.refresh_processes_specifics(
                ProcessesToUpdate::All,
                true,
                ProcessRefreshKind::nothing().without_tasks(),
            );
            self.children.clear();
            for (pid, process) in self.system.processes() {
                if let Some(parent) = process.parent() {
                    self.children
                        .entry(parent.as_u32())
                        .or_default()
                        .push(pid.as_u32());
                }
            }
        }
        fn start(&mut self, pid: u32) -> Option<u64> {
            self.system
                .process(Pid::from_u32(pid))
                .map(|p| p.start_time())
        }
        fn children(&mut self, pid: u32) -> Vec<u32> {
            self.children.get(&pid).cloned().unwrap_or_default()
        }
        fn measure(&mut self, pids: &[u32]) -> (Vec<Option<u64>>, u64) {
            let list: Vec<Pid> = pids.iter().map(|&p| Pid::from_u32(p)).collect();
            self.system.refresh_processes_specifics(
                ProcessesToUpdate::Some(&list),
                false,
                ProcessRefreshKind::nothing()
                    .with_cpu()
                    .with_memory()
                    .without_tasks(),
            );
            let mut memory = 0;
            let cpu = list
                .iter()
                .map(|pid| {
                    let process = self.system.process(*pid)?;
                    memory += process.memory();
                    Some(process.accumulated_cpu_time() * 1_000_000)
                })
                .collect();
            (cpu, memory)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// A process table in memory: pid → (parent, start, CPU ns, memory).
    #[derive(Default)]
    struct Fake {
        processes: HashMap<u32, (u32, u64, u64, u64)>,
        refreshes: usize,
    }

    impl Fake {
        fn add(&mut self, pid: u32, parent: u32, start: u64, cpu_ms: u64, memory: u64) {
            self.processes
                .insert(pid, (parent, start, cpu_ms * 1_000_000, memory));
        }
        fn cpu(&mut self, pid: u32, cpu_ms: u64) {
            self.processes.get_mut(&pid).unwrap().2 = cpu_ms * 1_000_000;
        }
    }

    impl Table for Fake {
        fn refresh(&mut self) {
            self.refreshes += 1;
        }
        fn start(&mut self, pid: u32) -> Option<u64> {
            self.processes.get(&pid).map(|p| p.1)
        }
        fn children(&mut self, pid: u32) -> Vec<u32> {
            let mut children: Vec<u32> = self
                .processes
                .iter()
                .filter(|(_, p)| p.0 == pid)
                .map(|(&c, _)| c)
                .collect();
            children.sort();
            children
        }
        fn measure(&mut self, pids: &[u32]) -> (Vec<Option<u64>>, u64) {
            let found: Vec<_> = pids.iter().map(|p| self.processes.get(p)).collect();
            (
                found.iter().map(|p| p.map(|p| p.2)).collect(),
                found.iter().flatten().map(|p| p.3).sum(),
            )
        }
    }

    fn members(tree: &Tree, table: &mut Fake) -> Vec<u32> {
        let mut pids: Vec<u32> = tree.members(table).into_iter().map(|m| m.0).collect();
        pids.sort();
        pids
    }

    #[test]
    fn the_tree_follows_launchers_down_and_keeps_a_reparented_member() {
        let mut table = Fake::default();
        // Launcher 10 → Chromium 11 → GPU 12, renderers 13 and 14; launcher 20 → 21.
        table.add(10, 1, 100, 0, 0);
        table.add(11, 10, 101, 0, 0);
        table.add(12, 11, 102, 0, 0);
        table.add(13, 11, 103, 0, 0);
        table.add(14, 13, 104, 0, 0);
        table.add(20, 1, 100, 0, 0);
        table.add(21, 20, 101, 0, 0);
        // Not ours: another process and its child.
        table.add(30, 1, 100, 0, 0);
        table.add(31, 30, 100, 0, 0);
        let mut tree = Tree::new(vec![10, 20]);
        assert_eq!(members(&tree, &mut table), [10, 11, 12, 13, 14, 20, 21]);
        let at = Instant::now();
        tree.sample(&mut table, at);
        // Chromium 11's parent exits: 11 is reparented to 1 and stays, with its children,
        // and a child it starts afterwards is found too.
        table.processes.remove(&10);
        table.processes.get_mut(&11).unwrap().0 = 1;
        table.add(15, 11, 105, 0, 0);
        assert_eq!(members(&tree, &mut table), [11, 12, 13, 14, 15, 20, 21]);
        // A member's pid reused by an unrelated process is not a member.
        tree.sample(&mut table, at + Duration::from_secs(1));
        table.processes.remove(&12);
        table.add(12, 1, 999, 0, 0);
        assert_eq!(members(&tree, &mut table), [11, 13, 14, 15, 20, 21]);
    }

    #[test]
    fn cpu_is_the_increase_since_the_last_sample_and_never_negative() {
        let mut table = Fake::default();
        table.add(10, 1, 1, 100, 50);
        table.add(11, 10, 2, 1000, 200);
        table.add(12, 11, 3, 500, 100);
        let mut tree = Tree::new(vec![10]);
        let start = Instant::now();
        // The first sample is the baseline.
        let first = tree.sample(&mut table, start).unwrap();
        assert_eq!(
            first,
            Sample {
                cpu_percent: None,
                memory: 350,
                processes: 3
            }
        );
        // In two seconds: 10 used 100 ms, 11 used 900 ms, renderer 12 exited (what it used
        // since the last sample is lost) and renderer 13 started and used 300 ms.
        table.cpu(10, 200);
        table.cpu(11, 1900);
        table.processes.remove(&12);
        table.add(13, 11, 4, 300, 80);
        let second = tree
            .sample(&mut table, start + Duration::from_secs(2))
            .unwrap();
        assert_eq!(second.processes, 3);
        assert_eq!(second.memory, 330);
        let cpu = second.cpu_percent.unwrap();
        assert!((cpu - 65.0).abs() < 1e-9, "{cpu}");
        // A counter that went back (a reused pid read between its start-time check and its
        // measurement) adds nothing rather than a negative amount.
        table.cpu(11, 1800);
        let third = tree
            .sample(&mut table, start + Duration::from_secs(3))
            .unwrap();
        assert_eq!(third.cpu_percent, Some(0.0));
        // With every browser process gone the sample has nothing to say.
        table.processes.clear();
        assert_eq!(
            tree.sample(&mut table, start + Duration::from_secs(4)),
            None
        );
        assert_eq!(table.refreshes, 4);
    }

    #[test]
    fn proc_files_are_read() {
        let stat = "4242 (chrome (renderer)) S 4200 4242 4242 0 -1 4194560 100 0 0 0 \
                    250 50 0 0 20 0 12 0 98765 1000000 2560 18446744073709551615";
        assert_eq!(parse_stat(stat), Some((4200, 98765, 300, 2560)));
        assert_eq!(parse_stat("garbage"), None);
        let rollup = "55d0c0000000-7ffd00000000 ---p 00000000 00:00 0 [rollup]\n\
                      Rss:              204800 kB\nPss:               81920 kB\nPss_Anon: 1 kB\n";
        assert_eq!(parse_pss(rollup), Some(81920 * 1024));
        assert_eq!(parse_pss("Rss: 1 kB\n"), None);
    }

    /// The real table finds this test's own child process and measures it.
    #[cfg(unix)]
    #[test]
    fn the_system_table_finds_a_child_process() {
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let mut table = system().unwrap();
        let mut tree = Tree::new(vec![std::process::id()]);
        let sample = tree.sample(&mut table, Instant::now()).unwrap();
        let _ = child.kill();
        let _ = child.wait();
        assert!(sample.processes >= 2, "{sample:?}");
        assert!(sample.memory > 1 << 20, "{sample:?}");
    }
}
