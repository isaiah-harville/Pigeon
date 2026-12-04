use std::collections::BTreeSet;

use super::{GroupId, GroupMessageId};
use crate::Error;
use crate::identity::SigningPublicKey;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GroupDeliveryState {
    Sending,
    Sent,
    DeliveredTo { delivered: usize, intended: usize },
    Delivered,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DeliveryLedger {
    group_id: GroupId,
    message_id: GroupMessageId,
    epoch: u64,
    original_sender: SigningPublicKey,
    intended: BTreeSet<SigningPublicKey>,
    acknowledged: BTreeSet<SigningPublicKey>,
    sent: bool,
}

impl DeliveryLedger {
    pub fn new(
        group_id: GroupId,
        message_id: GroupMessageId,
        epoch: u64,
        original_sender: SigningPublicKey,
        intended: Vec<SigningPublicKey>,
    ) -> Result<Self, Error> {
        let intended: BTreeSet<_> = intended.into_iter().collect();
        if intended.is_empty() || intended.contains(&original_sender) {
            return Err(Error::InvalidKey);
        }
        Ok(Self {
            group_id,
            message_id,
            epoch,
            original_sender,
            intended,
            acknowledged: BTreeSet::new(),
            sent: false,
        })
    }

    pub fn state(&self) -> GroupDeliveryState {
        let delivered = self.acknowledged.len();
        if delivered == self.intended.len() {
            GroupDeliveryState::Delivered
        } else if delivered > 0 {
            GroupDeliveryState::DeliveredTo {
                delivered,
                intended: self.intended.len(),
            }
        } else if self.sent {
            GroupDeliveryState::Sent
        } else {
            GroupDeliveryState::Sending
        }
    }

    pub fn mark_sent(&mut self) {
        self.sent = true;
    }

    pub fn acknowledge(
        &mut self,
        authenticated_sender: SigningPublicKey,
        claimed_original_sender: SigningPublicKey,
        claimed_message_id: GroupMessageId,
    ) -> Result<bool, Error> {
        if claimed_original_sender != self.original_sender
            || claimed_message_id != self.message_id
            || !self.intended.contains(&authenticated_sender)
        {
            return Err(Error::InvalidSignature);
        }
        Ok(self.acknowledged.insert(authenticated_sender))
    }

    pub fn group_id(&self) -> GroupId {
        self.group_id
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }
}
