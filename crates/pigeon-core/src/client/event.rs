use prost::Message;

use crate::wire::proto;

#[derive(Clone, Debug)]
pub struct AppEvent {
    pub(crate) inner: proto::AppEvent,
}

impl AppEvent {
    pub fn encode(&self) -> Vec<u8> {
        self.inner.encode_to_vec()
    }
}

#[derive(Clone, Debug)]
pub struct OutboundItem {
    pub(crate) inner: proto::OutboundItem,
}

impl OutboundItem {
    pub fn encode(&self) -> Vec<u8> {
        self.inner.encode_to_vec()
    }
}

#[derive(Clone, Debug)]
pub struct ClientOutput {
    pub checkpoint_generation: u64,
    pub events: Vec<AppEvent>,
    pub outbound: Vec<OutboundItem>,
    pub group_message_outcome: GroupMessageOutcome,
    pub invite_envelope_outcome: GroupInviteEnvelopeOutcome,
    /// The coordinator entry waits, so its command may run again.
    pub(crate) is_held: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GroupInviteEnvelopeOutcome {
    Unspecified,
    Accepted,
    Rejected,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GroupMessageOutcome {
    Unspecified,
    Accepted,
    Rejected,
}

#[derive(Clone, Debug)]
pub struct ClientSnapshot {
    pub(crate) inner: proto::ClientSnapshot,
}

impl ClientSnapshot {
    pub fn encode(&self) -> Vec<u8> {
        self.inner.encode_to_vec()
    }

    pub fn into_proto(self) -> proto::ClientSnapshot {
        self.inner
    }
}

impl ClientOutput {
    pub(crate) fn empty(checkpoint_generation: u64) -> Self {
        Self {
            checkpoint_generation,
            events: Vec::new(),
            outbound: Vec::new(),
            group_message_outcome: GroupMessageOutcome::Unspecified,
            invite_envelope_outcome: GroupInviteEnvelopeOutcome::Unspecified,
            is_held: false,
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        proto::ClientOutput {
            checkpoint_generation: self.checkpoint_generation,
            events: self
                .events
                .iter()
                .map(|event| event.inner.clone())
                .collect(),
            outbound: self
                .outbound
                .iter()
                .map(|item| item.inner.clone())
                .collect(),
            group_message_outcome: match self.group_message_outcome {
                GroupMessageOutcome::Unspecified => proto::GroupMessageOutcome::Unspecified,
                GroupMessageOutcome::Accepted => proto::GroupMessageOutcome::Accepted,
                GroupMessageOutcome::Rejected => proto::GroupMessageOutcome::Rejected,
            } as i32,
            invite_envelope_outcome: match self.invite_envelope_outcome {
                GroupInviteEnvelopeOutcome::Unspecified => {
                    proto::GroupInviteEnvelopeOutcome::Unspecified
                }
                GroupInviteEnvelopeOutcome::Accepted => proto::GroupInviteEnvelopeOutcome::Accepted,
                GroupInviteEnvelopeOutcome::Rejected => proto::GroupInviteEnvelopeOutcome::Rejected,
            } as i32,
        }
        .encode_to_vec()
    }
}
