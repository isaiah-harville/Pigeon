// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Old messages go to a new device only after the user approves that device.

use std::collections::HashMap;

use pigeon_core::MemberId;

use super::devices::Devices;
use super::history::{recorded, with_history};
use super::*;
use crate::attachment::tests::{Relay, Relays};
use crate::client::approval::{ApprovalStatus, DeviceApproval};
use crate::event::{HistoryDirection, HistoryTransfer, PersonEvent};
use crate::history::{Conversation, HistoryBody};
use crate::relay::handover::Courier;

pub(super) const PHONE: usize = 0;
pub(super) const BOB: usize = 1;
/// The first device that joins later.
pub(super) const TABLET: usize = 2;

/// Alice's phone with a chat with Bob, and the relay that stores bundles.
pub(super) struct Home {
    pub(super) devices: Devices,
    pub(super) relays: Relays,
    /// When each of Alice's devices was added, by index.
    added: HashMap<usize, u64>,
    version: u64,
}

impl Home {
    pub(super) fn new() -> Self {
        let mut devices = Devices::of(&["alice", "bob"]);
        with_history(devices.at(PHONE));
        let bob = super::devices::person("bob");
        let alice = super::devices::person("alice");
        devices.at(PHONE).add_person(&bob).unwrap();
        devices.at(BOB).add_person(&alice).unwrap();
        devices.settle();
        let mut home = Self {
            devices,
            relays: Relays::default().with("wss://relay.example/ws", Relay::default()),
            added: HashMap::from([(PHONE, 1)]),
            version: 1,
        };
        home.say(BOB, "from Bob");
        home.say(PHONE, "from Alice");
        home
    }

    pub(super) fn say(&mut self, from: usize, text: &str) {
        let to = if from == BOB { "alice" } else { "bob" };
        let to = super::devices::person(to);
        self.devices
            .at(from)
            .send_message(&to, &text.into(), None, None)
            .unwrap();
        self.devices.settle();
    }

    /// A new device that keeps history, which nobody listed yet.
    pub(super) fn open(&mut self) -> usize {
        let index = self.devices.join("alice");
        with_history(self.devices.at(index));
        let bob = self.devices.list_of("bob", 1, |_| 1, |_| true);
        self.devices.at(index).apply_device_list(&bob).unwrap();
        index
    }

    /// Hands everyone a list with Alice's `devices`, those new to it added now.
    pub(super) fn list(&mut self, devices: &[usize]) {
        self.version += 1;
        for device in devices {
            self.added.entry(*device).or_insert(self.version);
        }
        let list = self.devices.list_of(
            "alice",
            self.version,
            |device| self.added[&device],
            |device| devices.contains(&device),
        );
        self.devices.publish(&list);
    }

    /// Takes `device` off the list and forgets when it was added.
    pub(super) fn unlist(&mut self, device: usize, left: &[usize]) {
        self.added.remove(&device);
        self.list(left);
    }

    pub(super) fn ask(&mut self, device: usize) {
        let bob = super::devices::person("bob");
        self.devices.at(device).add_person(&bob).unwrap();
        let asked = self.devices.at(device);
        asked
            .ask_for_old_messages("Sam's tablet", "Tablet")
            .unwrap();
        self.devices.settle();
    }

    pub(super) fn id(&self, device: usize) -> MemberId {
        MemberId::from_bytes(&hex::decode(self.devices.id(device)).unwrap()).unwrap()
    }

    pub(super) fn prompts(&mut self, on: usize) -> Vec<DeviceApproval> {
        self.devices.at(on).pending_approvals().unwrap()
    }

    pub(super) fn code_on(&mut self, new: usize, older: usize) -> Option<String> {
        let older = self.id(older);
        let codes = self.devices.at(new).history_codes().unwrap();
        codes.into_iter().find(|code| code.device == older)?.code
    }

    /// The user compares the codes and approves, as a host would do it.
    pub(super) fn approve(&mut self, on: usize, new: usize) {
        let id = self.id(new);
        let prompts = self.prompts(on);
        let prompt = prompts.iter().find(|prompt| prompt.device == id);
        let code = prompt.expect("a prompt").code.clone().expect("a code");
        assert_eq!(self.code_on(new, on), Some(code.clone()));
        self.devices.at(on).approve_history(&id, &code).unwrap();
    }

    /// Lets `device` move what it can move now, once.
    pub(super) fn carry(&mut self, device: usize) -> usize {
        let client = Arc::new(std::sync::Mutex::new(self.devices.take(device)));
        let courier = Courier {
            client: client.clone(),
            relays: self.relays.clone(),
        };
        let runtime = tokio::runtime::Builder::new_current_thread().build();
        let moved = runtime.unwrap().block_on(courier.carry_all()).unwrap();
        drop(courier);
        let client = Arc::into_inner(client).unwrap().into_inner().unwrap();
        self.devices.put(device, client);
        moved
    }

    /// Moves everything there is to move.
    pub(super) fn sync(&mut self) {
        for _ in 0..40 {
            let mut moved = 0;
            for device in 0..self.devices.len() {
                moved += self.carry(device);
                self.devices.settle();
            }
            if moved == 0 {
                return;
            }
        }
        panic!("the sync never ended");
    }

    pub(super) fn chat(&mut self, device: usize) -> Vec<(bool, String)> {
        let bob = Conversation::Direct(super::devices::person("bob"));
        let history = self.devices.at(device).history().unwrap();
        let messages = history.messages(&bob, None, 1_000).unwrap();
        let text = |body: &HistoryBody| match body {
            HistoryBody::Text { text, .. } => text.clone(),
            _ => "-".into(),
        };
        messages
            .iter()
            .map(|message| (message.mine, text(&message.body)))
            .collect()
    }

    pub(super) fn blobs(&self) -> usize {
        self.relays
            .relay("wss://relay.example/ws", |relay| relay.blobs.len())
    }

    pub(super) fn reopen(&mut self, device: usize) {
        self.devices.reopen(device);
        with_history(self.devices.at(device));
    }

    pub(super) fn news(&mut self, device: usize) -> Vec<PersonEvent> {
        let events = self.devices.events(device).into_iter();
        events
            .filter_map(|event| match event {
                EventBody::Person(event) => Some(event),
                _ => None,
            })
            .filter(|event| {
                !matches!(
                    event,
                    PersonEvent::DevicesChanged { .. }
                        | PersonEvent::OwnDevice { .. }
                        | PersonEvent::DeviceListWanted { .. }
                        | PersonEvent::ConversationRenamed { .. }
                )
            })
            .collect()
    }
}

/// Alice's tablet is listed and asked the phone.
pub(super) fn asked() -> Home {
    let mut home = Home::new();
    let tablet = home.open();
    assert_eq!(tablet, TABLET);
    home.list(&[PHONE, TABLET]);
    home.ask(TABLET);
    home
}

pub(super) fn all() -> Vec<(bool, String)> {
    vec![recorded(false, "from Bob"), recorded(true, "from Alice")]
}

#[test]
fn an_approved_device_gets_the_old_messages() {
    let mut home = asked();
    let device = home.devices.id(TABLET);
    let wanted = PersonEvent::HistoryApprovalWanted {
        device: device.clone(),
    };
    assert_eq!(home.news(PHONE), [wanted]);
    let phone = home.devices.id(PHONE);
    let ready = PersonEvent::HistoryCodeReady {
        device: phone.clone(),
    };
    assert_eq!(home.news(TABLET), [ready]);
    let prompt = home.prompts(PHONE).remove(0);
    assert_eq!(
        (prompt.name.as_str(), prompt.model.as_str(), prompt.status),
        ("Sam's tablet", "Tablet", ApprovalStatus::Waiting)
    );

    home.approve(PHONE, TABLET);
    home.sync();
    assert_eq!(home.chat(TABLET), all());
    assert!(home.prompts(PHONE).is_empty());
    let done = |device: String, direction| {
        PersonEvent::HistoryTransferred(HistoryTransfer {
            device,
            direction,
            messages: 2,
            is_finished: true,
        })
    };
    let sent = done(device, HistoryDirection::Sending);
    assert_eq!(home.news(PHONE).last(), Some(&sent));
    let received = done(phone, HistoryDirection::Receiving);
    assert_eq!(home.news(TABLET).last(), Some(&received));
}

#[test]
fn a_device_that_is_not_approved_gets_new_messages_and_no_old_ones() {
    for is_declined in [false, true] {
        let mut home = asked();
        if is_declined {
            let id = home.id(TABLET);
            home.devices.at(PHONE).decline_history(&id).unwrap();
        }
        home.say(BOB, "after");
        home.sync();
        assert_eq!(home.chat(TABLET), [recorded(false, "after")]);
        assert_eq!(home.blobs(), 0);
        assert!(home
            .devices
            .at(PHONE)
            .history_transfers()
            .unwrap()
            .is_empty());
        let status = home.prompts(PHONE)[0].status;
        let expected = if is_declined {
            ApprovalStatus::NotNow
        } else {
            ApprovalStatus::Waiting
        };
        assert_eq!(status, expected);
    }
}

/// Carries what waits on `from` for `to`, and returns the notes about old
/// messages in it.
pub(super) fn overhear(home: &mut Home, from: usize, to: usize) -> Vec<proto::history_note::Body> {
    let mailbox = home.devices.at(to).mailbox_address();
    let mut heard = Vec::new();
    for deposit in home.devices.at(from).pending_deposits().unwrap() {
        if deposit.recipient != mailbox {
            continue;
        }
        home.devices.at(from).deposit_confirmed(&deposit.item_id);
        let to = home.devices.at(to);
        to.receive(&decode(&deposit));
        for event in to.snapshot().unwrap().pending_events {
            if let Some(proto::app_event::Body::DeviceNoteReceived(note)) = event.body {
                heard.extend(note.history.and_then(|history| history.body));
            }
        }
        drain(to);
    }
    heard
}

#[test]
fn before_an_approval_the_older_device_sends_nothing_but_random_bytes() {
    let mut home = Home::new();
    home.open();
    home.list(&[PHONE, TABLET]);
    let tablet = home.devices.at(TABLET);
    tablet.ask_for_old_messages("Tablet", "Tablet").unwrap();
    let mut heard = Vec::new();
    for _ in 0..6 {
        overhear(&mut home, TABLET, PHONE);
        heard.extend(overhear(&mut home, PHONE, TABLET));
        home.carry(PHONE);
    }
    assert!(home.code_on(TABLET, PHONE).is_some());
    let [proto::history_note::Body::Challenge(nonce)] = heard.as_slice() else {
        panic!("only one challenge leaves before the approval, not {heard:?}");
    };
    assert_eq!(nonce.len(), 32);
}

#[test]
fn an_approval_needs_the_code_that_the_user_saw() {
    let mut home = asked();
    let id = home.id(TABLET);
    let refused = home
        .devices
        .at(PHONE)
        .approve_history(&id, "1000 1000 1000");
    assert!(matches!(refused, Err(ClientError::NotAllowed(_))));
    let refused = home.devices.at(PHONE).approve_history(&id, "");
    assert!(matches!(refused, Err(ClientError::NotAllowed(_))));
    home.sync();
    assert!(home.chat(TABLET).is_empty());
}

#[test]
fn a_device_without_a_code_cannot_be_approved() {
    let mut home = Home::new();
    home.open();
    home.list(&[PHONE, TABLET]);
    home.say(PHONE, "the two devices have a chat");
    let tablet = home.devices.at(TABLET);
    tablet.ask_for_old_messages("Tablet", "Tablet").unwrap();
    home.devices.unreachable.insert(TABLET);
    home.devices.settle();
    let prompt = home.prompts(PHONE).remove(0);
    assert_eq!(prompt.code, None);
    assert!(home.news(PHONE).is_empty(), "nothing to ask the user yet");
    let refused = home.devices.at(PHONE).approve_history(&prompt.device, "");
    assert!(matches!(refused, Err(ClientError::NotAllowed(_))));
}

#[test]
fn a_ghost_beside_the_real_device_shows_another_code_and_gets_nothing() {
    let mut home = Home::new();
    let (tablet, ghost) = (home.open(), home.open());
    home.list(&[PHONE, tablet, ghost]);
    home.ask(tablet);
    home.ask(ghost);
    let prompts = home.prompts(PHONE);
    assert_eq!(prompts.len(), 2);
    assert_eq!(prompts[0].name, prompts[1].name);
    assert_ne!(prompts[0].code, prompts[1].code);

    home.approve(PHONE, tablet);
    home.sync();
    assert_eq!(home.chat(tablet), all());
    assert!(home.chat(ghost).is_empty());
    let id = home.id(ghost);
    let code = home.code_on(tablet, PHONE).unwrap_or_default();
    assert!(home.devices.at(PHONE).approve_history(&id, &code).is_err());
}

#[test]
fn a_device_swapped_in_for_an_approved_one_gets_nothing() {
    let mut home = asked();
    let ghost = home.open();
    home.approve(PHONE, TABLET);
    home.unlist(TABLET, &[PHONE, ghost]);
    home.ask(ghost);
    home.sync();
    assert!(home.chat(ghost).is_empty());
    assert!(home.chat(TABLET).is_empty());
    assert_eq!(home.blobs(), 0);
    assert_eq!(home.prompts(PHONE).len(), 1, "the ghost waits");
}

#[test]
fn a_device_that_is_listed_again_needs_a_new_approval() {
    let mut home = asked();
    let before = home.code_on(TABLET, PHONE);
    home.approve(PHONE, TABLET);
    home.unlist(TABLET, &[PHONE]);
    home.list(&[PHONE, TABLET]);
    home.sync();
    assert!(home.chat(TABLET).is_empty());
    assert_eq!(home.blobs(), 0);

    // The phone let go of its chat with the tablet and opens another.
    home.say(PHONE, "after");
    home.ask(TABLET);
    let after = home.code_on(TABLET, PHONE);
    assert!(after.is_some() && after != before);
    home.approve(PHONE, TABLET);
    home.sync();
    let after = recorded(true, "after");
    assert_eq!(home.chat(TABLET), [all(), vec![after]].concat());
}

/// The phone never saw the list without the tablet, but the new one says that
/// the tablet was added again.
#[test]
fn a_device_added_again_between_two_lists_needs_a_new_approval() {
    let mut home = asked();
    home.approve(PHONE, TABLET);
    home.added.insert(TABLET, 5);
    home.version = 4;
    home.list(&[PHONE, TABLET]);
    assert!(home
        .devices
        .at(PHONE)
        .history_transfers()
        .unwrap()
        .is_empty());
}

#[test]
fn a_rejected_device_gets_nothing_and_its_sync_stops() {
    let mut home = asked();
    home.approve(PHONE, TABLET);
    let id = home.id(TABLET);
    home.devices.at(PHONE).reject_device(&id).unwrap();
    home.devices.settle();
    home.sync();
    assert!(home.chat(TABLET).is_empty());
    assert_eq!(home.blobs(), 0);
    assert!(home.prompts(PHONE).is_empty());
    home.ask(TABLET);
    assert!(home.prompts(PHONE).is_empty(), "it may not even ask");
}

#[test]
fn a_newer_device_cannot_approve_an_older_one() {
    let mut home = asked();
    home.approve(PHONE, TABLET);
    home.sync();
    let laptop = home.open();
    home.list(&[PHONE, TABLET, laptop]);
    home.ask(laptop);
    home.devices
        .at(PHONE)
        .ask_for_old_messages("Phone", "Phone")
        .unwrap();
    home.devices.settle();
    assert!(home
        .prompts(TABLET)
        .iter()
        .all(|prompt| prompt.device == home.id(laptop)));
    assert!(home.devices.at(PHONE).history_codes().unwrap().is_empty());
}

#[test]
fn a_rejected_device_can_neither_approve_nor_close_a_prompt() {
    let mut home = asked();
    let id = home.id(TABLET);
    home.devices.at(PHONE).reject_device(&id).unwrap();
    home.devices.settle();
    home.devices.forget_events();
    let laptop = home.open();
    home.list(&[PHONE, TABLET, laptop]);
    home.ask(laptop);
    assert!(home.news(TABLET).is_empty());
    let refused = home.prompts(TABLET).pop().map(|prompt| {
        assert_eq!(prompt.code, None, "the laptop does not answer it");
        home.devices.at(TABLET).approve_history(&prompt.device, "")
    });
    assert!(refused.is_none_or(|refused| refused.is_err()));
    let answers = home.devices.at(laptop).history_codes().unwrap();
    assert_eq!(answers.len(), 1, "only the phone");
    assert_eq!(home.prompts(PHONE)[0].status, ApprovalStatus::Waiting);
}

#[test]
fn an_answer_on_one_device_closes_the_prompt_on_the_others() {
    let mut home = asked();
    home.approve(PHONE, TABLET);
    home.sync();
    let laptop = home.open();
    home.list(&[PHONE, TABLET, laptop]);
    home.ask(laptop);
    home.devices.forget_events();
    home.approve(TABLET, laptop);
    home.devices.settle();
    assert_eq!(
        home.prompts(PHONE)[0].status,
        ApprovalStatus::AnsweredElsewhere
    );
    let closed = PersonEvent::HistoryApprovalClosed {
        device: home.devices.id(laptop),
    };
    assert_eq!(home.news(PHONE), [closed]);
    home.sync();
    assert_eq!(home.chat(laptop), all());
    let sending = home.devices.at(PHONE).history_transfers().unwrap();
    assert!(sending
        .iter()
        .all(|sync| sync.device != home.devices.id(laptop)));
}

#[test]
fn an_approval_needs_a_fresh_list() {
    let mut home = asked();
    let id = home.id(TABLET);
    let code = home.code_on(TABLET, PHONE).unwrap();
    let list = home
        .devices
        .list_of("alice", 2, |device| home.added[&device], |_| true);
    let phone = home.devices.at(PHONE);
    let long_ago = now_ms() - 11 * 60 * 1000;
    phone
        .execute(ClientCommand::apply_device_list("old", list.clone(), None, long_ago).unwrap())
        .unwrap();
    let refused = phone.approve_history(&id, &code);
    assert!(matches!(refused, Err(ClientError::DeviceListTooOld)));
    phone.apply_device_list(&list).unwrap();
    phone.approve_history(&id, &code).unwrap();
}
