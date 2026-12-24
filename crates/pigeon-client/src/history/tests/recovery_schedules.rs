// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Several devices keep one backup in random order, through a store that fails,
//! while the user replaces the key, turns it off and on, and deletes all history. Whatever the
//! schedule, the key in use brings everything back that nobody deleted, and no
//! other key brings anything.

use super::recovery::{new_device, restore, turn_off, turn_on};
use super::schedules::{Random, each_seed};
use super::*;

const STEPS: usize = 70;

struct Run {
    devices: Vec<Device>,
    /// Every key that was confirmed, with the time it was made.
    keys: Vec<(i64, RecoveryKey)>,
    written: BTreeMap<String, usize>,
    gone: BTreeSet<String>,
    deleted: BTreeSet<String>,
    /// Messages from before a deletion that some device may never hear of: it was
    /// outside the backup, or the backup's key closed before the deletion was in
    /// the store.
    unsure: BTreeSet<String>,
}

impl Run {
    fn is_on(&self, at: usize) -> bool {
        let status = self.devices[at].history.recovery_status().unwrap();
        status.phase == RecoveryPhase::On
    }

    fn turn_on(&mut self, at: usize) {
        if self.devices.iter().any(deletes_soon) {
            self.deletion_may_stop();
        }
        let key = turn_on(&mut self.devices[at]);
        let status = self.devices[at].history.recovery_status().unwrap();
        self.keys.push((status.made_at_ms.unwrap(), key));
        self.keys.sort_by_key(|(made_at_ms, _)| *made_at_ms);
    }

    fn step(&mut self, random: &mut Random, serial: usize) {
        let at = random.below(self.devices.len() as u64) as usize;
        let shares_keys = self.devices[at].shares_keys;
        for device in &mut self.devices {
            device.now += 1 + random.below(3_000) as i64;
        }
        match random.below(16) {
            0..=5 => {
                let text = format!("text {serial}");
                self.devices[at].gets(ALICE, member(ALICE), &text, &text);
                self.written.insert(text, at);
            }
            6 => {
                let held = self.devices[at].chat(ALICE);
                if let Some(message) = held.first() {
                    self.gone.insert(line(message));
                    let message = message.message.clone();
                    self.devices[at].history.delete_for_me(&message).unwrap();
                }
            }
            7 if random.below(3) == 0 => {
                self.devices[at].rotate().unwrap();
            }
            8 if shares_keys || self.is_newest(at) => self.turn_on(at),
            9 if random.below(3) == 0 && (shares_keys || self.is_newest(at)) => {
                self.deletion_may_stop();
                turn_off(&mut self.devices[at]);
            }
            10 if !shares_keys && !self.is_on(at) => {
                if let Some((_, key)) = self.keys.last() {
                    let _ = restore(&mut self.devices[at], key);
                }
            }
            11 => self.devices[at].restart(),
            12 if random.below(4) == 0 && (shares_keys || self.is_newest(at)) => {
                self.delete_all(at);
            }
            _ => {
                if random.below(3) > 0 {
                    self.devices[at].keys.arrive();
                }
                if random.below(3) == 0 {
                    let calls = random.below(9) as usize;
                    *self.devices[at].store.fail_after.lock().unwrap() = Some(calls);
                }
                let _ = self.devices[at].try_sync();
                *self.devices[at].store.fail_after.lock().unwrap() = None;
            }
        }
    }

    /// All clocks agree here, so it is certain what came before the deletion.
    fn delete_all(&mut self, at: usize) {
        let now = self.devices.iter().map(|device| device.now).max().unwrap();
        for device in &mut self.devices {
            device.now = now + 1;
        }
        self.devices[at].history.delete_all(now).unwrap();
        let all_hear = (0..self.devices.len()).all(|other| self.is_newest(other));
        let before = self.written.keys().cloned();
        if self.devices[at].shares_keys || all_hear {
            self.deleted.extend(before);
        } else {
            self.unsure.extend(before);
        }
    }

    /// Without shared keys, a deletion spreads only with the backup.
    fn deletion_may_stop(&mut self) {
        let has_spread = || {
            let mut marks = self.devices.iter().map(mark);
            let first = marks.next().flatten();
            marks.all(|mark| mark == first)
        };
        if !self.devices[0].shares_keys && !has_spread() {
            self.unsure.append(&mut self.deleted);
        }
    }

    fn key_in_use(&self) -> usize {
        let made_at_ms = self.made_at(0).expect("the first device backs up");
        let of = self.keys.iter().position(|(made, _)| *made == made_at_ms);
        of.expect("a key that was confirmed")
    }

    fn made_at(&self, at: usize) -> Option<i64> {
        let status = self.devices[at].history.recovery_status().unwrap();
        status.made_at_ms
    }

    /// Whether the device uses the newest key. Only then does the user, who
    /// has one key for devices that share nothing, make another there.
    fn is_newest(&self, at: usize) -> bool {
        self.made_at(at) == self.keys.last().map(|(made_at_ms, _)| *made_at_ms)
    }

    /// Every device hears of everything, and uses the newest key.
    fn finish(&mut self, seed: u64) {
        settle(&mut self.devices);
        if !self.is_on(0) {
            let usable = self.keys.last().is_some_and(|(_, key)| {
                !self.devices[0].shares_keys && restore(&mut self.devices[0], key).is_ok()
            });
            if !usable {
                let newest = self.keys.last().map_or(0, |(made_at_ms, _)| *made_at_ms);
                self.devices[0].now = self.devices[0].now.max(newest);
                self.turn_on(0);
            }
        }
        settle(&mut self.devices);
        for at in 1..self.devices.len() {
            if !self.is_on(at) {
                let key = &self.keys[self.key_in_use()].1;
                let back = restore(&mut self.devices[at], key);
                assert!(back.is_ok(), "seed {seed}: device {at}: {back:?}");
            }
        }
        settle(&mut self.devices);
    }
}

/// Which deletion of everything the device heard of last.
fn mark(device: &Device) -> Option<[u8; 16]> {
    let recovery = device.history.state().unwrap().recovery;
    recovery.wipe.map(|wipe| wipe.id)
}

fn deletes_soon(device: &Device) -> bool {
    device.history.state().unwrap().wipe.is_some()
}

fn run(seed: u64) {
    let mut random = Random(seed);
    let shares_keys = seed.is_multiple_of(2);
    let first = new_device(&MemoryStore::default(), shares_keys, 1);
    let mut devices = vec![first];
    for id in 2..=(2 + random.below(2) as u8) {
        let mut next = Device::beside(&devices[0], id);
        next.shares_keys = shares_keys;
        devices.push(next);
    }
    let mut run = Run {
        devices,
        keys: Vec::new(),
        written: BTreeMap::new(),
        gone: BTreeSet::new(),
        deleted: BTreeSet::new(),
        unsure: BTreeSet::new(),
    };
    run.turn_on(0);
    for serial in 0..STEPS {
        run.step(&mut random, serial);
    }
    run.finish(seed);
    run.gone.append(&mut run.deleted);

    let store = &run.devices[0].store;
    let in_use = run.key_in_use();
    let mut next = new_device(store, shares_keys, 99);
    restore(&mut next, &run.keys[in_use].1).unwrap();
    let back: BTreeSet<String> = next
        .lines(ALICE)
        .into_iter()
        .filter(|text| !run.unsure.contains(text) || run.gone.contains(text))
        .collect();
    let expected: BTreeSet<String> = run
        .written
        .keys()
        .filter(|text| !run.gone.contains(*text) && !run.unsure.contains(*text))
        .cloned()
        .collect();
    assert_eq!(back, expected, "seed {seed}");
    for (at, (_, key)) in run.keys.iter().enumerate() {
        if at == in_use {
            continue;
        }
        let mut next = new_device(store, shares_keys, 98);
        assert!(
            restore(&mut next, key).is_err(),
            "seed {seed}: another key works"
        );
    }
    old_keys_open_nothing_new(&mut run, seed);
}

/// Every old key, with every copy that was ever in the store, opens nothing
/// that a device writes now that all of them heard of the newest key.
fn old_keys_open_nothing_new(run: &mut Run, seed: u64) {
    let in_use = run.key_in_use();
    for (at, device) in run.devices.iter_mut().enumerate() {
        device.now += 1_000;
        let text = format!("new {at}");
        device.gets(ALICE, member(ALICE), &text, &text);
    }
    settle(&mut run.devices);
    let store = &run.devices[0].store;
    for (at, (_, key)) in run.keys.iter().enumerate() {
        if at == in_use {
            continue;
        }
        let taken = store.copy_of();
        let ever = store.ever.lock().unwrap().clone();
        let backups = ever.into_iter().filter(RecoveryCopy::is_backup);
        let named = backups.zip(0u128..).map(|(copy, name)| RecoveryCopy {
            name: name.to_be_bytes(),
            ..copy
        });
        taken.replace_copies(named.collect());
        let mut thief = new_device(&taken, run.devices[0].shares_keys, 97);
        if restore(&mut thief, key).is_ok() {
            let lines = thief.lines(ALICE);
            let is_new = |line: &String| line.starts_with("new ");
            assert!(!lines.iter().any(is_new), "seed {seed}: {lines:?}");
        }
    }
}

#[test]
fn the_key_in_use_restores_everything_after_any_schedule() {
    assert!(each_seed(run) > 0);
}
