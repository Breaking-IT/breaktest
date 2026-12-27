use crate::settings::HttpSettings;
use bt_plan::model::DnsFamily;
use hickory_resolver::{
    TokioResolver,
    config::{LookupIpStrategy, NameServerConfig, ResolveHosts, ResolverConfig},
    net::runtime::TokioRuntimeProvider,
};
use std::{
    cell::RefCell,
    collections::HashMap,
    io,
    net::SocketAddr,
    time::{Duration, Instant},
};

tokio::task_local! {
    pub(super) static SETUP_TIME: std::cell::Cell<Duration>;
}

// Failure and socket samples use wall time. Track only resolver builds performed by this operation.
struct ResolverSetup(Instant);
impl Drop for ResolverSetup {
    fn drop(&mut self) {
        let _ = SETUP_TIME.try_with(|time| time.set(time.get() + self.0.elapsed()));
    }
}

type ResolverKey = (Option<SocketAddr>, DnsFamily);
pub(super) type AddressKey = (ResolverKey, Box<str>, u16);

#[derive(Default)]
pub(crate) struct DnsCache {
    pub(super) names: RefCell<HashMap<AddressKey, SocketAddr>>,
    resolvers: RefCell<HashMap<(SocketAddr, DnsFamily), TokioResolver>>,
}

impl DnsCache {
    fn resolver(&self, server: SocketAddr, family: DnsFamily) -> io::Result<TokioResolver> {
        let mut resolvers = self.resolvers.borrow_mut();
        match resolvers.entry((server, family)) {
            std::collections::hash_map::Entry::Occupied(entry) => Ok(entry.get().clone()),
            std::collections::hash_map::Entry::Vacant(entry) => {
                let _setup = ResolverSetup(Instant::now());
                let runtime = TokioRuntimeProvider::default();
                let mut ns = NameServerConfig::udp_and_tcp(server.ip());
                for connection in &mut ns.connections {
                    connection.port = server.port();
                }
                let mut builder = TokioResolver::builder_with_config(
                    ResolverConfig::from_name_servers(vec![ns]),
                    runtime,
                );
                builder.options_mut().use_hosts_file = ResolveHosts::Never;
                builder.options_mut().ip_strategy = match family {
                    DnsFamily::Auto => LookupIpStrategy::Ipv4AndIpv6,
                    DnsFamily::Ipv4 => LookupIpStrategy::Ipv4Only,
                    DnsFamily::Ipv6 => LookupIpStrategy::Ipv6Only,
                };
                Ok(entry
                    .insert(builder.build().map_err(io::Error::other)?)
                    .clone())
            }
        }
    }

    pub(crate) async fn lookup(
        &self,
        host: &str,
        port: u16,
        settings: &HttpSettings,
    ) -> io::Result<Vec<SocketAddr>> {
        Ok(self.timed_lookup(host, port, settings).await?.0)
    }

    pub(super) async fn timed_lookup(
        &self,
        host: &str,
        port: u16,
        settings: &HttpSettings,
    ) -> io::Result<(Vec<SocketAddr>, Option<Instant>)> {
        let host = host.trim_matches(['[', ']']);
        let server = settings.dns_server;
        let family = settings.dns_family;
        let accepts = |ip: std::net::IpAddr| match family {
            DnsFamily::Auto => true,
            DnsFamily::Ipv4 => ip.is_ipv4(),
            DnsFamily::Ipv6 => ip.is_ipv6(),
        };
        let unavailable = || {
            io::Error::new(
                io::ErrorKind::AddrNotAvailable,
                format!(
                    "{host} has no address matching the selected DNS address family ({family:?})"
                ),
            )
        };
        if let Ok(ip) = host.parse() {
            return if accepts(ip) {
                Ok((vec![SocketAddr::new(ip, port)], None))
            } else {
                Err(unavailable())
            };
        }
        let Some(server) = server else {
            let started = Instant::now();
            let addresses: Vec<_> = tokio::net::lookup_host((host, port))
                .await?
                .filter(|addr| accepts(addr.ip()))
                .collect();
            return if addresses.is_empty() {
                Err(unavailable())
            } else {
                Ok((addresses, Some(started)))
            };
        };
        let resolver = self.resolver(server, family)?;
        let started = Instant::now();
        let addresses = resolver.lookup_ip(host).await.map_err(io::Error::other)?;
        let addresses: Vec<_> = addresses
            .iter()
            .filter(|ip| accepts(*ip))
            .map(|ip| SocketAddr::new(ip, port))
            .collect();
        if addresses.is_empty() {
            Err(unavailable())
        } else {
            Ok((addresses, Some(started)))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn per_user_dns_keeps_the_os_resolver_without_a_custom_server() {
        let cache = DnsCache::default();
        let settings = HttpSettings {
            dns_per_user: true,
            ..Default::default()
        };
        let addresses = cache.lookup("localhost", 80, &settings).await.unwrap();
        assert!(!addresses.is_empty());
        assert!(cache.resolvers.borrow().is_empty());
    }

    #[tokio::test]
    async fn resolver_build_is_overhead_only_on_first_use() {
        let cache = DnsCache::default();
        let settings = HttpSettings {
            dns_server: Some("127.0.0.1:53".parse().unwrap()),
            dns_family: DnsFamily::Ipv4,
            ..Default::default()
        };
        // localhost is answered internally, so this test needs no running DNS server.
        for first in [true, false] {
            let wall_start = Instant::now();
            let (result, _, setup) = super::super::measure_network_operation(
                false,
                cache.timed_lookup("localhost.", 80, &settings),
            )
            .await;
            let (_, network_start) = result.unwrap();
            assert_eq!(!setup.is_zero(), first);
            assert!(network_start.unwrap().duration_since(wall_start) >= setup);
        }
    }
}
