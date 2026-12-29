//! Discovery and source selection use the network namespace of the running process.
use super::{Format, failed};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    net::IpAddr,
    process::ExitCode,
};

pub(super) type Interfaces = BTreeMap<String, Vec<IpAddr>>;

pub(super) fn interfaces() -> Result<Interfaces, String> {
    let networks = sysinfo::Networks::new_with_refreshed_list()
        .map_err(|e| format!("Cannot list network interfaces: {e}"))?;
    let mut result = Interfaces::new();
    for (name, network) in &networks {
        let mut ips: Vec<_> = network
            .ip_networks()
            .iter()
            .map(|n| n.addr)
            .filter(|ip| {
                !ip.is_unspecified()
                    && !ip.is_multicast()
                    && !matches!(ip, IpAddr::V6(v6) if v6.is_unicast_link_local())
            })
            .collect();
        ips.sort_unstable();
        ips.dedup();
        if !ips.is_empty() {
            result.insert(name.to_string_lossy().into_owned(), ips);
        }
    }
    // sysinfo lists only adapters with a hardware address on Windows, so never the loopback one.
    #[cfg(windows)]
    {
        use std::net::{Ipv4Addr, Ipv6Addr, UdpSocket};
        let ips: Vec<IpAddr> = [Ipv4Addr::LOCALHOST.into(), Ipv6Addr::LOCALHOST.into()]
            .into_iter()
            .filter(|ip| UdpSocket::bind((*ip, 0)).is_ok())
            .collect();
        if !ips.is_empty() {
            result.entry("Loopback".into()).or_insert(ips);
        }
    }
    Ok(result)
}

#[derive(clap::Subcommand)]
pub enum Network {
    /// List local interfaces and their selectable source IPs.
    List {
        /// Print a single JSON object (also available via --format json).
        #[arg(long)]
        json: bool,
    },
}

impl Network {
    pub fn run(self, format: Format) -> ExitCode {
        let Self::List { json } = self;
        let interfaces = match interfaces() {
            Ok(interfaces) => interfaces,
            Err(e) => return failed(e),
        };
        if json || matches!(format, Format::Json) {
            println!("{}", json!({"interfaces":interfaces}));
        } else {
            for (name, ips) in interfaces {
                println!(
                    "{name}\t{}",
                    ips.iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            }
        }
        ExitCode::SUCCESS
    }
}

#[derive(clap::Args, Default)]
pub(super) struct Sources {
    /// Local source IPs for standalone runs. Repeat or comma-separate. Each user keeps one random IP.
    #[arg(
        long = "source-ip",
        visible_alias = "source-ips",
        value_name = "IP",
        value_delimiter = ','
    )]
    pub ips: Vec<IpAddr>,
    /// Fail startup if any requested source IP is unavailable, including on distributed generators.
    #[arg(long = "strict-source-ips")]
    pub strict: bool,
}

pub(super) struct Selection {
    pub accepted: Vec<IpAddr>,
    pub rejected: Vec<IpAddr>,
}

pub(super) fn select(ips: &[IpAddr], interfaces: &Interfaces) -> Selection {
    let available: HashSet<_> = interfaces.values().flatten().copied().collect();
    let mut seen = HashSet::new();
    let (accepted, rejected) = ips
        .iter()
        .copied()
        .filter(|ip| seen.insert(*ip))
        .partition(|ip| available.contains(ip));
    Selection { accepted, rejected }
}

impl Selection {
    pub fn event(&self, strict: bool) -> Value {
        json!({"type":"sourceIps","accepted":self.accepted,"rejected":self.rejected,"strict":strict})
    }
    pub fn check(&self, strict: bool) -> Result<(), String> {
        if strict && !self.rejected.is_empty() {
            return Err(format!(
                "Unavailable source IPs: {}",
                self.rejected
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        Ok(())
    }
}

impl Sources {
    pub fn resolve(&self, events: bool, quiet: bool) -> Result<Vec<IpAddr>, String> {
        if self.ips.is_empty() {
            return if self.strict {
                Err("--strict-source-ips requires --source-ip for a standalone run".into())
            } else {
                Ok(Vec::new())
            };
        }
        let selected = select(&self.ips, &interfaces()?);
        if events {
            bt_live::println!("{}", selected.event(self.strict));
        } else if !quiet {
            bt_live::eprintln!(
                "Source IPs accepted {:?}, rejected {:?}",
                selected.accepted,
                selected.rejected
            );
        }
        selected.check(self.strict)?;
        Ok(selected.accepted)
    }
}
