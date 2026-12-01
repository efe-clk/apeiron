//! Finding the devices that serve a repository on the local network
//! (SYNC.md §7.1), with multicast DNS: `apeiron peer serve` announces a
//! service `_apeiron._tcp`, and `apeiron peer find` asks for them.
//!
//! The announcement names no repository. It holds the device's fingerprint,
//! a random value and a tag that only a holder of the repository's data key
//! can make from that value, so a device finds its own repository's peers,
//! and announcements on two networks cannot be tied together.

use std::net::IpAddr;
use std::time::{Duration, Instant};

use apeiron::{Error, ErrorKind};
use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};

/// The service type announced.
pub const SERVICE: &str = "_apeiron._tcp.local.";

fn mdns_error(e: mdns_sd::Error) -> Error {
    Error::new(ErrorKind::Io, format!("multicast DNS: {e}"))
}

/// A device that serves its repository, found on the network.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// The name it announced, usually its host name.
    pub name: String,
    pub address: IpAddr,
    pub port: u16,
    pub fingerprint: String,
}

impl Found {
    /// Its address as a remote (SYNC.md §7).
    pub fn url(&self) -> String {
        match self.address {
            IpAddr::V4(ip) => format!("peer://{ip}:{}#{}", self.port, self.fingerprint),
            IpAddr::V6(ip) => format!("peer://[{ip}]:{}#{}", self.port, self.fingerprint),
        }
    }
}

/// An announcement on the network; it ends when dropped.
pub struct Announcement {
    daemon: ServiceDaemon,
}

impl Drop for Announcement {
    fn drop(&mut self) {
        let _ = self.daemon.shutdown();
    }
}

/// A random value for an announcement: 16 hex characters.
fn nonce() -> Result<String, Error> {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes)
        .map_err(|e| Error::new(ErrorKind::Internal, format!("random bytes: {e}")))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Announces the device serving on `listen`: every address of this
/// computer when it listens on all of them, else that one. `tag` makes the
/// tag of a random value with the repository's key, as
/// `Repository::peer_token` does. A server only this computer reaches is
/// not announced: `None`.
pub fn announce(
    name: &str,
    listen: std::net::SocketAddr,
    fingerprint: &str,
    tag: impl Fn(&str) -> Result<String, Error>,
) -> Result<Option<Announcement>, Error> {
    if listen.ip().is_loopback() {
        return Ok(None);
    }
    let daemon = ServiceDaemon::new().map_err(mdns_error)?;
    let nonce = nonce()?;
    let tag = tag(&nonce)?;
    let host = format!("{}.local.", host_label(name));
    let instance = format!("{name} {}", fingerprint.get(..8).unwrap_or(fingerprint));
    let properties = [
        ("fp", fingerprint),
        ("n", nonce.as_str()),
        ("t", tag.get(..32).unwrap_or(&tag)),
    ];
    let info = if listen.ip().is_unspecified() {
        ServiceInfo::new(
            SERVICE,
            &instance,
            &host,
            "",
            listen.port(),
            &properties[..],
        )
        .map_err(mdns_error)?
        .enable_addr_auto()
    } else {
        ServiceInfo::new(
            SERVICE,
            &instance,
            &host,
            listen.ip(),
            listen.port(),
            &properties[..],
        )
        .map_err(mdns_error)?
    };
    daemon.register(info).map_err(mdns_error)?;
    Ok(Some(Announcement { daemon }))
}

/// A host name as one DNS label: letters, digits and `-`.
fn host_label(name: &str) -> String {
    let label: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .take(63)
        .collect();
    if label.is_empty() {
        "apeiron".to_owned()
    } else {
        label
    }
}

/// Asks the network for `wait` and gives the devices whose tag `tag` makes
/// too: those that serve the same repository.
pub fn find(
    wait: Duration,
    tag: impl Fn(&str) -> Result<String, Error>,
) -> Result<Vec<Found>, Error> {
    let daemon = ServiceDaemon::new().map_err(mdns_error)?;
    let events = daemon.browse(SERVICE).map_err(mdns_error)?;
    let until = Instant::now() + wait;
    let mut found: Vec<Found> = Vec::new();
    while let Some(left) = until.checked_duration_since(Instant::now()) {
        let Ok(event) = events.recv_timeout(left) else {
            break;
        };
        let ServiceEvent::ServiceResolved(service) = event else {
            continue;
        };
        let (Some(fingerprint), Some(nonce), Some(given)) = (
            service.get_property_val_str("fp"),
            service.get_property_val_str("n"),
            service.get_property_val_str("t"),
        ) else {
            continue;
        };
        let wanted = tag(nonce)?;
        if wanted.get(..32) != Some(given) {
            continue;
        }
        // IPv4 first: it works on more networks without a scope.
        let mut addresses: Vec<IpAddr> = service
            .get_addresses()
            .iter()
            .map(|a| a.to_ip_addr())
            .collect();
        addresses.sort_by_key(|a| (a.is_ipv6(), a.is_loopback(), *a));
        let Some(address) = addresses.first().copied() else {
            continue;
        };
        let name = service
            .get_fullname()
            .strip_suffix(&format!(".{SERVICE}"))
            .unwrap_or(service.get_fullname())
            .to_owned();
        if !found.iter().any(|f| f.fingerprint == fingerprint) {
            found.push(Found {
                name,
                address,
                port: service.get_port(),
                fingerprint: fingerprint.to_owned(),
            });
        }
    }
    let _ = daemon.shutdown();
    found.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_names_become_one_label() {
        assert_eq!(host_label("ayse's laptop"), "ayse-s-laptop");
        assert_eq!(host_label(""), "apeiron");
        let found = Found {
            name: "desk".to_owned(),
            address: "fe80::1".parse().unwrap(),
            port: 7865,
            fingerprint: "ab".to_owned(),
        };
        assert_eq!(found.url(), "peer://[fe80::1]:7865#ab");
    }
}
