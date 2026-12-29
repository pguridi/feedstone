//! Decides which IP addresses may be contacted.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use url::{Host, Url};

/// Whether an address belongs to the public internet, and not to this computer, the home network
/// or a range with a special purpose.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => is_public_v4(ip),
        IpAddr::V6(ip) => is_public_v6(ip),
    }
}

/// Whether an address in a link is an IP address that is not public. A name can still lead to one,
/// which only DNS can tell.
pub(crate) fn is_private_ip(host: &Host<&str>) -> bool {
    written_ip(host).is_some_and(|ip| !is_public(ip))
}

/// The IP address that stands in a link itself. The client never asks the resolver about it.
pub(super) fn written_ip(host: &Host<&str>) -> Option<IpAddr> {
    match *host {
        Host::Domain(_) => None,
        Host::Ipv4(ip) => Some(ip.into()),
        Host::Ipv6(ip) => Some(ip.into()),
    }
}

/// Whether an address belongs to this computer or the home network, so that a password may go there
/// without encryption. Less than what is not public: 6to4 and Teredo, for example, are not, but lead
/// over the internet to somebody.
pub(super) fn is_local(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => {
            // The last one is used by carriers, and by private networks such as Tailscale.
            let is_shared = matches!(ip.octets(), [100, 64..=127, ..]);
            ip.is_loopback() || ip.is_private() || ip.is_link_local() || is_shared
        }
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local(),
    }
}

/// Everything except the ranges IANA reserves for special purposes.
fn is_public_v4(ip: Ipv4Addr) -> bool {
    !matches!(
        ip.octets(),
        [0 | 10 | 127, ..]
            | [100, 64..=127, ..]
            | [169, 254, ..]
            | [172, 16..=31, ..]
            | [192, 0, 0 | 2, _]
            | [192, 88, 99, _]
            | [192, 168, ..]
            | [198, 18 | 19, ..]
            | [198, 51, 100, _]
            | [203, 0, 113, _]
            | [224..=255, ..]
    )
}

/// Only the range in use on the internet, without its special parts. An address that carries an
/// IPv4 address is as public as the one it carries.
fn is_public_v6(ip: Ipv6Addr) -> bool {
    match ip.segments() {
        // IPv4-mapped, and the translation prefix of networks that only have IPv6.
        [0, 0, 0, 0, 0, 0xffff, ..] | [0x64, 0xff9b, 0, 0, 0, 0, ..] => {
            let [.., a, b, c, d] = ip.octets();
            is_public_v4(Ipv4Addr::new(a, b, c, d))
        }
        // Protocol assignments and Teredo, documentation, 6to4, documentation.
        [0x2001, 0..=0x1ff | 0xdb8, ..] | [0x2002, ..] | [0x3fff, 0..=0xfff, ..] => false,
        [first, ..] => (0x2000..=0x3fff).contains(&first),
    }
}

/// Whether this is the same place with `https` instead of `http`. The port may be the same one, or that of
/// `https`.
pub(crate) fn is_upgrade(old: &Url, new: &Url) -> bool {
    old.scheme() == "http"
        && new.scheme() == "https"
        && old.host() == new.host()
        && (new.port().is_none() || new.port() == old.port())
        && old.path() == new.path()
}
