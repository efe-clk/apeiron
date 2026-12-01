//! Devices that serve a repository are found on the local network by those
//! holding its key, and only by them (SYNC.md §7.1).

use std::time::Duration;

use apeiron_server::discover::{announce, find};

/// A tag that depends on the repository and the value, as
/// `Repository::peer_token` does with the repository's key.
fn tag(key: &'static str) -> impl Fn(&str) -> Result<String, apeiron::Error> {
    move |n| Ok(format!("{key}{n}{}", "0".repeat(32)))
}

#[test]
fn a_device_is_found_by_those_with_the_key() {
    let fingerprint = format!("{:064x}", std::process::id());
    let loopback = "127.0.0.1:7865".parse().unwrap();
    assert!(
        announce("desk", loopback, &fingerprint, tag("ours"))
            .unwrap()
            .is_none(),
        "a server only this computer reaches is not announced"
    );
    let Ok(Some(_announced)) = announce(
        "desk",
        "0.0.0.0:7865".parse().unwrap(),
        &fingerprint,
        tag("ours"),
    ) else {
        eprintln!("skipped: no multicast DNS here");
        return;
    };
    let found = find(Duration::from_secs(3), tag("ours")).unwrap();
    let Some(device) = found.iter().find(|f| f.fingerprint == fingerprint) else {
        eprintln!("skipped: multicast does not come back on this network");
        return;
    };
    assert_eq!(device.port, 7865);
    assert!(device.url().starts_with("peer://"));
    assert!(device.url().ends_with(&format!(":7865#{fingerprint}")));
    let others = find(Duration::from_secs(2), tag("theirs")).unwrap();
    assert!(others.iter().all(|f| f.fingerprint != fingerprint));
}
