// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! How two devices come to show one code, and what else they tell each other.
//! The core hands over a note only from another device of this user's. Each is
//! read again after a crash, so reading one twice does no more than once.

use pigeon_core::{wire_proto as proto, ClientCommand, Error as CoreError, MemberId, Person};
use proto::history_note::Body as Note;

use super::code::{commitment, Devices, Nonce};
use super::state::{Answer, Label, Tally, Tries};
use super::{added_version, key, Asked, Request};
use crate::client::contact_steps::stopped_here;
use crate::client::events::Reading;
use crate::client::{card, derived_uuid, now_ms, Client, ClientError};
use crate::history::HistoryError;

/// How long a device waits for an answer before it says something again. What it
/// said may have been dropped from a full queue, or expired on a relay.
pub(super) const REPEAT_AFTER_MS: i64 = DAY_MS;
const DAY_MS: i64 = 24 * 3600 * 1000;
/// How often one device can make another start over in a day. A real one needs
/// that only after one of the two forgot what they had.
const MAX_TRIES_PER_DAY: u32 = 5;

impl Client {
    /// Says hello to each older device that has not heard from this one, or
    /// that has said nothing for a day. One that forgot about this device while
    /// it was off the list starts over then.
    pub(crate) fn ask_older_devices(&mut self) -> Result<(), ClientError> {
        if self.directory.approvals.label.is_none() || self.history().is_none() {
            return Ok(());
        }
        self.drop_stale_approvals()?;
        let Some(person) = self.own_person()? else {
            return Ok(());
        };
        let me = self.member_id();
        if !person.speaks_through(&me) {
            return Ok(());
        }
        for device in person.effective_devices() {
            if !person.is_older(&device, &me) {
                continue;
            }
            let id = key(&device);
            let now = now_ms();
            match self.directory.approvals.asked.get_mut(&id) {
                None => self.start_over(&person, &id, Tries::default())?,
                Some(asked) => {
                    if asked.tally.is_finished || now < asked.asked_at_ms + REPEAT_AFTER_MS {
                        continue;
                    }
                    asked.asked_at_ms = now;
                    self.save()?;
                }
            }
            self.say_hello(&device)?;
        }
        Ok(())
    }

    /// Forgets what this device had from `device`, and takes a new nonce.
    fn start_over(
        &mut self,
        person: &Person,
        device: &str,
        tries: Tries,
    ) -> Result<(), ClientError> {
        let held = self.directory.approvals.asked.remove(device);
        let ended = held.map_or_else(Vec::new, |mut held| {
            held.ended.push(held.transfer);
            held.ended
        });
        let asked = Asked {
            own_added_version: added_version(person, &self.member_id()),
            nonce: nonce()?,
            challenge: None,
            tries,
            asked_at_ms: now_ms(),
            is_code_reported: false,
            transfer: Default::default(),
            ended,
            waiting: Default::default(),
            taken: 0,
            told_taken: 0,
            tally: Tally::default(),
        };
        let approvals = &mut self.directory.approvals;
        approvals.asked.insert(device.to_owned(), asked);
        self.save()
    }

    fn say_hello(&mut self, device: &MemberId) -> Result<(), ClientError> {
        let me = self.member_id();
        let approvals = &self.directory.approvals;
        let (Some(label), Some(asked)) = (&approvals.label, approvals.asked.get(&key(device)))
        else {
            return Ok(());
        };
        let devices = Devices {
            new: &me,
            older: device,
        };
        let commitment = commitment(devices, &asked.nonce);
        let id = format!("hello:{}:{}", hex::encode(commitment), asked.asked_at_ms);
        let hello = proto::HistoryHello {
            name: label.name.clone(),
            model: label.model.clone(),
            commitment: commitment.to_vec(),
        };
        self.tell_history(device, &id, Note::Hello(hello))
    }

    /// Sends one note, once for each `id`. A device that is gone from the list
    /// is told nothing, and what was agreed with it is dropped soon after.
    pub(super) fn tell_history(
        &mut self,
        device: &MemberId,
        id: &str,
        note: Note,
    ) -> Result<(), ClientError> {
        let id = note_id(id);
        let told = self.execute(ClientCommand::tell_device_of_history(
            format!("history-note:{id}"),
            id,
            *device,
            note,
            self.advertised_relays(),
        )?);
        match told {
            Err(ClientError::Core(CoreError::Directory(_))) => Ok(()),
            told => told,
        }
    }

    pub(in crate::client) fn read_history_note(
        &mut self,
        event_id: &str,
        sender: &[u8],
        note: &proto::HistoryNote,
    ) -> Result<Reading, ClientError> {
        let from = MemberId::from_bytes(sender)?;
        if self.history().is_none() {
            return Ok(Reading::NOTHING);
        }
        self.drop_stale_approvals()?;
        let (Some(person), Some(note)) = (self.own_person()?, &note.body) else {
            return Ok(Reading::NOTHING);
        };
        let heard = match note {
            Note::Hello(hello) => self.hear_hello(event_id, &person, &from, hello),
            Note::Challenge(challenge) => self.hear_challenge(event_id, &person, &from, challenge),
            Note::Reveal(nonce) => self.hear_reveal(&from, nonce),
            Note::AnsweredMemberId(device) => self.hear_answer(&person, &from, device),
            Note::Bundle(bundle) => self.hear_bundle(&person, &from, bundle),
            Note::Taken(progress) => self.hear_taken(&from, progress),
            Note::Missing(progress) => self.hear_missing(&from, progress),
        };
        match heard {
            Err(error) if stopped_here(&error) => Err(error),
            _ => Ok(Reading::NOTHING),
        }
    }

    /// A newer device asks. Another commitment than the one held starts over,
    /// and with that ends an approval: the code the user saw is not its code any
    /// more. "Not now" stands.
    fn hear_hello(
        &mut self,
        event_id: &str,
        person: &Person,
        from: &MemberId,
        hello: &proto::HistoryHello,
    ) -> Result<(), ClientError> {
        let Ok(commitment) = <[u8; 32]>::try_from(hello.commitment.as_slice()) else {
            return Ok(());
        };
        let Some(added_version) = added_version(person, from) else {
            return Ok(());
        };
        if !self.may_give_history(person, from) {
            return Ok(());
        }
        let id = key(from);
        let held = self.directory.approvals.requests.get(&id);
        let challenge = match held {
            Some(held) if held.commitment == commitment => held.challenge,
            held => {
                let answer = match held.map(|held| &held.answer) {
                    Some(Answer::NotNow) => Answer::NotNow,
                    _ => Answer::Waiting,
                };
                let Some(tries) = one_more(held.map(|held| &held.tries)) else {
                    return Ok(());
                };
                let challenge = nonce()?;
                let request = Request {
                    tries,
                    label: Label {
                        name: card::sanitize_name(&hello.name),
                        model: card::sanitize_name(&hello.model),
                    },
                    added_version,
                    commitment,
                    challenge,
                    nonce: None,
                    asked_at_ms: now_ms(),
                    is_reported: false,
                    answer,
                };
                if let Some(held) = self.directory.approvals.requests.insert(id, request) {
                    self.close_prompt(&key(from), &held);
                    self.directory.approvals.end(&key(from), &held);
                }
                self.save()?;
                self.withdraw_notes()?;
                challenge
            }
        };
        self.tell_history(from, event_id, Note::Challenge(challenge.to_vec()))
    }

    /// The older device answered. This one opens its commitment for one
    /// challenge only. A second one means that the older device started over, so
    /// this one does too, with a nonce nobody has seen.
    fn hear_challenge(
        &mut self,
        event_id: &str,
        person: &Person,
        from: &MemberId,
        challenge: &[u8],
    ) -> Result<(), ClientError> {
        let Ok(challenge) = Nonce::try_from(challenge) else {
            return Ok(());
        };
        let id = key(from);
        let Some(asked) = self.directory.approvals.asked.get_mut(&id) else {
            return Ok(());
        };
        if !person.speaks_through(from) {
            return Ok(());
        }
        match asked.challenge {
            None => {
                asked.challenge = Some(challenge);
                self.save()?;
            }
            Some(held) if held == challenge => {}
            Some(_) => {
                let Some(tries) = one_more(Some(&asked.tries)) else {
                    return Ok(());
                };
                self.start_over(person, &id, tries)?;
                return self.say_hello(from);
            }
        }
        let nonce = self.directory.approvals.asked[&id].nonce;
        self.tell_history(from, event_id, Note::Reveal(nonce.to_vec()))
    }

    fn hear_reveal(&mut self, from: &MemberId, nonce: &[u8]) -> Result<(), ClientError> {
        let me = self.member_id();
        let request = self.directory.approvals.requests.get_mut(&key(from));
        let (Some(request), Ok(nonce)) = (request, Nonce::try_from(nonce)) else {
            return Ok(());
        };
        let devices = Devices {
            new: from,
            older: &me,
        };
        if request.nonce.is_some() || commitment(devices, &nonce) != request.commitment {
            return Ok(());
        }
        request.nonce = Some(nonce);
        self.save()
    }

    /// Tells the user's other older devices that the user answered for
    /// `device`, so they stop asking. It approves nothing there.
    pub(super) fn tell_of_answer(
        &mut self,
        person: &Person,
        device: &MemberId,
    ) -> Result<(), ClientError> {
        let me = self.member_id();
        let answered = format!("answered:{}", crate::client::new_uuid());
        for other in person.effective_devices() {
            if other != me && other != *device && person.is_older(&other, device) {
                let note = Note::AnsweredMemberId(device.as_bytes().to_vec());
                self.tell_history(&other, &format!("{answered}:{}", key(&other)), note)?;
            }
        }
        Ok(())
    }

    fn hear_answer(
        &mut self,
        person: &Person,
        from: &MemberId,
        device: &[u8],
    ) -> Result<(), ClientError> {
        let device = MemberId::from_bytes(device)?;
        let id = key(&device);
        if !person.speaks_through(from) || !person.is_older(from, &device) {
            return Ok(());
        }
        let Some(request) = self.directory.approvals.requests.get(&id).cloned() else {
            return Ok(());
        };
        if !matches!(request.answer, Answer::Waiting) {
            return Ok(());
        }
        self.close_prompt(&id, &request);
        self.answer(&id, Answer::Elsewhere)
    }
}

pub(super) fn note_id(id: &str) -> String {
    derived_uuid(format!("history-note:{id}").as_bytes())
}

/// Counts another try, or refuses it when the day had enough.
fn one_more(tries: Option<&Tries>) -> Option<Tries> {
    let now = now_ms();
    match tries {
        Some(tries) if now < tries.since_ms + DAY_MS => (tries.count < MAX_TRIES_PER_DAY)
            .then_some(Tries {
                count: tries.count + 1,
                ..*tries
            }),
        _ => Some(Tries {
            since_ms: now,
            count: 1,
        }),
    }
}

fn nonce() -> Result<Nonce, ClientError> {
    let mut nonce = Nonce::default();
    getrandom::getrandom(&mut nonce).map_err(|_| HistoryError::Entropy)?;
    Ok(nonce)
}
