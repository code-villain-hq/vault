//! Who may knock (PHONE-2), and where this Mac can be found.
//!
//! The phone's server is plain HTTP, so it is reachable only over Tailscale,
//! which encrypts the way. It is bound to this Mac's Tailscale addresses (and
//! loopback), not to every interface, and each caller's address is checked
//! again per request in case an interface changed under it. On a shared
//! network, a bearer token sent in the clear can be read, and a page served
//! in the clear can be changed to type into agents.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use serde::Serialize;

/// Tailscale's IPv6 range, fd7a:115c:a1e0::/48.
const TAILSCALE_V6: [u16; 3] = [0xfd7a, 0x115c, 0xa1e0];

/// Whether `ip` is one Tailscale gives its devices: 100.64.0.0/10, or its
/// IPv6 range. An IPv4 caller seen through an IPv6 socket is judged by its
/// IPv4 address.
pub fn is_tailscale(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            a == 100 && (64..128).contains(&b)
        }
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => is_tailscale(IpAddr::V4(v4)),
            None => v6.segments()[..3] == TAILSCALE_V6,
        },
    }
}

/// Whether a caller from `ip` may come in: Tailscale's addresses and this
/// Mac itself. Café Wi-Fi, a home LAN and the internet never.
pub fn admits(ip: IpAddr) -> bool {
    let ip = match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(IpAddr::V6(v6), IpAddr::V4),
        v4 => v4,
    };
    ip.is_loopback() || is_tailscale(ip)
}

/// One of this Mac's Tailscale addresses a phone could use.
#[derive(Debug, Clone, Serialize)]
pub struct Address {
    pub ip: String,
    /// The interface it is on: `utun4`.
    pub interface: String,
}

/// This Mac's Tailscale addresses, IPv4 first.
pub fn addresses() -> Vec<Address> {
    let mut found: Vec<(IpAddr, String)> = Vec::new();
    // Unset until getifaddrs fills it: a null placeholder read like a
    // pointer that might be dereferenced unchecked, to CodeQL as to a reader.
    let mut out = std::mem::MaybeUninit::<*mut libc::ifaddrs>::uninit();
    // SAFETY: getifaddrs fills `out` with a linked list it owns, freed
    // below with freeifaddrs; nothing is kept past that.
    if unsafe { libc::getifaddrs(out.as_mut_ptr()) } != 0 {
        return Vec::new();
    }
    // SAFETY: it returned 0, so it wrote the list's head (null when empty).
    let list = unsafe { out.assume_init() };
    let mut at = list;
    while !at.is_null() {
        // SAFETY: `at` is a node of the list getifaddrs returned.
        let ifa = unsafe { &*at };
        at = ifa.ifa_next;
        let up = ifa.ifa_flags & (libc::IFF_UP as u32) != 0;
        if !up || ifa.ifa_addr.is_null() {
            continue;
        }
        // SAFETY: checked non-null; the family says how to read it.
        let ip = match unsafe { (*ifa.ifa_addr).sa_family } as i32 {
            libc::AF_INET => {
                // SAFETY: an AF_INET address is a sockaddr_in.
                let sin = unsafe { &*(ifa.ifa_addr as *const libc::sockaddr_in) };
                IpAddr::V4(Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr)))
            }
            libc::AF_INET6 => {
                // SAFETY: an AF_INET6 address is a sockaddr_in6.
                let sin6 = unsafe { &*(ifa.ifa_addr as *const libc::sockaddr_in6) };
                IpAddr::V6(Ipv6Addr::from(sin6.sin6_addr.s6_addr))
            }
            _ => continue,
        };
        if !is_tailscale(ip) {
            continue;
        }
        // SAFETY: ifa_name is a NUL-terminated string owned by the list.
        let interface = unsafe { std::ffi::CStr::from_ptr(ifa.ifa_name) }.to_string_lossy().to_string();
        found.push((ip, interface));
    }
    // SAFETY: the list came from getifaddrs and is freed once.
    unsafe { libc::freeifaddrs(list) };
    found.sort_by_key(|(ip, interface)| (ip.is_ipv6(), interface.clone()));
    found.into_iter().map(|(ip, interface)| Address { ip: ip.to_string(), interface }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn only_tailscale_and_this_mac_get_in() {
        for caller in [
            "100.64.0.1",
            "100.101.102.103",
            "100.127.255.254",
            "fd7a:115c:a1e0::1",
            "fd7a:115c:a1e0:ab12::7",
            "127.0.0.1",
            "::1",
        ] {
            assert!(admits(ip(caller)), "{caller}");
        }
        // A café's or a home's Wi-Fi, other private ranges, the internet, and the edges of Tailscale's.
        for caller in [
            "192.168.8.23",
            "10.0.0.2",
            "172.16.4.1",
            "8.8.8.8",
            "100.63.255.255",
            "100.128.0.1",
            "169.254.1.1",
            "fd00::1",
            "fd7a:115c:a1e1::1",
            "fe80::1",
        ] {
            assert!(!admits(ip(caller)), "{caller}");
        }
    }

    #[test]
    fn an_ipv4_caller_seen_as_ipv6_is_judged_by_its_ipv4_address() {
        assert!(admits(ip("::ffff:100.101.102.103")));
        assert!(!admits(ip("::ffff:192.168.8.23")));
        assert!(!admits(ip("::ffff:8.8.8.8")));
    }

    #[test]
    fn this_macs_addresses_are_only_tailscale_ones() {
        for a in addresses() {
            assert!(is_tailscale(ip(&a.ip)), "{a:?}");
            assert!(!a.interface.is_empty(), "{a:?}");
        }
    }
}
