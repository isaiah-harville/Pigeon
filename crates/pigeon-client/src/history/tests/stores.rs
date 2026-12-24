// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! A store that changes hands, that the person empties, or that is slow.

use super::*;

const OTHER_ACCOUNT: u8 = 9;

fn refused(device: &mut Device) -> HistoryError {
    device.try_sync().unwrap_err()
}

#[test]
fn another_accounts_store_gets_nothing_until_the_host_restarts() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "old");
    phone.sync();
    phone.store.replace(Vec::new());
    *phone.store.owner.lock().unwrap() = OTHER_ACCOUNT;
    phone.gets(ALICE, member(ALICE), "2", "new");
    for _ in 0..2 {
        assert!(matches!(refused(&mut phone), HistoryError::OtherOwner));
    }
    assert!(phone.store.entries().is_empty());

    phone.syncer().restart().unwrap();
    phone.sync();
    assert_eq!(phone.store.entries().len(), 2);
}

#[test]
fn going_back_to_the_first_account_goes_on_as_before() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "old");
    phone.sync();
    *phone.store.owner.lock().unwrap() = OTHER_ACCOUNT;
    refused(&mut phone);
    *phone.store.owner.lock().unwrap() = 0;
    phone.gets(ALICE, member(ALICE), "2", "new");
    phone.sync();
    assert_eq!(phone.store.entries().len(), 2);
}

#[test]
fn deletions_meant_for_one_account_leave_the_next_ones_store_alone() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "deleted");
    phone.sync();
    phone.history.delete_all(phone.now + 10 * MINUTE).unwrap();

    let mut tablet = Device::first();
    *tablet.store.owner.lock().unwrap() = OTHER_ACCOUNT;
    tablet.gets(BOB, member(BOB), "2", "the other account's");
    tablet.sync();

    phone.store = tablet.store.clone();
    phone.keys = tablet.keys.on_another_device();
    phone.keys.arrive();
    assert!(matches!(refused(&mut phone), HistoryError::OtherOwner));
    phone.syncer().restart().unwrap();
    phone.sync();
    assert_eq!(phone.lines(BOB), ["the other account's"]);
    assert!(phone.lines(ALICE).is_empty());
    tablet.sync();
    assert_eq!(tablet.lines(BOB), ["the other account's"]);
}

#[test]
fn an_emptied_store_stays_empty_until_the_host_restarts() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "kept on the phone");
    phone.sync();
    phone.store.replace(Vec::new());
    *phone.store.erased.lock().unwrap() = true;
    phone.gets(ALICE, member(ALICE), "2", "new");
    for _ in 0..2 {
        assert!(matches!(
            refused(&mut phone),
            HistoryError::Store(HistoryStoreError::Erased)
        ));
    }
    assert_eq!(phone.lines(ALICE), ["kept on the phone", "new"]);
    phone.syncer().restart().unwrap();
    phone.sync();
    assert_eq!(phone.store.entries().len(), 2);
}

#[test]
fn everything_deleted_before_a_restart_is_not_sent_by_it() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "secret");
    phone.sync();
    phone.store.replace(Vec::new());
    *phone.store.erased.lock().unwrap() = true;
    phone.history.delete_all(phone.now).unwrap();
    phone.syncer().restart().unwrap();
    while phone.sync().more {}
    phone.gets(ALICE, member(ALICE), "2", "after");
    phone.sync();
    let mut tablet = Device::beside(&phone, 2);
    tablet.sync();
    assert_eq!(tablet.lines(ALICE), ["after"]);
}

/// A history that others use between the steps of a sync.
struct Shared(Arc<Mutex<Device>>);

impl Lend for Shared {
    type Error = HistoryError;

    fn step<T>(
        &mut self,
        step: impl FnOnce(&mut History) -> Result<T, HistoryError>,
    ) -> Result<T, HistoryError> {
        step(&mut self.0.lock().unwrap().history)
    }

    fn failed(error: HistoryError) -> HistoryError {
        error
    }
}

/// Runs `meanwhile` while the store takes the phone's entries, then syncs until
/// nothing is left to send.
fn sync_while(phone: Device, meanwhile: impl FnOnce(&mut Device) + Send + 'static) -> Device {
    let (keys, store, now) = (phone.keys.clone(), phone.store.clone(), phone.now);
    let phone = Arc::new(Mutex::new(phone));
    let other = phone.clone();
    let meanwhile = move || meanwhile(&mut other.try_lock().expect("the history is not held"));
    *store.during_put.lock().unwrap() = Some(Box::new(meanwhile));
    let mut lent = Shared(phone.clone());
    for _ in 0..3 {
        Syncer {
            lent: &mut lent,
            keys: KeyRing::Shared(&keys),
            store: &store,
        }
        .sync(now)
        .unwrap();
    }
    drop(lent);
    let Ok(phone) = Arc::try_unwrap(phone) else {
        panic!("still lent");
    };
    phone.into_inner().unwrap()
}

#[test]
fn a_message_deleted_while_it_is_sent_leaves_the_store() {
    let mut phone = Device::first();
    let message = phone.gets(ALICE, member(ALICE), "1", "secret");
    let phone = sync_while(phone, move |phone| {
        phone.history.delete_for_me(&message).unwrap();
    });
    let mut tablet = Device::beside(&phone, 2);
    tablet.sync();
    assert!(tablet.lines(ALICE).is_empty());
    assert_eq!(phone.store.entries().len(), 1, "only the marker");
}

#[test]
fn a_read_mark_that_moves_while_it_is_sent_is_sent_again() {
    let mut phone = Device::first();
    let first = phone.gets(ALICE, member(ALICE), "1", "one");
    let second = phone.gets(ALICE, member(ALICE), "2", "two");
    phone.history.mark_read([first]).unwrap();
    let phone = sync_while(phone, move |phone| {
        phone.history.mark_read([second]).unwrap();
    });
    let mut tablet = Device::beside(&phone, 2);
    tablet.sync();
    let read = |device: &Device| device.history.read_up_to_ms(&chat_with(ALICE)).unwrap();
    assert!(read(&phone).is_some());
    assert_eq!(read(&tablet), read(&phone));
}

#[test]
fn everything_deleted_while_a_sync_runs_is_gone_afterwards() {
    let mut phone = Device::first();
    phone.gets(ALICE, member(ALICE), "1", "secret");
    let phone = sync_while(phone, |phone| {
        phone.history.delete_all(phone.now).unwrap();
    });
    let mut tablet = Device::beside(&phone, 2);
    tablet.sync();
    assert!(tablet.lines(ALICE).is_empty());
    assert!(phone.lines(ALICE).is_empty());
}
