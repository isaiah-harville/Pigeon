// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Changing relays. The new card goes to every contact inside their chat,
//! and a dropped relay is read until nothing can still arrive there.

use pigeon_core::{wire_proto as proto, ClientCommand, MemberId};

use super::quiet::quiet_id;
use super::{new_uuid, now_ms, validate_relays, Client, ClientError, Relationship};
use crate::card;
use crate::directory::{Contact, DroppedRelay};

/// How long a dropped relay is read at most: the relay's default envelope
/// lifetime (`PIGEON_RELAY_TTL_SECS` in `pigeon-relay`), after which it has
/// deleted anything left for this mailbox.
pub const DROPPED_RELAY_TTL_MS: i64 = 30 * 24 * 3600 * 1000;

/// What a contact's card update did.
pub(super) enum CardUpdate {
    /// It is the newest, and names these relays.
    Applied(Vec<String>),
    Older,
    /// The card names someone other than the sender.
    Forged,
}

impl Client {
    /// Replaces the relays this user reads and advertises, and sends the new
    /// card to every contact. A relay that is dropped stays readable (see
    /// [`Client::reading_relays`]) until contacts have the new card and it
    /// has nothing left. The change reaches the hub the next time it starts.
    pub fn set_relays(&mut self, relays: Vec<String>) -> Result<(), ClientError> {
        validate_relays(&relays)?;
        if relays == self.directory.relays {
            return self.announce_move();
        }
        self.note_relays()?;
        let now = now_ms();
        let previous = std::mem::replace(&mut self.directory.relays, relays);
        self.directory
            .dropped
            .retain(|dropped| !self.directory.relays.contains(&dropped.url));
        for url in previous {
            if !self.directory.relays.contains(&url)
                && !self.directory.dropped.iter().any(|d| d.url == url)
            {
                self.directory.dropped.push(DroppedRelay {
                    url,
                    dropped_at_ms: now,
                    awaiting: Vec::new(),
                    push_token: self.directory.push_token.clone(),
                });
            }
        }
        self.directory.pending_move = Some(new_uuid());
        self.save()?;
        self.note_relays()?;
        self.announce_move()
    }

    /// Sends the current card to every contact, if a relay change has not
    /// been announced yet. Command ids derive from the move and the contact,
    /// so finishing an announcement a crash interrupted sends nothing twice.
    pub(super) fn announce_move(&mut self) -> Result<(), ClientError> {
        let Some(move_id) = self.directory.pending_move.clone() else {
            return Ok(());
        };
        let card = self.card()?;
        let issued_at_ms = u64::try_from(now_ms()).unwrap_or_default();
        let contacts: Vec<Contact> = self
            .directory
            .contacts
            .iter()
            .filter(|contact| contact.relationship == Relationship::Contact)
            .cloned()
            .collect();
        let mut awaiting = Vec::new();
        for contact in contacts {
            let member = contact.member()?;
            let id = quiet_id(&move_id, &member);
            self.execute(ClientCommand::send_direct_contact_card_update(
                &id,
                member,
                card.clone(),
                issued_at_ms,
            )?)?;
            awaiting.push(id);
        }
        for dropped in &mut self.directory.dropped {
            dropped.awaiting = awaiting.clone();
        }
        self.directory.pending_move = None;
        self.note_quiet_seed(&move_id);
        self.save()
    }

    /// The relays to read: the advertised ones, then any dropped relay that
    /// may still hold mail.
    pub fn reading_relays(&self) -> Vec<String> {
        let now = now_ms();
        let mut relays = self.directory.relays.clone();
        relays.extend(
            self.directory
                .dropped
                .iter()
                .filter(|dropped| now < dropped.dropped_at_ms + DROPPED_RELAY_TTL_MS)
                .map(|dropped| dropped.url.clone()),
        );
        relays
    }

    /// Whether `url` is one of [`Client::reading_relays`].
    pub fn is_reading(&self, url: &str) -> bool {
        self.reading_relays().iter().any(|relay| relay == url)
    }

    /// Whether `url` is a dropped relay still being read.
    pub fn is_draining(&self, url: &str) -> bool {
        !self.directory.relays.iter().any(|relay| relay == url) && self.is_reading(url)
    }

    /// Whether [`Client::relay_drained`] would stop reading `url`.
    pub(crate) fn may_leave(&self, url: &str) -> bool {
        let advertised = self.directory.relays.iter().any(|relay| relay == url);
        let dropped = &self.directory.dropped;
        let awaited = dropped
            .iter()
            .any(|dropped| dropped.url == url && !dropped.awaiting.is_empty());
        !advertised && !(awaited && self.is_reading(url))
    }

    /// The hub reports that a dropped relay had nothing for this mailbox.
    /// Returns whether to stop reading it: every contact has acknowledged
    /// the card that left it out, or it is past its lifetime, or it is no
    /// longer dropped. A push token it has not confirmed forgetting by then
    /// stays there until APNs reports it dead or the relay expires it, 90 days
    /// after it was last registered.
    pub fn relay_drained(&mut self, url: &str) -> Result<bool, ClientError> {
        let left = self.may_leave(url);
        if left {
            self.directory
                .push_removals
                .retain(|removal| removal.relay != url);
        }
        if left || !self.is_draining(url) {
            self.directory.dropped.retain(|dropped| dropped.url != url);
            self.save()?;
            return Ok(true);
        }
        Ok(false)
    }

    /// Notes a delivery receipt. Returns whether it was for a card update,
    /// which a host never sent and so is not told about.
    pub(super) fn card_update_delivered(&mut self, message_id: &str) -> Result<bool, ClientError> {
        let mut found = false;
        for dropped in &mut self.directory.dropped {
            let before = dropped.awaiting.len();
            dropped.awaiting.retain(|id| id != message_id);
            found |= dropped.awaiting.len() != before;
        }
        if found {
            self.save()?;
        }
        Ok(found)
    }

    /// Applies a contact's card update the way a re-added card is applied:
    /// only where to deliver changes. Reading the newest update again answers
    /// the same.
    pub(super) fn apply_card_update(
        &mut self,
        sender: &MemberId,
        contact: &Contact,
        update: &proto::DirectContactCardUpdate,
    ) -> Result<CardUpdate, ClientError> {
        let Ok(card) = card::verify(&update.contact_card) else {
            return Ok(CardUpdate::Forged);
        };
        if card.member_id != *sender {
            return Ok(CardUpdate::Forged);
        }
        let applied = self
            .directory
            .card_updates
            .get(&contact.member_id)
            .copied()
            .unwrap_or_default();
        if update.issued_at_ms < applied {
            return Ok(CardUpdate::Older);
        }
        if update.issued_at_ms > applied {
            self.refresh_relays(contact.clone(), &card)?;
            self.directory
                .card_updates
                .insert(contact.member_id.clone(), update.issued_at_ms);
            self.save()?;
        }
        Ok(CardUpdate::Applied(card.relay_urls))
    }
}
