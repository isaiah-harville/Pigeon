// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use std::path::Path;
use std::sync::Arc;

use pigeon_client::attachment::Attachment;
use pigeon_client::event::ContactRef;
use pigeon_client::vault::{KdfCost, Vault};
use pigeon_core::{wire_proto as proto, CHUNK_BYTES};
use prost::Message as _;

use crate::history::History;

pub const CHEAP: KdfCost = KdfCost {
    m_cost_kib: 256,
    t_cost: 1,
    p_cost: 1,
};

pub fn ada() -> ContactRef {
    ContactRef {
        member_id: "ab".repeat(48),
        name: "Ada".into(),
        conversation_id: "ab".repeat(48),
    }
}

pub fn history(dir: &Path) -> History {
    let vault = Vault::create(dir, "pw", CHEAP).unwrap();
    History::open(Arc::new(vault)).unwrap()
}

/// A valid pointer of `size` bytes named `name`.
pub fn attachment(name: &str, media_type: &str, size: u64) -> Attachment {
    let chunks = size.div_ceil(CHUNK_BYTES as u64).max(1) as usize;
    let pointer = proto::AttachmentPointer {
        relay_url: "wss://relay.example/ws".into(),
        chunk_locators: vec![vec![7; 32]; chunks],
        key: vec![9; 32],
        size,
        media_type: media_type.into(),
        file_name: name.into(),
        ..Default::default()
    };
    Attachment::from_bytes(&pointer.encode_to_vec()).unwrap()
}
