use std::net::{IpAddr, Ipv6Addr, SocketAddr, UdpSocket};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReachabilityStatus {
    Checking,
    Ipv6DirectReady,
    Ipv4NatPunchReady,
    NoGlobalIpv6Udp4000,
}

impl ReachabilityStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Checking => "Checking...",
            Self::Ipv6DirectReady => "IPv6 Direct Ready",
            Self::Ipv4NatPunchReady => "IPv4/NAT Punch Ready",
            Self::NoGlobalIpv6Udp4000 => "No Global IPv6 — UDP 4000 / Punch",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReachabilityReport {
    pub status: ReachabilityStatus,
    pub global_ipv6_addrs: Vec<Ipv6Addr>,
    pub listen_port: u16,
    pub detail: String,
}

pub fn is_global_unicast_ipv6(ip: Ipv6Addr) -> bool {
    if ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_multicast()
        || ip.is_unicast_link_local()
        || ip.is_unique_local()
        || ip.to_ipv4_mapped().is_some()
    {
        return false;
    }
    (ip.segments()[0] & 0xe000) == 0x2000
}

#[cfg(unix)]
fn collect_unix_global_ipv6(out: &mut Vec<Ipv6Addr>) {
    let mut ifap: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs initializes ifap on success and freeifaddrs releases it before returning.
    if unsafe { libc::getifaddrs(&mut ifap) } != 0 || ifap.is_null() {
        return;
    }
    let mut cursor = ifap;
    while !cursor.is_null() {
        // SAFETY: cursor traverses the linked list allocated by getifaddrs.
        let ifa = unsafe { &*cursor };
        let flags = ifa.ifa_flags as i32;
        let is_up = (flags & libc::IFF_UP) != 0;
        let is_loopback = (flags & libc::IFF_LOOPBACK) != 0;
        if is_up && !is_loopback && !ifa.ifa_addr.is_null() {
            // SAFETY: ifa_addr is non-null; reading sa_family precedes any family-specific cast.
            let family = unsafe { (*ifa.ifa_addr).sa_family } as i32;
            if family == libc::AF_INET6 {
                // SAFETY: sa_family == AF_INET6 guarantees ifa_addr points to a sockaddr_in6.
                let sin6 = unsafe { &*(ifa.ifa_addr as *const libc::sockaddr_in6) };
                let ip = Ipv6Addr::from(sin6.sin6_addr.s6_addr);
                if is_global_unicast_ipv6(ip) {
                    out.push(ip);
                }
            }
        }
        cursor = ifa.ifa_next;
    }
    // SAFETY: ifap came from getifaddrs and is freed once.
    unsafe { libc::freeifaddrs(ifap) };
}

fn probe_routed_ipv6() -> Option<Ipv6Addr> {
    let sock = UdpSocket::bind(SocketAddr::from((Ipv6Addr::UNSPECIFIED, 0))).ok()?;
    // UDP connect queries the OS routing table without sending a packet.
    sock.connect("[2606:4700:4700::1111]:443").ok()?;
    match sock.local_addr().ok()?.ip() {
        IpAddr::V6(ip) if is_global_unicast_ipv6(ip) => Some(ip),
        _ => None,
    }
}

pub fn detect_global_ipv6_addrs() -> Vec<Ipv6Addr> {
    let mut addrs = Vec::new();
    #[cfg(unix)]
    collect_unix_global_ipv6(&mut addrs);
    if let Some(routed) = probe_routed_ipv6() {
        addrs.push(routed);
    }
    addrs.sort();
    addrs.dedup();
    addrs
}

fn report_from_addrs(listen_port: u16, mut global_ipv6_addrs: Vec<Ipv6Addr>) -> ReachabilityReport {
    global_ipv6_addrs.sort();
    global_ipv6_addrs.dedup();
    if global_ipv6_addrs.is_empty() {
        ReachabilityReport {
            status: ReachabilityStatus::NoGlobalIpv6Udp4000,
            global_ipv6_addrs,
            listen_port,
            detail: format!(
                "No global IPv6 address detected; forward UDP {listen_port} or use NAT punch."
            ),
        }
    } else {
        let joined: Vec<String> = global_ipv6_addrs.iter().map(ToString::to_string).collect();
        ReachabilityReport {
            status: ReachabilityStatus::Ipv6DirectReady,
            global_ipv6_addrs,
            listen_port,
            detail: format!("Global IPv6 ready on UDP {listen_port} ({}).", joined.join(", ")),
        }
    }
}

pub fn probe_reachability(listen_port: u16) -> ReachabilityReport {
    report_from_addrs(listen_port, detect_global_ipv6_addrs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_ipv6_ranges_accurately() {
        assert!(is_global_unicast_ipv6("2001:db8::1".parse().unwrap()));
        assert!(is_global_unicast_ipv6("2606:4700:4700::1111".parse().unwrap()));
        assert!(is_global_unicast_ipv6("3fff:ffff::1".parse().unwrap()));

        let non_global = [
            "::",
            "::1",
            "::ffff:192.0.2.1",
            "::ffff:203.0.113.10",
            "fe80::1",
            "febf::1",
            "fc00::1",
            "fd12:3456:789a::1",
            "ff02::1",
            "ff0e::1",
            "1fff::1",
            "4000::1",
        ];
        for raw in non_global {
            let ip: Ipv6Addr = raw.parse().unwrap();
            assert!(!is_global_unicast_ipv6(ip), "{raw} should not be global unicast");
        }
    }

    #[test]
    fn status_labels_and_report_formatting() {
        assert_eq!(ReachabilityStatus::Checking.label(), "Checking...");
        assert_eq!(ReachabilityStatus::Ipv6DirectReady.label(), "IPv6 Direct Ready");
        assert_eq!(ReachabilityStatus::Ipv4NatPunchReady.label(), "IPv4/NAT Punch Ready");
        assert_eq!(
            ReachabilityStatus::NoGlobalIpv6Udp4000.label(),
            "No Global IPv6 — UDP 4000 / Punch"
        );

        let none = report_from_addrs(4000, Vec::new());
        assert_eq!(none.status, ReachabilityStatus::NoGlobalIpv6Udp4000);
        assert_eq!(none.listen_port, 4000);
        assert!(none.detail.contains("4000"));

        let v6: Ipv6Addr = "2606:4700:4700::1111".parse().unwrap();
        let ready = report_from_addrs(4123, vec![v6, v6]);
        assert_eq!(ready.status, ReachabilityStatus::Ipv6DirectReady);
        assert_eq!(ready.global_ipv6_addrs, vec![v6]);
        assert!(ready.detail.contains("4123"));
        assert!(ready.detail.contains("2606:4700:4700::1111"));

        let live = probe_reachability(4000);
        assert_eq!(live.listen_port, 4000);
        assert!(!live.detail.is_empty());
        assert!(matches!(
            live.status,
            ReachabilityStatus::Ipv6DirectReady | ReachabilityStatus::NoGlobalIpv6Udp4000
        ));
    }
}
