use crate::client::AppEvent;
use crate::wire::{MAX_PENDING_OUTBOUND_ENTRIES, PROTOCOL_VERSION, proto};

mod acknowledgements;
mod changes;
mod future;
mod messages;
mod reactions;

/// Remembers a group relay entry so a second copy of it changes nothing.
fn record_processed(
    candidate: &mut proto::ClientCheckpoint,
    ciphertext: &crate::GroupCiphertext,
    sender_identity: &[u8],
    ciphertext_hash: &[u8],
) {
    if candidate.processed_group_messages.len() >= MAX_PENDING_OUTBOUND_ENTRIES {
        candidate.processed_group_messages.remove(0);
    }
    candidate
        .processed_group_messages
        .push(proto::ProcessedGroupMessage {
            group_id: ciphertext.group_id().as_bytes().to_vec(),
            message_id: ciphertext.message_id().as_bytes().to_vec(),
            sender_identity: sender_identity.to_vec(),
            ciphertext_hash: ciphertext_hash.to_vec(),
        });
}

pub(super) fn security_warning(
    event_id: String,
    stored: &proto::StoredGroup,
    code: u32,
    evidence: &[u8],
) -> AppEvent {
    AppEvent {
        inner: proto::AppEvent {
            version: PROTOCOL_VERSION,
            event_id,
            body: Some(proto::app_event::Body::GroupSecurityWarning(
                proto::GroupSecurityWarning {
                    group_id: stored.group_id.clone(),
                    code,
                    evidence_id: evidence.to_vec(),
                    epoch: stored.epoch,
                },
            )),
        },
    }
}
