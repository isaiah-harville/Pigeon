// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! A member's session confirming its relay capability to the core.

use std::sync::{Arc, Mutex};

use futures_util::FutureExt;
use pigeon_core::SigningKeypair;
use tokio::sync::Notify;

use crate::client::tests::coordinator::{Coordinator, create_group, group, order};
use crate::client::tests::{drain, paired};
use crate::event::{EventBody, GroupChange};
use crate::group_relay::connection::Connection;
use crate::group_relay::plan::Target;
use crate::group_relay::{Shared, session};
use crate::relay::{Connections, Update, Updates};
use crate::tasks::Tasks;
use crate::tls::{TlsRoots, client_config};

#[test]
fn a_change_released_by_confirming_the_relay_capability_wakes_the_host() {
    let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (mut alice, mut bob) = paired(a_dir.path(), b_dir.path());
    let key = SigningKeypair::from_seed(&[0x61; 32]);
    let (group_id, coordination_id) = create_group(&mut alice, &mut [&mut bob], &key);
    let mut coordinator = Coordinator {
        key,
        coordination_id,
        sequence: 0,
        head: [0; 32],
    };
    order(&mut coordinator, &mut [&mut alice, &mut bob], 0, "created");
    alice
        .rename_group(&hex::encode(group_id), "Swifts")
        .unwrap();
    order(&mut coordinator, &mut [&mut alice, &mut bob], 0, "renamed");
    let renamed = |body: &EventBody| matches!(body, EventBody::GroupChanged { change: GroupChange::Renamed { name }, .. } if name == "Swifts");
    assert!(
        !drain(&mut bob).iter().any(renamed),
        "the rename waits for the relay to accept Bob's new capability"
    );

    let group = group(&bob);
    let updates = Updates::default();
    let listener = updates.listen();
    let next = || listener.next().now_or_never().flatten();
    while next().is_some() {}
    let shared = Shared {
        client: Arc::new(Mutex::new(bob)),
        states: Connections::new(updates.clone()),
        updates,
        tasks: Tasks::default(),
        tls: client_config(&TlsRoots::WebPki).unwrap(),
        changed: Arc::new(Notify::new()),
        outbox: Arc::new(Notify::new()),
    };
    let mut connection = Connection::new(Target::of(&group).unwrap(), true);
    session::confirm_authorization(&mut connection, &shared).unwrap();

    let mut woken = false;
    while let Some(update) = next() {
        woken |= matches!(update, Update::EventsReady);
    }
    assert!(woken, "the host was not told the rename is ready");
    assert!(
        drain(&mut shared.client.lock().unwrap())
            .iter()
            .any(renamed)
    );
}
