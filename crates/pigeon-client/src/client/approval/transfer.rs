// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Moving old messages to an approved device. The older device numbers its
//! bundles and keeps a few in flight until the new one says it has them, going
//! back to one that got lost (go-back-N). Each step is saved before the next,
//! so either device can stop anywhere and go on from there.
//!
//! The relay hub moves the bytes between the steps, with the client unlocked.

use pigeon_core::{wire_proto as proto, ClientCommand, MemberId, Person};
use proto::history_note::Body as Note;
use zeroize::Zeroizing;

use super::handshake::{note_id, REPEAT_AFTER_MS};
use super::state::{Answer, Asked, Request, Sending, Sent, Tally, TransferId, Waiting};
use super::{key, NO_HISTORY};
use crate::attachment::Attachment;
use crate::client::{new_uuid, now_ms, Client, ClientError};
use crate::history::handover::{Bundle, Cursor};
use crate::history::takeover::MAX_BUNDLE_BYTES;
use crate::history::{HistoryError, HistoryKey};

/// Bundles on their way at once.
const WINDOW: usize = 4;
/// The most one approval sends. The relay gives a mailbox 1 GiB for 30 days,
/// which attachments from other people need too.
const MAX_SENT_BYTES: u64 = 256 * 1024 * 1024;
/// How often a bundle is made again before its relay counts as broken.
const MAX_MADE_AGAIN: u32 = 5;

pub(crate) enum Job {
    Upload(Upload),
    Fetch(Fetch),
}

/// A mailbox and the relays it is read on.
type Route = ([u8; 32], Vec<String>);

/// A sealed bundle to store for `device`.
pub(crate) struct Upload {
    device: MemberId,
    pub(crate) mailbox: [u8; 32],
    pub(crate) relays: Vec<String>,
    pub(crate) bundle: Bundle,
    from: Cursor,
    sequence: u64,
}

/// A bundle to get, which `device` stored.
pub(crate) struct Fetch {
    device: MemberId,
    pub(crate) entries: Attachment,
    sequence: u64,
}

pub(crate) enum Fetched {
    Bytes(Zeroizing<Vec<u8>>),
    /// The relay no longer has it, or has something else.
    Gone,
}

impl Request {
    /// The notes about bundles that the device may not have yet.
    pub(super) fn bundle_notes(&self) -> Vec<String> {
        match &self.answer {
            Answer::Approved(sending) => {
                let sent = sending.unacknowledged.iter();
                sent.flat_map(|sent| sent.note_ids.clone()).collect()
            }
            _ => Vec::new(),
        }
    }
}

impl Client {
    /// Devices this one has something to send to, to fetch from, or to tell.
    pub(crate) fn devices_to_hand_over(&mut self) -> Result<Vec<MemberId>, ClientError> {
        if self.is_exported() || self.history().is_none() {
            return Ok(Vec::new());
        }
        self.ask_older_devices()?;
        self.drop_stale_approvals()?;
        let approvals = &self.directory.approvals;
        let receiving = approvals
            .asked
            .iter()
            .filter(|(_, asked)| asked.told_taken < asked.taken || !asked.waiting.is_empty())
            .map(|(device, _)| device);
        let sending = approvals
            .requests
            .iter()
            .filter(|(_, request)| {
                matches!(&request.answer, Answer::Approved(sending) if !sending.tally.is_finished)
            })
            .map(|(device, _)| device);
        receiving
            .chain(sending)
            .map(|id| super::member(id))
            .collect()
    }

    /// What to move next for `device`. It is asked for again after each job, so
    /// a device that left the list in between gets nothing more.
    pub(crate) fn next_job(&mut self, device: &MemberId) -> Result<Option<Job>, ClientError> {
        self.require_not_exported()?;
        self.drop_stale_approvals()?;
        self.tell_taken(device)?;
        if let Some(fetch) = self.next_fetch(device)? {
            return Ok(Some(Job::Fetch(fetch)));
        }
        self.tell_of_bundles(device)?;
        Ok(self.next_upload(device)?.map(Job::Upload))
    }

    // MARK: - The older device

    pub(super) fn start_sending(&self) -> Result<Sending, ClientError> {
        let history = self.history().ok_or(NO_HISTORY)?;
        let mut id = TransferId::default();
        getrandom::getrandom(&mut id).map_err(|_| HistoryError::Entropy)?;
        Ok(Sending {
            id,
            key: HistoryKey::generate(None, now_ms())?.to_secret_bytes(),
            since: history.newest_row()?,
            cursor: Cursor::Registers(None),
            sequence: 0,
            is_last_made: false,
            unacknowledged: Vec::new(),
            bytes: 0,
            made_again: 0,
            tally: Tally::default(),
        })
    }

    fn sending(&self, device: &MemberId) -> Option<&Sending> {
        match &self.directory.approvals.requests.get(&key(device))?.answer {
            Answer::Approved(sending) if !sending.tally.is_finished => Some(sending),
            _ => None,
        }
    }

    fn sending_mut(&mut self, device: &MemberId) -> Option<&mut Sending> {
        let requests = &mut self.directory.approvals.requests;
        match &mut requests.get_mut(&key(device))?.answer {
            Answer::Approved(sending) if !sending.tally.is_finished => Some(sending),
            _ => None,
        }
    }

    fn next_upload(&mut self, device: &MemberId) -> Result<Option<Upload>, ClientError> {
        let Some(sending) = self.sending(device) else {
            return Ok(None);
        };
        if sending.is_last_made || sending.unacknowledged.len() >= WINDOW {
            return Ok(None);
        }
        let (from, since) = (sending.cursor, sending.since);
        let sequence = sending.sequence + 1;
        let secret = HistoryKey::from_secret_bytes(&sending.key);
        let me = self.member_id();
        let Some((mailbox, relays)) = self.history_route(device)? else {
            return Ok(None);
        };
        if from == Cursor::Registers(None) {
            let contacts = self.contact_facts()?;
            let history = self.history_mut().ok_or(NO_HISTORY)?;
            history.record_contacts(&me, contacts, now_ms())?;
        }
        let secret = secret.ok_or(pigeon_core::Error::Serialization)?;
        let history = self.history().ok_or(NO_HISTORY)?;
        Ok(Some(Upload {
            device: *device,
            mailbox,
            relays,
            bundle: history.hand_over(&secret, &me, from, since)?,
            from,
            sequence,
        }))
    }

    /// Where `device` reads its mail.
    fn history_route(&self, device: &MemberId) -> Result<Option<Route>, ClientError> {
        let person = self.own_person()?;
        let card = person
            .as_ref()
            .and_then(|person| person.list()?.card_of(device));
        Ok(card.map(|card| {
            let told = self.directory.own_device_relays.get(&key(device));
            let relays = told.map_or_else(|| card.relay_urls().to_vec(), Clone::clone);
            (card.mailbox_address(), relays)
        }))
    }

    /// Notes that a relay stored the bundle, and tells the new device. Does
    /// nothing if the approval ended or started over while it was uploading.
    pub(crate) fn uploaded(
        &mut self,
        upload: &Upload,
        entries: &Attachment,
    ) -> Result<(), ClientError> {
        self.drop_stale_approvals()?;
        let Some(sending) = self.sending_mut(&upload.device) else {
            return Ok(());
        };
        if sending.sequence + 1 != upload.sequence || sending.cursor != upload.from {
            return Ok(());
        }
        sending.bytes += upload.bundle.bytes.len() as u64;
        let is_last = upload.bundle.is_last || sending.bytes >= MAX_SENT_BYTES;
        sending.is_last_made = is_last;
        sending.sequence = upload.sequence;
        sending.cursor = upload.bundle.next;
        sending.unacknowledged.push(Sent {
            sequence: upload.sequence,
            entries: entries.to_bytes(),
            from: upload.from,
            messages: upload.bundle.messages,
            is_last,
            told_at_ms: None,
            note_ids: Vec::new(),
        });
        self.save()?;
        self.tell_of_bundles(&upload.device)
    }

    /// Tells the new device of each bundle it was not told of, or did not take
    /// for a day.
    fn tell_of_bundles(&mut self, device: &MemberId) -> Result<(), ClientError> {
        let now = now_ms();
        let Some(sending) = self.sending(device) else {
            return Ok(());
        };
        let (id, secret) = (sending.id, sending.key.clone());
        let is_due = |sent: &&Sent| {
            sent.told_at_ms
                .is_none_or(|told| told + REPEAT_AFTER_MS < now)
        };
        let due: Vec<_> = sending
            .unacknowledged
            .iter()
            .filter(is_due)
            .cloned()
            .collect();
        for sent in due {
            let bundle = proto::HistoryBundle {
                sequence: sent.sequence,
                entries: sent.entries,
                key: secret.to_vec(),
                is_last: sent.is_last,
                transfer_id: id.to_vec(),
            };
            let note = format!("bundle:{}", new_uuid());
            // Saved first: taking a note back needs its id, and one that was
            // never sent is told again.
            let Some(sending) = self.sending_mut(device) else {
                return Ok(());
            };
            if sent.told_at_ms.is_some() {
                sending.made_again = 0;
            }
            let mut bundles = sending.unacknowledged.iter_mut();
            if let Some(told) = bundles.find(|bundle| bundle.sequence == sent.sequence) {
                told.note_ids.push(note_id(&note));
            }
            self.save()?;
            self.tell_history(device, &note, Note::Bundle(bundle))?;
            let told = self.sending_mut(device).and_then(|sending| {
                let mut bundles = sending.unacknowledged.iter_mut();
                bundles.find(|bundle| bundle.sequence == sent.sequence)
            });
            if let Some(told) = told {
                told.told_at_ms = Some(now);
                self.save()?;
            }
        }
        Ok(())
    }

    /// Takes back what no relay has yet.
    pub(super) fn withdraw_notes(
        &mut self,
        device: &MemberId,
        note_ids: Vec<String>,
    ) -> Result<(), ClientError> {
        if note_ids.is_empty() {
            return Ok(());
        }
        let command = format!("history-withdraw:{}", new_uuid());
        self.execute(ClientCommand::withdraw_history_notes(
            command, *device, note_ids,
        )?)
    }

    pub(super) fn hear_taken(
        &mut self,
        from: &MemberId,
        progress: &proto::HistoryProgress,
    ) -> Result<(), ClientError> {
        let taken = progress.sequence;
        let Some(sending) = self.sending_mut(from) else {
            return Ok(());
        };
        if progress.transfer_id != sending.id || taken > sending.sequence {
            return Ok(());
        }
        let is_taken = |sent: &Sent| sent.sequence <= taken;
        let news = sending.unacknowledged.iter().filter(|sent| is_taken(sent));
        let messages: u64 = news.map(|sent| sent.messages).sum();
        sending.unacknowledged.retain(|sent| !is_taken(sent));
        sending.made_again = 0;
        sending.tally.messages += messages;
        if sending.is_last_made && sending.unacknowledged.is_empty() {
            sending.tally.is_finished = true;
            sending.key = Zeroizing::default();
        }
        self.save()
    }

    pub(super) fn hear_missing(
        &mut self,
        from: &MemberId,
        progress: &proto::HistoryProgress,
    ) -> Result<(), ClientError> {
        let sequence = progress.sequence;
        let Some(sending) = self.sending_mut(from) else {
            return Ok(());
        };
        if progress.transfer_id != sending.id {
            return Ok(());
        }
        let mut bundles = sending.unacknowledged.iter();
        let Some(lost) = bundles.position(|sent| sent.sequence == sequence) else {
            return Ok(());
        };
        if sending.made_again >= MAX_MADE_AGAIN {
            return Ok(());
        }
        sending.made_again += 1;
        sending.cursor = sending.unacknowledged[lost].from;
        sending.sequence = sequence - 1;
        sending.is_last_made = false;
        sending.unacknowledged.truncate(lost);
        self.save()
    }

    // MARK: - The new device

    /// Notes a bundle, if this device asked `from` and answered its challenge.
    /// There is never a gap: what is out of turn is told of again.
    pub(super) fn hear_bundle(
        &mut self,
        person: &Person,
        from: &MemberId,
        bundle: &proto::HistoryBundle,
    ) -> Result<(), ClientError> {
        let is_confirmed = person.speaks_through(from);
        let entries = Attachment::from_bytes(&bundle.entries);
        let (Ok(entries), Ok(transfer)) = (entries, bundle.transfer_id.as_slice().try_into())
        else {
            return Ok(());
        };
        let Some(asked) = self.directory.approvals.asked.get_mut(&key(from)) else {
            return Ok(());
        };
        if !is_confirmed || asked.challenge.is_none() || entries.size() > MAX_BUNDLE_BYTES {
            return Ok(());
        }
        if transfer != asked.transfer {
            // A late note of an approval that ended is no reason to start over.
            if bundle.sequence != 1 {
                return Ok(());
            }
            asked.transfer = transfer;
            asked.waiting.clear();
            (asked.taken, asked.told_taken) = (0, 0);
            asked.tally = Tally::default();
        }
        asked.asked_at_ms = now_ms();
        if bundle.sequence <= asked.taken {
            asked.told_taken = 0;
            return self.save();
        }
        let last = asked.waiting.keys().last().copied().unwrap_or(asked.taken);
        if bundle.sequence > last + 1 || bundle.sequence > asked.taken + WINDOW as u64 {
            return Ok(());
        }
        asked.waiting.insert(
            bundle.sequence,
            Waiting {
                entries: entries.to_bytes(),
                key: Zeroizing::new(bundle.key.clone()),
                is_last: bundle.is_last,
            },
        );
        self.save()
    }

    fn asked_mut(&mut self, device: &MemberId) -> Option<&mut Asked> {
        self.directory.approvals.asked.get_mut(&key(device))
    }

    fn next_fetch(&mut self, device: &MemberId) -> Result<Option<Fetch>, ClientError> {
        let next = self.asked_mut(device).and_then(|asked| {
            let (sequence, waiting) = asked.waiting.first_key_value()?;
            Some((*sequence, waiting.entries.clone()))
        });
        let Some((sequence, entries)) = next else {
            return Ok(None);
        };
        let entries = Attachment::from_bytes(&entries)
            .ok()
            .filter(|entries| self.check_blob_relay(entries.pointer().relay_url()).is_ok());
        let Some(entries) = entries else {
            self.ask_again(device, sequence)?;
            return Ok(None);
        };
        Ok(Some(Fetch {
            device: *device,
            entries,
            sequence,
        }))
    }

    /// Takes what was fetched into history, and only then tells the older
    /// device. After a crash in between, taking it in again changes nothing.
    pub(crate) fn fetched(&mut self, fetch: &Fetch, fetched: Fetched) -> Result<(), ClientError> {
        self.drop_stale_approvals()?;
        let device = fetch.device;
        let waiting = self.asked_mut(&device).and_then(|asked| {
            let waiting = asked.waiting.get(&fetch.sequence)?;
            (waiting.entries == fetch.entries.to_bytes()).then(|| waiting.clone())
        });
        let Some(waiting) = waiting else {
            return Ok(());
        };
        let Fetched::Bytes(bytes) = fetched else {
            return self.ask_again(&device, fetch.sequence);
        };
        let (me, contacts) = (self.member_id(), self.contact_facts()?);
        let history = self.history_mut().ok_or(NO_HISTORY)?;
        // The older device cannot rename those.
        history.record_contacts(&me, contacts, now_ms())?;
        let messages = match HistoryKey::from_secret_bytes(&waiting.key) {
            Some(key) => history.take_over(&bytes, &key, device, now_ms())?,
            None => None,
        };
        if let Some(asked) = self.asked_mut(&device) {
            let Some(messages) = messages else {
                // A newer version wrote it. The older device tells of it again
                // each day, and this one may be updated by then.
                asked.waiting.clear();
                return self.save();
            };
            asked.waiting.remove(&fetch.sequence);
            asked.taken = fetch.sequence;
            asked.tally.messages += messages;
            asked.tally.is_finished = waiting.is_last;
        }
        self.save()?;
        self.tell_taken(&device)
    }

    fn ask_again(&mut self, device: &MemberId, sequence: u64) -> Result<(), ClientError> {
        let Some(asked) = self.asked_mut(device) else {
            return Ok(());
        };
        asked.waiting.retain(|waiting, _| *waiting < sequence);
        let progress = progress(&asked.transfer, sequence);
        self.save()?;
        let id = format!("missing:{}", new_uuid());
        self.tell_history(device, &id, Note::Missing(progress))
    }

    fn tell_taken(&mut self, device: &MemberId) -> Result<(), ClientError> {
        let (transfer, taken) = match self.asked_mut(device) {
            Some(asked) if asked.told_taken < asked.taken => (asked.transfer, asked.taken),
            _ => return Ok(()),
        };
        let id = format!("taken:{}", new_uuid());
        self.tell_history(device, &id, Note::Taken(progress(&transfer, taken)))?;
        if let Some(asked) = self.asked_mut(device) {
            asked.told_taken = taken;
        }
        self.save()
    }
}

fn progress(transfer: &TransferId, sequence: u64) -> proto::HistoryProgress {
    proto::HistoryProgress {
        transfer_id: transfer.to_vec(),
        sequence,
    }
}
