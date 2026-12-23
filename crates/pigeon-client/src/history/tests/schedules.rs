// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Several devices of one person write, delete, and sync in random order
//! through a store that fails and repeats itself. Whatever the schedule, they
//! end up showing the same history, and nothing deleted comes back.

use super::*;

/// Run more with `PIGEON_HISTORY_SCHEDULES=3000`.
const SCHEDULES: u64 = 60;
const STEPS: usize = 90;
const MESSAGES: u64 = 14;
const GROUP: Conversation = Conversation::Group([7; 32]);

/// SplitMix64, so a failing seed can be run again.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, limit: u64) -> u64 {
        self.next() % limit
    }
}

/// What the senders did, in the order they did it. Each device gets a sender's
/// messages in this order, as MLS delivers them, but in its own time.
struct Senders {
    log: Vec<Observed>,
}

impl Senders {
    fn act(&mut self, random: &mut Random) {
        let n = random.below(MESSAGES);
        let conversation = if n.is_multiple_of(3) {
            GROUP
        } else {
            chat_with(ALICE)
        };
        let other = |device| Author {
            device,
            is_me: false,
            group_person: None,
        };
        let by = other(if n.is_multiple_of(6) {
            member(BOB)
        } else {
            member(ALICE)
        });
        let id = n.to_string();
        let sent = self
            .log
            .iter()
            .any(|sent| matches!(sent, Observed::Message { id: known, .. } if *known == id));
        let serial = self.log.len();
        self.log.push(match random.below(6) {
            _ if !sent => Observed::Message {
                conversation,
                by,
                id,
                sent_at_ms: 0,
                content: text_content(&format!("text {n}")),
            },
            0 | 1 => Observed::Edit {
                conversation,
                by,
                edit_id: format!("e{serial}"),
                message_id: id,
                text: format!("edit {serial} of {n}"),
            },
            2 => Observed::Edit {
                conversation,
                by: other(member(0xee)),
                edit_id: format!("forged{serial}"),
                message_id: id,
                text: "forged".into(),
            },
            3 => Observed::Deletion {
                conversation,
                by,
                message_id: id,
            },
            _ => Observed::Reaction {
                conversation,
                by: other(member(ALICE)),
                reaction_id: format!("r{serial}"),
                message_id: id,
                emoji: Some(format!("emoji {serial}")),
            },
        });
    }
}

type Shown = Vec<(String, String, Vec<String>, Vec<(MemberId, String)>, i64)>;

fn shown(device: &Device, chat: &Conversation) -> Shown {
    device
        .history
        .messages(chat, None, 1_000)
        .unwrap()
        .into_iter()
        .map(|message| {
            let earlier = match &message.body {
                HistoryBody::Text { earlier, .. } => earlier.clone(),
                _ => Vec::new(),
            };
            (
                message.message.id().to_owned(),
                line(&message),
                earlier,
                message
                    .reactions
                    .into_iter()
                    .map(|reaction| (reaction.from, reaction.emoji))
                    .collect(),
                message.recorded_at_ms,
            )
        })
        .collect()
}

fn refs(device: &Device) -> Vec<MessageRef> {
    [GROUP, chat_with(ALICE)]
        .iter()
        .flat_map(|chat| device.history.messages(chat, None, 1_000).unwrap())
        .map(|message| message.message)
        .collect()
}

fn run(seed: u64) {
    let mut random = Random(seed);
    let first = Device::first();
    let mut devices: Vec<Device> = vec![first];
    for id in 2..=(2 + random.below(3) as u8) {
        let next = Device::beside(&devices[0], id);
        devices.push(next);
    }
    // How much of the log each device has had from its relay.
    let mut received = vec![0; devices.len()];
    let mut senders = Senders { log: Vec::new() };
    let mut gone: BTreeSet<String> = BTreeSet::new();
    let key_of = |message: &MessageRef| format!("{:?}", message.fact_id());

    for _ in 0..STEPS {
        let at = random.below(devices.len() as u64) as usize;
        devices[at].now += random.below(3_000) as i64;
        match random.below(20) {
            0..=6 => senders.act(&mut random),
            7..=12 => {
                for _ in 0..=random.below(4) {
                    if let Some(next) = senders.log.get(received[at]) {
                        devices[at].observe(next.clone());
                        received[at] += 1;
                    }
                }
            }
            13 => {
                let held = refs(&devices[at]);
                if !held.is_empty() {
                    let message = &held[random.below(held.len() as u64) as usize];
                    devices[at].history.delete_for_me(message).unwrap();
                    gone.insert(key_of(message));
                }
            }
            14 if random.below(4) == 0 => {
                let chat = if random.below(2) == 0 {
                    GROUP
                } else {
                    chat_with(ALICE)
                };
                let held = devices[at].history.messages(&chat, None, 1_000).unwrap();
                gone.extend(held.iter().map(|message| key_of(&message.message)));
                devices[at].history.clear(&chat).unwrap();
            }
            15 if random.below(12) == 0 => {
                gone.extend(refs(&devices[at]).iter().map(key_of));
                let now = devices[at].now;
                devices[at].history.delete_all(now).unwrap();
            }
            16 if random.below(3) == 0 => {
                let device = &mut devices[at];
                device.rotate().unwrap();
            }
            17 => {
                // The store gives everything again, in another order.
                let mut entries = devices[at].store.entries();
                let turn = random.below(entries.len() as u64 + 1) as usize;
                entries.rotate_left(turn);
                devices[at].store.replace(entries);
            }
            _ => {
                if random.below(3) > 0 {
                    devices[at].keys.arrive();
                }
                if random.below(3) == 0 {
                    let calls = random.below(8) as usize;
                    *devices[at].store.fail_after.lock().unwrap() = Some(calls);
                }
                let _ = devices[at].try_sync();
                *devices[at].store.fail_after.lock().unwrap() = None;
            }
        }
    }
    // Every device gets the rest of its mail. One device never comes back to
    // its relay, so it depends on the others.
    for at in 1..devices.len() {
        for next in &senders.log[received[at]..] {
            devices[at].observe(next.clone());
        }
    }
    settle(&mut devices);

    for chat in [GROUP, chat_with(ALICE)] {
        let expected = shown(&devices[0], &chat);
        for device in &devices[1..] {
            assert_eq!(shown(device, &chat), expected, "seed {seed}");
        }
        assert!(expected.iter().all(|(_, text, ..)| text != "forged"));
    }
    for message in refs(&devices[0]) {
        assert!(!gone.contains(&key_of(&message)), "seed {seed}: it is back");
    }
    let mut new_device = Device::beside(&devices[0], 99);
    while new_device.sync().more {}
    for chat in [GROUP, chat_with(ALICE)] {
        assert_eq!(
            shown(&new_device, &chat),
            shown(&devices[0], &chat),
            "seed {seed}: a new device"
        );
    }
}

#[test]
fn devices_agree_after_any_schedule_and_nothing_deleted_comes_back() {
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get().min(8)) as u64;
    let schedules = std::env::var("PIGEON_HISTORY_SCHEDULES")
        .map_or(SCHEDULES, |count| count.parse().expect("a number"));
    std::thread::scope(|scope| {
        for worker in 0..workers {
            scope.spawn(move || (worker..schedules).step_by(workers as usize).for_each(run));
        }
    });
}
