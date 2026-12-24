// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Linked devices under random schedules of linking, removing, and writing,
//! with items lost, repeated, and delivered out of order (ADR 0023). The items
//! that open a chat are never lost: a device with no chat to a contact has no way
//! to tell them of a removal.

mod common;

use std::collections::{BTreeMap, BTreeSet};

use common::chat::*;
use common::devices::Devices;
use common::linked::*;
use common::snapshot;
use pigeon_core::{ClientCommand, MemberId, PersonId, wire_proto as proto};
use prost::Message;

const FIRST: u8 = 1;
const BOB: u8 = 9;
const SCHEDULES: u64 = 10;
const STEPS: usize = 40;
const DAY_MS: i64 = 24 * 3600 * 1000;

struct Random(u64);

impl Random {
    fn below(&mut self, end: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) as usize) % end
    }

    fn one_of(&mut self, of: &[u8]) -> u8 {
        of[self.below(of.len())]
    }
}

struct Schedule {
    devices: Devices,
    random: Random,
    /// Only the first device removes others, so everyone must agree at the end.
    is_calm: bool,
    now_ms: i64,
    linked: BTreeSet<u8>,
    unused: Vec<u8>,
    /// Who removed whom.
    removed: BTreeMap<u8, u8>,
    /// What each client once held of the person and does not any more.
    gone: BTreeMap<u8, BTreeSet<MemberId>>,
    held: BTreeMap<u8, BTreeSet<MemberId>>,
}

impl Schedule {
    fn new(seed: u64) -> Self {
        let mut devices = alone(&[FIRST, 2, 3, 4, 5, 6, BOB]);
        devices.befriend(FIRST, BOB);
        Self {
            devices,
            random: Random(seed),
            is_calm: seed.is_multiple_of(2),
            now_ms: 1,
            linked: BTreeSet::from([FIRST]),
            unused: vec![2, 3, 4, 5, 6],
            removed: BTreeMap::new(),
            gone: BTreeMap::new(),
            held: BTreeMap::new(),
        }
    }

    /// The person's devices that think they are.
    fn current(&mut self) -> Vec<u8> {
        if self.linked.len() == 1 {
            return vec![FIRST];
        }
        let linked = self.linked.clone();
        linked
            .into_iter()
            .filter(|seed| {
                self.devices
                    .devices_of(*seed, FIRST)
                    .contains(&member(*seed))
            })
            .collect()
    }

    fn step(&mut self, step: usize) {
        let own = self.current();
        if own.is_empty() {
            return self.deliver(true);
        }
        let by = self.random.one_of(&own);
        match self.random.below(8) {
            0 | 1 if own.len() < 4 && !self.unused.is_empty() => {
                let new = self.unused.remove(0);
                let consent = self.devices.consent(by, new, FIRST).unwrap();
                self.devices.approve(by, new, &consent).unwrap();
                self.devices.register(new, BOB);
                self.devices.register(BOB, new);
                self.linked.insert(new);
                self.devices.settle_between(by, new);
            }
            2 if own.len() > 1 => {
                let gone = self.random.one_of(&own);
                let may_remove = gone != by && (by == FIRST || !self.is_calm);
                if may_remove && self.devices.unlink(by, gone, &own).is_ok() {
                    self.removed.insert(gone, by);
                }
            }
            3 if self.linked.len() > 1 => {
                let _ = self
                    .devices
                    .write(BOB, person_of(FIRST), &format!("b{step}"));
            }
            4 => {
                let to_bob = PersonId::Device(member(BOB));
                let _ = self.devices.write(by, to_bob, &format!("a{step}"));
            }
            _ => self.deliver(true),
        }
        self.check();
    }

    /// Delivers what is on its way in any order. Some is lost or repeated, if
    /// `is_lossy`.
    fn deliver(&mut self, is_lossy: bool) {
        for from in self.devices.seeds() {
            let mut items = self.devices.undelivered(from);
            while !items.is_empty() {
                let (to, item) = items.swap_remove(self.random.below(items.len()));
                let may_lose = is_lossy && self.has_open_chat(to, from);
                let times = match self.random.below(10) {
                    0 if is_lossy => continue,
                    1 if may_lose => 0,
                    2 => 2,
                    _ => 1,
                };
                for time in 0..times {
                    let step = format!("in-{from}-{}-{time}-{}", item.item_id, self.random.0);
                    let command = received_at(self.now_ms, step, &item.payload);
                    let _ = self.devices.client(to).execute(command);
                }
                let done = vec![item.item_id];
                self.devices
                    .run(from, |id| {
                        ClientCommand::acknowledge_effects(id, done, vec![])
                    })
                    .unwrap();
            }
        }
    }

    fn has_open_chat(&mut self, of: u8, with: u8) -> bool {
        let chats = snapshot(self.devices.client(of)).pairwise_contacts;
        chats
            .iter()
            .any(|chat| chat.member_id == member(with).as_bytes() && !chat.identity.is_empty())
    }

    fn check(&mut self) {
        let linked: BTreeSet<_> = self.linked.iter().map(|seed| member(*seed)).collect();
        for viewer in self.devices.seeds() {
            let now: BTreeSet<_> = self.devices.devices_of(viewer, FIRST).into_iter().collect();
            assert!(now.is_subset(&linked), "a device nobody linked");
            let before = self.held.insert(viewer, now.clone()).unwrap_or_default();
            let gone = self.gone.entry(viewer).or_default();
            gone.extend(before.difference(&now));
            assert!(now.is_disjoint(gone), "a device came back at {viewer}");
        }
    }

    /// Everyone writes, and nothing is lost any more.
    fn finish(&mut self) {
        for round in 0..6 {
            self.now_ms += 2 * DAY_MS;
            let _ = self
                .devices
                .write(BOB, person_of(FIRST), &format!("last-b{round}"));
            for seed in self.current() {
                let to_bob = PersonId::Device(member(BOB));
                let _ = self
                    .devices
                    .write(seed, to_bob, &format!("last-{seed}-{round}"));
            }
            for _ in 0..4 {
                self.deliver(false);
            }
            self.check();
        }
    }

    /// Bob and every device he counts agree, if each device that removed one is
    /// still counted. Others split people, as ADR 0023 says. A removed device may
    /// never hear of it, if the one note to it was lost.
    fn assert_agreement(&mut self) -> bool {
        if self.linked.len() == 1 {
            return false;
        }
        let agreed = self.devices.devices_of(BOB, FIRST);
        let is_agreed = |seed: &u8| agreed.contains(&member(*seed));
        if !self.removed.values().all(is_agreed) {
            return false;
        }
        assert!(!self.removed.keys().any(is_agreed));
        for seed in self.linked.clone().iter().filter(|seed| is_agreed(seed)) {
            assert_eq!(self.devices.devices_of(*seed, FIRST), agreed, "{seed}");
        }
        !self.removed.is_empty()
    }
}

fn received_at(now_ms: i64, id: String, envelope: &[u8]) -> ClientCommand {
    let command = ClientCommand::apply_pairwise_control(id, envelope.to_vec()).unwrap();
    let mut wire = proto::ClientCommand::decode(command.encode().as_slice()).unwrap();
    if let Some(proto::client_command::Body::ApplyInbound(inbound)) = &mut wire.body {
        inbound.now_ms = now_ms;
    }
    ClientCommand::decode(&wire.encode_to_vec()).unwrap()
}

#[test]
fn random_schedules_end_in_agreement_and_bring_no_device_back() {
    let schedules =
        std::env::var("PIGEON_LINK_SCHEDULES").map_or(SCHEDULES, |count| count.parse().unwrap());
    let mut agreed = 0;
    for seed in 0..schedules {
        println!("schedule {seed}");
        let mut schedule = Schedule::new(seed);
        for step in 0..STEPS {
            schedule.step(step);
        }
        schedule.finish();
        agreed += u64::from(schedule.assert_agreement());
    }
    println!("{agreed} of {schedules} had a removal, and kept every device that removed one");
    assert!(agreed > 0);
}
