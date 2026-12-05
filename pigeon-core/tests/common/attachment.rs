//! Helpers for attachment tests: sealing real bytes and the pointers that
//! name them.

use pigeon_core::{AttachmentPointer, AttachmentSealer, CHUNK_BYTES, wire_proto};

pub const BLOB_RELAY: &str = "wss://relay.example";

/// `size` bytes that differ by position, so a reordered chunk shows.
pub fn plaintext(size: usize) -> Vec<u8> {
    (0..size).map(|index| (index % 251) as u8 + 1).collect()
}

/// Seals `data` and returns its blobs and the proto pointer naming them.
pub fn seal(data: &[u8]) -> (Vec<Vec<u8>>, wire_proto::AttachmentPointer) {
    let sealer = AttachmentSealer::new(data.len() as u64).unwrap();
    let mut chunks: Vec<&[u8]> = data.chunks(CHUNK_BYTES).collect();
    if chunks.is_empty() {
        chunks.push(&[]);
    }
    assert_eq!(chunks.len(), sealer.chunk_count());
    let (locators, blobs): (Vec<_>, Vec<_>) = chunks
        .iter()
        .enumerate()
        .map(|(index, chunk)| {
            let (locator, blob) = sealer.seal(index, chunk).unwrap();
            (locator.to_vec(), blob)
        })
        .unzip();
    let pointer = wire_proto::AttachmentPointer {
        relay_url: BLOB_RELAY.into(),
        chunk_locators: locators,
        key: sealer.key().to_vec(),
        size: data.len() as u64,
        media_type: "image/jpeg".into(),
        file_name: "photo.jpg".into(),
        width: 640,
        height: 480,
        duration_ms: 0,
        thumbnail: vec![0xff, 0xd8, 0xff],
    };
    (blobs, pointer)
}

/// A valid pointer to a small photo.
pub fn photo_pointer() -> wire_proto::AttachmentPointer {
    seal(&plaintext(3000)).1
}

pub fn parsed(pointer: &wire_proto::AttachmentPointer) -> AttachmentPointer {
    AttachmentPointer::from_proto(pointer).unwrap()
}
