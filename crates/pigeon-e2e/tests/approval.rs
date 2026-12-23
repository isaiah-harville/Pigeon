// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! Old messages for a new device, over a real relay: only the device that the
//! user approves on an older one gets them (ADR 0018).

use std::time::Duration;

use pigeon_client::client::{ApprovalStatus, DeviceApproval};
use pigeon_client::event::{EventBody, HistoryDirection, PersonEvent};
use pigeon_client::history::{Conversation, HistoryBody, HistoryOption};
use pigeon_core::MemberId;
use pigeon_e2e::person::{add, device, give, person, pin, signed_list};
use pigeon_e2e::{Peer, World};

/// The two devices exchange up to seven notes, and each waits up to 30 seconds.
const DEADLINE: Duration = Duration::from_secs(300);
/// More than one bundle.
const OLD_MESSAGES: usize = 70;

fn keep_history(peer: &Peer) {
    peer.client()
        .use_history(HistoryOption::Local)
        .expect("history");
}

fn id(peer: &Peer) -> MemberId {
    peer.client().member_id()
}

fn member_hex(id: &MemberId) -> String {
    id.as_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn old_text(n: usize) -> String {
    format!("{n} {}", "x".repeat(30 * 1024))
}

fn texts(peer: &Peer) -> Vec<String> {
    let client = peer.client();
    let history = client.history().expect("history is on");
    let bob = Conversation::Direct(person("bob"));
    let messages = history.messages(&bob, None, 200).expect("messages");
    let texts = messages
        .into_iter()
        .filter_map(|message| match message.body {
            HistoryBody::Text { text, .. } => Some(text),
            _ => None,
        });
    texts.collect()
}

/// Alice's phone, on the account from the start, and Bob.
struct Home {
    world: World,
    phone: Peer,
    bob: Peer,
}

impl Home {
    fn with_messages(old: &[String]) -> Self {
        let world = World::start();
        let mut phone = device(&world, "Alice's phone", "alice");
        keep_history(&phone);
        let bob = device(&world, "Bob", "bob");
        give(&signed_list("alice", 1, &[(&phone, 1)]), &[&phone, &bob]);
        give(&signed_list("bob", 1, &[(&bob, 1)]), &[&phone, &bob]);
        add(&phone, "bob");
        add(&bob, "alice");
        for text in old {
            bob.client()
                .send_text(&person("alice"), text)
                .expect("send");
            bob.kick();
            phone.expect_within(
                DEADLINE,
                "Bob's message",
                |body| matches!(body, EventBody::Message { text: got, .. } if got == text),
            );
        }
        Self { world, phone, bob }
    }

    /// A device where someone signed in to Alice's account.
    fn sign_in(&self, label: &str) -> Peer {
        let peer = device(&self.world, label, "alice");
        keep_history(&peer);
        give(&signed_list("bob", 1, &[(&self.bob, 1)]), &[&peer]);
        add(&peer, "bob");
        peer
    }

    fn list(&self, added: &[&Peer]) {
        let mut listed = vec![(&self.phone, 1)];
        listed.extend(added.iter().map(|peer| (*peer, 2)));
        let list = signed_list("alice", 2, &listed);
        let mut everyone = vec![&self.phone, &self.bob];
        everyone.extend(added);
        give(&list, &everyone);
        for peer in added {
            peer.client()
                .ask_for_old_messages("Alice's tablet", "Tablet")
                .expect("ask");
            peer.kick();
        }
    }
}

/// Waits until the phone shows a prompt with a code for each of `new`, and each
/// shows a code for the phone. Returns both for each.
fn prompts(phone: &mut Peer, new: &mut [&mut Peer]) -> Vec<(DeviceApproval, String)> {
    let mut peers = vec![phone];
    peers.extend(new.iter_mut().map(|peer| &mut **peer));
    run_until("the codes", &mut peers, |peers| {
        let approvals = peers[0].client().pending_approvals().expect("prompts");
        let is_ready = |peer: &&mut Peer| {
            let codes = peer.client().history_codes().expect("codes");
            codes.iter().any(|code| code.code.is_some())
        };
        approvals.len() + 1 == peers.len()
            && approvals.iter().all(|approval| approval.code.is_some())
            && peers[1..].iter().all(is_ready)
    });
    let phone = id(peers[0]);
    let approvals = peers[0].client().pending_approvals().expect("prompts");
    let pair = |peer: &&mut Peer| {
        let device = id(peer);
        let mut prompts = approvals.iter().cloned();
        let prompt = prompts.find(|prompt| prompt.device == device);
        let codes = peer.client().history_codes().expect("codes");
        let code = codes.into_iter().find(|code| code.device == phone);
        (
            prompt.expect("a prompt"),
            code.and_then(|code| code.code).expect("a code"),
        )
    };
    peers[1..].iter().map(pair).collect()
}

fn was_told(peer: &mut Peer, matches: impl Fn(&PersonEvent) -> bool) -> bool {
    peer.recorded()
        .iter()
        .any(|event| matches!(&event.body, EventBody::Person(event) if matches(event)))
}

/// How many messages the peer got or gave so far, and whether that is all.
fn progress(peer: &Peer, wanted: HistoryDirection) -> Option<(u64, bool)> {
    let transfers = peer.client().history_transfers().expect("transfers");
    let transfer = transfers.iter().find(|sync| sync.direction == wanted)?;
    Some((transfer.messages, transfer.is_finished))
}

fn restart(peer: &mut Peer) {
    peer.crash();
    peer.reopen();
    pin(peer);
    keep_history(peer);
    peer.go_online();
}

/// Lets both hosts read their events until `done`, as apps in use do.
fn run_until(what: &str, peers: &mut [&mut Peer], done: impl Fn(&[&mut Peer]) -> bool) {
    let started = std::time::Instant::now();
    while !done(peers) {
        assert!(started.elapsed() < DEADLINE, "{what} did not happen");
        for peer in peers.iter_mut() {
            peer.recorded();
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn an_approved_device_gets_every_old_message_though_both_restart_midway() {
    let old: Vec<_> = (0..OLD_MESSAGES).map(old_text).collect();
    let mut home = Home::with_messages(&old);
    let mut tablet = home.sign_in("Alice's tablet");
    home.list(&[&tablet]);
    let (prompt, code) = prompts(&mut home.phone, &mut [&mut tablet]).remove(0);
    let device = member_hex(&prompt.device);
    assert!(was_told(&mut home.phone, |event| {
        matches!(event, PersonEvent::HistoryApprovalWanted { device: asks } if *asks == device)
    }));
    assert!(was_told(&mut tablet, |event| {
        matches!(event, PersonEvent::HistoryCodeReady { .. })
    }));
    assert_eq!(prompt.code.as_ref(), Some(&code));
    assert!(texts(&tablet).is_empty());

    home.phone
        .client()
        .approve_history(&prompt.device, &code)
        .expect("approve");
    home.phone.kick();
    run_until(
        "the first bundle",
        &mut [&mut home.phone, &mut tablet],
        |peers| progress(peers[1], HistoryDirection::Receiving).is_some_and(|(got, _)| got > 0),
    );
    let sent = progress(&home.phone, HistoryDirection::Sending);
    assert!(sent.is_some_and(|(_, is_finished)| !is_finished));
    restart(&mut home.phone);
    restart(&mut tablet);
    run_until(
        "the end of the sync",
        &mut [&mut home.phone, &mut tablet],
        |peers| {
            let done = Some((OLD_MESSAGES as u64, true));
            progress(peers[0], HistoryDirection::Sending) == done
                && progress(peers[1], HistoryDirection::Receiving) == done
        },
    );
    assert_eq!(texts(&tablet), old);
}

#[test]
#[ignore = "needs a built pigeon-relay and uv; run scripts/e2e.sh"]
fn a_ghost_and_devices_that_were_declined_or_never_answered_get_only_new_messages() {
    let mut home = Home::with_messages(&["an old message".into()]);
    let mut tablet = home.sign_in("Alice's tablet");
    let mut ghost = home.sign_in("Someone else's device");
    let mut declined = home.sign_in("Alice's laptop");
    home.list(&[&tablet, &ghost, &declined]);
    let mut shown = prompts(
        &mut home.phone,
        &mut [&mut tablet, &mut ghost, &mut declined],
    );
    let (laptop, _) = shown.remove(2);
    let (fake, ghosts_code) = shown.remove(1);
    let (real, code) = shown.remove(0);
    assert_eq!((&real.name, &real.model), (&fake.name, &fake.model));
    assert_eq!(real.code.as_ref(), Some(&code));
    assert_ne!(
        code, ghosts_code,
        "the user sees which prompt is the tablet"
    );
    {
        let mut phone = home.phone.client();
        phone.decline_history(&laptop.device).expect("decline");
        assert!(phone.approve_history(&fake.device, &code).is_err());
        phone.approve_history(&real.device, &code).expect("approve");
    }
    home.phone.kick();
    run_until(
        "the sync with the tablet",
        &mut [&mut home.phone, &mut tablet, &mut ghost, &mut declined],
        |peers| progress(peers[1], HistoryDirection::Receiving) == Some((1, true)),
    );

    home.bob
        .client()
        .send_text(&person("alice"), "a new message")
        .expect("send");
    home.bob.kick();
    for peer in [&mut tablet, &mut ghost, &mut declined] {
        peer.expect_within(
            DEADLINE,
            "Bob's message",
            |body| matches!(body, EventBody::Message { text, .. } if text == "a new message"),
        );
    }
    assert_eq!(texts(&tablet), ["an old message", "a new message"]);
    assert_eq!(texts(&ghost), ["a new message"]);
    assert_eq!(texts(&declined), ["a new message"]);
    let left = home.phone.client().pending_approvals().expect("prompts");
    let left: Vec<_> = left.iter().map(|left| (left.device, left.status)).collect();
    assert_eq!(left.len(), 2);
    assert!(left.contains(&(fake.device, ApprovalStatus::Waiting)));
    assert!(left.contains(&(laptop.device, ApprovalStatus::NotNow)));
}
