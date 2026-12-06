const MAX_BUFFERED_GROUP_MESSAGES: usize = 64;

use crate::wire::{MAX_PENDING_OUTBOUND_ENTRIES, proto};

mod acknowledgements;
mod changes;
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
