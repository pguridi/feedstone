//! Decides which addresses may be contacted.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use url::{Host, Url};

use super::is_web;
use crate::opml::web_address;

/// The longest address of a server, in bytes, so that a question can show it whole.
const MAX_SERVER: usize = 500;

/// Reads the address of a server as the user types it. A slash at the end makes no other address. What it
/// must not have, such as a login, [`Reach`] checks.
pub fn server_address(text: &str) -> Result<Url, AddressError> {
    let mut address = web_address(text).ok_or(AddressError::BadAddress)?;
    let path = address.path().trim_end_matches('/').to_owned();
    address.set_path(&path);
    let is_short = address.as_str().len() <= MAX_SERVER;
    is_short.then_some(address).ok_or(AddressError::BadAddress)
}

/// The address below this one that ends like this. `None` when it does already.
pub(crate) fn with_ending(address: &Url, ending: &str) -> Option<Url> {
    let path = address.path().trim_end_matches('/');
    let is_there = path.ends_with(ending);
    let mut below = address.clone();
    below.set_path(&format!("{path}{ending}"));
    (!is_there).then_some(below)
}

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
fn written_ip(host: &Host<&str>) -> Option<IpAddr> {
    match *host {
        Host::Domain(_) => None,
        Host::Ipv4(ip) => Some(ip.into()),
        Host::Ipv6(ip) => Some(ip.into()),
    }
}

/// Whether an address belongs to this computer or the home network, so that a password may go there
/// without encryption. Less than what is not public: 6to4 and Teredo, for example, are not, but lead
/// over the internet to somebody.
fn is_local(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => {
            // The last one is used by carriers, and by private networks such as Tailscale.
            let is_shared = matches!(ip.octets(), [100, 64..=127, ..]);
            ip.is_loopback() || ip.is_private() || ip.is_link_local() || is_shared
        }
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local(),
    }
}

/// Whether an IP address may be contacted.
type Allowed = fn(IpAddr) -> bool;

/// Where a server may be that the user confirmed, and that gets a password or a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    /// Only with `https` and at public addresses.
    Public,
    /// With `http` only at addresses at home. With `https` anywhere, because the certificate proves who
    /// it is, wherever it answers from.
    Home,
    /// Only at a loopback address, also with `https`, so that what is sent does not leave this computer.
    ThisComputer,
}

/// Why nobody is asked at an address.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AddressError {
    /// Not http or https, or with a login, a query or a fragment.
    #[error("not the address of a server")]
    BadAddress,
    #[error("only https is allowed on the internet")]
    NeedsHttps,
    /// It is an IP address outside of the [`Reach`].
    #[error("address is not allowed")]
    Blocked,
}

impl Reach {
    /// Where the server of the user at this address is, when it is known whether its name leads to a private network.
    /// Only what never leads elsewhere counts as this computer, because what goes there needs no permission.
    pub fn of(address: &Url, is_home: bool) -> Reach {
        let is_this_computer = match address.host() {
            Some(Host::Domain(name)) => {
                let name = name.strip_suffix('.').unwrap_or(name);
                name == "localhost" || name.ends_with(".localhost")
            }
            Some(host) => written_ip(&host).is_some_and(is_this_computer),
            None => false,
        };
        match (is_this_computer, is_home) {
            (true, _) => Reach::ThisComputer,
            (false, true) => Reach::Home,
            (false, false) => Reach::Public,
        }
    }

    /// Checks the address of a server, and gives the IP addresses that its name may lead to. `None` means
    /// any.
    pub(super) fn check(self, address: &Url) -> Result<Option<Allowed>, AddressError> {
        let has_login = !address.username().is_empty() || address.password().is_some();
        let has_more = address.query().is_some() || address.fragment().is_some();
        if !is_web(address) || has_login || has_more {
            return Err(AddressError::BadAddress);
        }
        let is_encrypted = address.scheme() == "https";
        let is_allowed: Option<Allowed> = match self {
            Reach::Public if !is_encrypted => return Err(AddressError::NeedsHttps),
            Reach::Public => Some(is_public),
            Reach::Home if is_encrypted => None,
            Reach::Home => Some(is_local),
            Reach::ThisComputer => Some(is_this_computer),
        };
        let host = address.host().ok_or(AddressError::BadAddress)?;
        // The resolver is never asked about it.
        if let (Some(is_allowed), Some(ip)) = (is_allowed, written_ip(&host))
            && !is_allowed(ip)
        {
            return Err(AddressError::Blocked);
        }
        Ok(is_allowed)
    }
}

/// The address of a request below that of a server. Only plain names pass, so nothing in a path can lead
/// out of it: no dots, no signs that a server might decode, and no empty part.
pub(super) fn below(address: &Url, path: &str) -> Option<Url> {
    let is_name = |part: &str| !part.is_empty() && part.bytes().all(is_plain);
    if !path.strip_prefix('/')?.split('/').all(is_name) {
        return None;
    }
    let base = address.path();
    let base = base.strip_suffix('/').unwrap_or(base);
    let mut url = address.clone();
    url.set_path(&format!("{base}{path}"));
    Some(url)
}

/// Like [`below`], but the path can have a query of plain names and values.
pub(super) fn below_with_query(address: &Url, path: &str) -> Option<Url> {
    let Some((path, query)) = path.split_once('?') else {
        return below(address, path);
    };
    let is_fit = |c| is_plain(c) || matches!(c, b'=' | b'&');
    if query.is_empty() || !query.bytes().all(is_fit) {
        return None;
    }
    let mut url = below(address, path)?;
    url.set_query(Some(query));
    Some(url)
}

/// A character that means nothing in an address, however it is written.
fn is_plain(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')
}

fn is_this_computer(ip: IpAddr) -> bool {
    ip.to_canonical().is_loopback()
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
