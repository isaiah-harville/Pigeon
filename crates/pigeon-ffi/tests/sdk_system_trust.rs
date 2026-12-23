// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! A relay whose certificate chains to a root the user installed on the
//! device. `scripts/system-trust-test.sh` runs this in a simulator it made,
//! first without the relay's root installed and then with it.

#![cfg(target_vendor = "apple")]

use std::time::{Duration, Instant};

use pigeon_ffi::sdk::{
    MessagingClient, MessagingConfig, MessagingError, RelayState, drain_mailbox_to_spool,
    probe_relay,
};

fn relay() -> String {
    std::env::var("PIGEON_SDK_RELAY_URL")
        .expect("PIGEON_SDK_RELAY_URL must name a relay; scripts/system-trust-test.sh sets it")
}

fn probe(url: String) -> Result<u32, MessagingError> {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(probe_relay(url, None))
        .map(|found| found.protocol)
}

fn assert_certificate_refused(url: String) {
    let refused = probe(url).unwrap_err();
    assert!(
        matches!(&refused, MessagingError::Relay { message } if message.starts_with("certificate refused: ")),
        "{refused:?}"
    );
}

#[test]
#[ignore = "needs a simulator; run scripts/system-trust-test.sh"]
fn a_relay_is_refused_while_its_root_is_not_installed() {
    assert_certificate_refused(relay());
}

#[test]
#[ignore = "needs a simulator; run scripts/system-trust-test.sh"]
fn an_installed_root_does_not_vouch_for_another_host() {
    assert_certificate_refused(relay().replace("localhost", "[::1]"));
}

#[test]
#[ignore = "needs a simulator; run scripts/system-trust-test.sh"]
fn a_relay_is_used_once_its_root_is_installed() {
    probe(relay()).unwrap();

    let home = tempfile::tempdir().unwrap();
    let config = MessagingConfig {
        storage_dir: home.path().join("ada").to_string_lossy().into_owned(),
        passphrase: "a passphrase".into(),
        relay_ca_file: None,
    };
    let ada = MessagingClient::create(config, "Ada".into(), vec![relay()]).unwrap();
    ada.start().unwrap();
    let started = Instant::now();
    while ada.relay_states().unwrap()[0].state != RelayState::Online {
        let states = ada.relay_states().unwrap();
        assert!(started.elapsed() < Duration::from_secs(20), "{states:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
    ada.stop();

    let wake = home.path().join("wake").to_string_lossy().into_owned();
    ada.write_wake_settings(wake.clone()).unwrap();
    let seed = ada.root_seed().unwrap();
    let extension = std::thread::spawn(move || drain_mailbox_to_spool(seed, wake, 10_000));
    let drained = extension.join().unwrap().unwrap().unwrap();
    assert_eq!(drained.unreachable, [""; 0]);
}
