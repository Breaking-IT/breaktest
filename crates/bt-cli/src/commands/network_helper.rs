//! Foreground-only alias management. No network listener or elevated agent.
use std::{
    net::{IpAddr, Ipv4Addr},
    os::unix::process::CommandExt,
    process::{Command, ExitCode},
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(clap::Args)]
pub struct Args {
    /// Existing interface with an IPv4 subnet, e.g. en0.
    #[arg(long)]
    interface: String,
    /// First IPv4 address reserved for this generator.
    #[arg(long)]
    start: Ipv4Addr,
    /// Number of consecutive addresses (1–1024).
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..=1024))]
    count: u32,
    /// Add aliases until interrupted. Without this flag only preview the range.
    #[arg(long)]
    apply: bool,
}

fn plan(args: &Args, networks: &[(String, Ipv4Addr, u8)]) -> Result<Vec<Ipv4Addr>, String> {
    let name = &args.interface;
    if !name.starts_with(|c: char| c.is_ascii_alphanumeric())
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
    {
        return Err("Invalid interface name".into());
    }
    let first = u32::from(args.start);
    let last = first
        .checked_add(args.count - 1)
        .ok_or("IPv4 range overflow")?;
    if !networks.iter().any(|(device, addr, prefix)| {
        if device != name || *prefix == 0 || *prefix > 30 {
            return false;
        }
        let mask = u32::MAX << (32 - prefix);
        let network = u32::from(*addr) & mask;
        first > network && last < (network | !mask)
    }) {
        return Err(format!(
            "Choose usable host addresses within an existing IPv4 subnet on {name}"
        ));
    }
    let mut ips = Vec::new();
    for ip in (first..=last).map(Ipv4Addr::from) {
        if ip.is_multicast() || ip.octets()[0] == 0 || ip.octets()[0] >= 240 {
            return Err(format!("Invalid unicast address {ip}"));
        }
        if let Some((device, _, _)) = networks.iter().find(|(_, addr, _)| *addr == ip) {
            return Err(format!("{ip} already assigned to {device}"));
        }
        ips.push(ip);
    }
    Ok(ips)
}

fn change(name: &str, ip: Ipv4Addr, add: bool) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut cmd = Command::new("/sbin/ifconfig");
        cmd.args([name, "inet", &ip.to_string()]);
        if add {
            cmd.args(["netmask", "255.255.255.255", "alias"]);
        } else {
            cmd.arg("-alias");
        }
        cmd
    };
    #[cfg(target_os = "linux")]
    let mut cmd = {
        let path = ["/usr/sbin/ip", "/sbin/ip", "/usr/bin/ip", "/bin/ip"]
            .into_iter()
            .find(|p| std::path::Path::new(p).is_file())
            .ok_or("Install iproute2")?;
        let mut cmd = Command::new(path);
        cmd.args([
            "address",
            if add { "add" } else { "del" },
            &format!("{ip}/32"),
            "dev",
            name,
        ]);
        cmd
    };
    // Finish the current change even if the terminal sends Ctrl-C to the helper.
    let output = cmd
        .env_clear()
        .process_group(0)
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(format!(
            "{name} {ip}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(())
}

fn session(
    ips: &[Ipv4Addr],
    stop: &AtomicBool,
    mut update: impl FnMut(Ipv4Addr, bool) -> Result<(), String>,
) -> Result<(), String> {
    let mut added = Vec::new();
    let mut errors = Vec::new();
    for &ip in ips {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        if let Err(e) = update(ip, true) {
            errors.push(e);
            break;
        }
        added.push(ip);
    }
    if added.len() == ips.len() {
        eprintln!(
            "Aliases active. Refresh source IPs in Studio. Press Ctrl-C after the test to remove them."
        );
        while !stop.load(Ordering::Relaxed) {
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    }
    for ip in added.into_iter().rev() {
        if let Err(e) = update(ip, false) {
            errors.push(format!("Cleanup failed for {ip}: {e}"));
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("\n"))
    }
}

fn execute(args: Args) -> Result<(), String> {
    let networks = sysinfo::Networks::new_with_refreshed_list().map_err(|e| e.to_string())?;
    let mut addresses = Vec::new();
    for (name, network) in &networks {
        for entry in network.ip_networks() {
            if let IpAddr::V4(ip) = entry.addr {
                addresses.push((name.to_string_lossy().into_owned(), ip, entry.prefix));
            }
        }
    }
    let ips = plan(&args, &addresses)?;
    println!(
        "{}: {} to {} ({} temporary /32 aliases)",
        args.interface,
        args.start,
        ips.last().unwrap(),
        args.count
    );
    if !args.apply {
        println!(
            "Preview only. Reserve these addresses outside the DHCP pool before using --apply. Only local conflicts are checked."
        );
        return Ok(());
    }
    static STOP: AtomicBool = AtomicBool::new(false);
    for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
        // SAFETY: the handler only stores to a static atomic.
        unsafe { signal_hook_registry::register(signal, || STOP.store(true, Ordering::Relaxed)) }
            .map_err(|e| e.to_string())?;
    }
    session(&ips, &STOP, |ip, add| change(&args.interface, ip, add))
}

pub fn run(args: Args) -> ExitCode {
    execute(args).map_or_else(super::failed, |_| ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_collisions_and_subnet_boundaries() {
        let networks = [
            ("en0".into(), Ipv4Addr::new(192, 0, 2, 1), 24),
            ("en1".into(), Ipv4Addr::new(192, 0, 2, 8), 24),
        ];
        let range = |start, count| {
            plan(
                &Args {
                    interface: "en0".into(),
                    start: Ipv4Addr::new(192, 0, 2, start),
                    count,
                    apply: false,
                },
                &networks,
            )
        };
        assert_eq!(range(2, 6).unwrap().len(), 6);
        for (start, count) in [(0, 1), (1, 1), (7, 2), (254, 2), (254, 4)] {
            assert!(range(start, count).is_err());
        }
    }
    #[test]
    fn rollback_removes_only_successful_additions() {
        let ips = [2, 3, 4].map(|n| Ipv4Addr::new(192, 0, 2, n));
        let mut calls = Vec::new();
        let result = session(&ips, &AtomicBool::new(false), |ip, add| {
            calls.push((ip, add));
            if ip == ips[2] {
                Err("failed".into())
            } else {
                Ok(())
            }
        });
        assert!(result.is_err());
        assert_eq!(
            calls,
            [
                (ips[0], true),
                (ips[1], true),
                (ips[2], true),
                (ips[1], false),
                (ips[0], false)
            ]
        );
    }
}
