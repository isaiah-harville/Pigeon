// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! A contact sends old messages again, with the same or with other words, to
//! devices that join later, and changes them in time and too late, while the
//! devices sync in random order through a store that fails. What each message
//! shows in the end follows from the first day any device got it.

use super::super::rows::DAY_MS;
use super::schedules::{Random, each_seed};
use super::*;

const STEPS: usize = 80;
const MESSAGES: u64 = 6;

/// The words that the user deleted of each message.
type Deleted = BTreeMap<usize, BTreeSet<String>>;

struct Sent {
    message: usize,
    observed: Observed,
    /// The days on which devices got it.
    days: BTreeSet<i64>,
}

fn send(random: &mut Random, serial: usize) -> Sent {
    let message = random.below(MESSAGES) as usize;
    let conversation = chat_with(ALICE);
    let by = Author {
        device: member(ALICE),
        is_me: false,
        group_person: None,
    };
    let id = message.to_string();
    let observed = match random.below(6) {
        0..=2 => {
            let words = random.below(2);
            Observed::Message {
                conversation,
                by,
                id,
                sent_at_ms: 0,
                content: text_content(&format!("words {words} of {message}")),
            }
        }
        3 | 4 => Observed::Edit {
            conversation,
            by,
            edit_id: format!("e{}", random.below(3)),
            message_id: id,
            text: format!("edit {serial}"),
        },
        _ => Observed::Deletion {
            conversation,
            by,
            message_id: id,
        },
    };
    Sent {
        message,
        observed,
        days: BTreeSet::new(),
    }
}

/// The user deletes a message that a device shows, and any words it had.
fn delete_one(random: &mut Random, device: &mut Device, deleted: &mut Deleted) {
    let shown = device.chat(ALICE);
    let Some(message) = shown.get(random.below(shown.len() as u64 + 1) as usize) else {
        return;
    };
    let id = message.message.id();
    let words = line(message);
    let has_twin = shown.iter().filter(|other| line(other) == words).count() > 1;
    let of_message = words
        .rsplit(' ')
        .next()
        .filter(|_| words.starts_with("words"));
    device.history.delete_for_me(&message.message).unwrap();
    if let Ok(number) = of_message.unwrap_or(id).parse() {
        let deleted = deleted.entry(number).or_default();
        if of_message.is_some() && !has_twin {
            deleted.insert(words);
        }
    }
}

fn open(first: Option<&Device>, id: u8, today: i64) -> Device {
    let mut device = first.map_or_else(Device::first, |first| Device::beside(first, id));
    device.now = START + today * DAY_MS;
    device
}

/// Each message with its text, or `-` for a deletion notice.
fn shown(device: &Device) -> BTreeMap<String, String> {
    let messages = device.chat(ALICE).into_iter();
    messages
        .map(|message| (message.message.id().to_owned(), line(&message)))
        .collect()
}

fn run(seed: u64) {
    let mut random = Random(seed ^ 0x1a7e);
    let mut today = 0;
    let mut devices = vec![open(None, 1, today)];
    let mut read = vec![0];
    let mut log: Vec<Sent> = Vec::new();
    let mut deleted = Deleted::new();
    for _ in 0..STEPS {
        let at = random.below(devices.len() as u64) as usize;
        match random.below(12) {
            0..=3 => {
                let sent = send(&mut random, log.len());
                log.push(sent);
            }
            4..=7 => {
                for sent in log.iter_mut().skip(read[at]).take(4) {
                    let observed = sent.observed.clone();
                    devices[at].observe(observed);
                    sent.days.insert(today);
                    read[at] += 1;
                }
            }
            8 if random.below(2) == 0 => {
                today += 2;
                for device in &mut devices {
                    device.now = START + today * DAY_MS;
                }
            }
            9 if devices.len() < 4 => {
                let id = devices.len() as u8 + 1;
                let next = open(Some(&devices[0]), id, today);
                devices.push(next);
                read.push(log.len());
            }
            10 if random.below(4) == 0 => {
                delete_one(&mut random, &mut devices[at], &mut deleted);
            }
            _ => {
                devices[at].keys.arrive();
                if random.below(3) == 0 {
                    let calls = random.below(8) as usize;
                    *devices[at].store.fail_after.lock().unwrap() = Some(calls);
                }
                let _ = devices[at].try_sync();
                *devices[at].store.fail_after.lock().unwrap() = None;
            }
        }
    }
    settle(&mut devices);
    let next = open(Some(&devices[0]), 99, today);
    devices.push(next);
    settle(&mut devices);

    let mut all: Vec<_> = devices.iter().map(shown).collect();
    for message in 0..MESSAGES as usize {
        if has_two_wordings_in_one_day(&log, message) {
            let words = format!("of {message}");
            for shown in &mut all {
                shown.retain(|id, text| *id != message.to_string() && !text.ends_with(&words));
            }
            continue;
        }
        let could_show = could_show(&log, message);
        for shown in &all {
            let is_expected = match shown.get(&message.to_string()) {
                Some(shown) => could_show.contains(shown),
                None => could_show.is_empty() || deleted.contains_key(&message),
            };
            assert!(
                is_expected,
                "seed {seed}: {message} in {shown:?}, not one of {could_show:?}"
            );
            for words in deleted.get(&message).into_iter().flatten() {
                assert!(
                    !shown.values().any(|text| text == words),
                    "seed {seed}: {words}"
                );
            }
        }
    }
    for shown in &all {
        assert_eq!(*shown, all[0], "seed {seed}");
    }
}

/// Devices keep the words they got themselves if others came at nearly the
/// same time, so they need not show the same.
fn has_two_wordings_in_one_day(log: &[Sent], message: usize) -> bool {
    let mut days = BTreeMap::new();
    for sent in log.iter().filter(|sent| sent.message == message) {
        if let Observed::Message { content, .. } = &sent.observed {
            for day in &sent.days {
                if days
                    .insert(*day, content)
                    .is_some_and(|other| other != content)
                {
                    return true;
                }
            }
        }
    }
    false
}

/// What the message said on the first day any device got it, and what changed it
/// by then: only the deletion if there was one.
fn could_show(log: &[Sent], message: usize) -> BTreeSet<String> {
    let got = || log.iter().filter(|sent| sent.message == message);
    let texts = got().filter(|sent| matches!(sent.observed, Observed::Message { .. }));
    let Some(first_day) = texts.filter_map(|sent| sent.days.first()).min() else {
        return BTreeSet::new();
    };
    let in_time = got().filter(|sent| sent.days.first().is_some_and(|day| day <= first_day));
    let could_show: BTreeSet<_> = in_time
        .map(|sent| match &sent.observed {
            Observed::Message {
                content: Content::Text { text, .. },
                ..
            }
            | Observed::Edit { text, .. } => text.clone(),
            _ => "-".into(),
        })
        .collect();
    if could_show.contains("-") {
        return BTreeSet::from(["-".into()]);
    }
    could_show
}

#[test]
fn what_a_message_shows_follows_from_the_first_day_any_device_got_it() {
    assert!(each_seed(run) > 0, "{STEPS} steps each");
}
