// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Telling a device that it was just linked. It waits for nothing else, so the
//! link counts as under way until a relay has the notice.

use std::collections::{BTreeMap, BTreeSet};

use pigeon_core::ContactCard;
use serde::{Deserialize, Serialize};

use super::state::{Attempt, Side};
use super::{LinkStep, PendingLink, member};
use crate::client::{Client, ClientError};

/// The devices linked here that may not know it yet.
#[derive(Default, Serialize, Deserialize)]
pub(super) struct Notices {
    by_device: BTreeMap<String, Notice>,
    /// The device whose link the host still sees as under way.
    shown: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Notice {
    name: String,
    expires_at_ms: i64,
    /// Everything that was queued for the device when it was linked.
    item_ids: BTreeSet<String>,
}

impl Notices {
    /// The host goes on without waiting. The notices still leave at once.
    pub(super) fn hide(&mut self) -> bool {
        self.shown.take().is_some()
    }
}

impl Client {
    /// Notes what is queued for the device that `attempt` has just linked.
    pub(super) fn keep_notice(&mut self, attempt: &Attempt) -> Result<(), ClientError> {
        let Side::Existing(scan) = &attempt.side else {
            return Ok(());
        };
        let mailbox = ContactCard::decode(&scan.card)?.mailbox_address();
        let queued = self.pending_deposits()?;
        let notice = Notice {
            name: scan.name.clone(),
            expires_at_ms: attempt.expires_at_ms,
            item_ids: queued
                .iter()
                .filter(|deposit| deposit.recipient == mailbox)
                .map(|deposit| deposit.item_id.clone())
                .collect(),
        };
        let notices = &mut self.directory.linking.notices;
        notices.by_device.retain(|_, notice| {
            let mut left = queued.iter();
            left.any(|deposit| notice.item_ids.contains(&deposit.item_id))
        });
        notices.by_device.insert(scan.device.clone(), notice);
        notices.shown = Some(scan.device.clone());
        Ok(())
    }

    pub(in crate::client) fn tells_of_link(&self, item_id: &str) -> bool {
        let mut notices = self.directory.linking.notices.by_device.values();
        notices.any(|notice| notice.item_ids.contains(item_id))
    }

    /// The last link, while its device has still to be told.
    pub(super) fn untold_link(&self) -> Result<Option<PendingLink>, ClientError> {
        let notices = &self.directory.linking.notices;
        let shown = notices.shown.as_ref();
        let Some((device, notice)) = shown.and_then(|shown| notices.by_device.get_key_value(shown))
        else {
            return Ok(None);
        };
        let mut queued = self.snapshot()?.pending_outbound.into_iter();
        let is_queued = queued
            .any(|item| notice.item_ids.contains(&item.item_id) && !self.is_stored(&item.item_id));
        if !is_queued || !self.linked_ids().contains(device) {
            return Ok(None);
        }
        Ok(Some(PendingLink {
            device: Some(member(device)?),
            name: notice.name.clone(),
            step: LinkStep::Finishing,
            expires_at_ms: notice.expires_at_ms,
        }))
    }
}
