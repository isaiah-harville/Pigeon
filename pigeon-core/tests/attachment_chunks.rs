//! Attachment sealing and opening: chunking, padding, locators, and every
//! way a blob can fail to open (docs/design/attachments.md).

mod common;

use common::attachment::{parsed, plaintext, seal};
use pigeon_core::{
    AttachmentOpener, AttachmentSealer, CHUNK_BYTES, Error, MAX_ATTACHMENT_BYTES, MAX_BLOB_BYTES,
    blob_locator,
};

#[test]
fn blob_locator_is_the_domain_separated_sha256_of_the_blob() {
    assert_eq!(
        hex(&blob_locator(b"pigeon")),
        "c5f745eed5879331e411a9a3d693739028702b8ba014c20511f22adcc303bec0"
    );
}

#[test]
fn every_size_round_trips_through_seal_and_open() {
    for size in [
        0,
        1,
        1023,
        1024,
        CHUNK_BYTES - 1,
        CHUNK_BYTES,
        CHUNK_BYTES + 1,
        3 * CHUNK_BYTES + 5,
    ] {
        let data = plaintext(size);
        let (blobs, pointer) = seal(&data);
        let opener = AttachmentOpener::new(&parsed(&pointer));
        assert_eq!(opener.open_all(&blobs).unwrap(), data, "size {size}");
    }
}

#[test]
fn the_relay_sees_only_full_chunks_and_one_power_of_two_tail() {
    for size in [
        0,
        1,
        1023,
        1025,
        70_000,
        CHUNK_BYTES + 1,
        3 * CHUNK_BYTES + 5,
    ] {
        let (blobs, _) = seal(&plaintext(size));
        let (tail, full) = blobs.split_last().unwrap();
        assert!(full.iter().all(|blob| blob.len() == MAX_BLOB_BYTES));
        let padded = tail.len() - 16;
        assert!(padded.is_power_of_two() && (1024..=CHUNK_BYTES).contains(&padded));
        assert!(padded >= size - full.len() * CHUNK_BYTES);
    }
    let (blobs, _) = seal(&plaintext(1025));
    assert_eq!(blobs[0].len(), 2048 + 16);
    let (blobs, _) = seal(&plaintext(CHUNK_BYTES));
    assert_eq!(blobs.len(), 1);
    assert_eq!(blobs[0].len(), MAX_BLOB_BYTES);
}

#[test]
fn a_fresh_key_seals_the_same_bytes_differently() {
    let data = plaintext(10);
    assert_ne!(seal(&data).0, seal(&data).0);
}

#[test]
fn sealing_refuses_a_chunk_of_the_wrong_length_or_index() {
    let sealer = AttachmentSealer::new(CHUNK_BYTES as u64 + 10).unwrap();
    assert_eq!(sealer.chunk_count(), 2);
    assert!(sealer.seal(0, &plaintext(10)).is_err());
    assert!(sealer.seal(1, &plaintext(11)).is_err());
    assert!(sealer.seal(2, &plaintext(10)).is_err());
    assert!(sealer.seal(1, &plaintext(10)).is_ok());
    assert!(matches!(
        AttachmentSealer::new(MAX_ATTACHMENT_BYTES + 1),
        Err(Error::ResourceLimit(_))
    ));
}

#[test]
fn a_tampered_blob_does_not_open() {
    let (mut blobs, pointer) = seal(&plaintext(5000));
    blobs[0][7] ^= 1;
    let opener = AttachmentOpener::new(&parsed(&pointer));
    assert!(matches!(opener.open(0, &blobs[0]), Err(Error::Decryption)));
    assert!(opener.open_all(&blobs).is_err());
}

#[test]
fn a_tampered_blob_under_a_matching_locator_does_not_authenticate() {
    let (mut blobs, mut pointer) = seal(&plaintext(5000));
    blobs[0][7] ^= 1;
    pointer.chunk_locators[0] = blob_locator(&blobs[0]).to_vec();
    let opener = AttachmentOpener::new(&parsed(&pointer));
    assert!(matches!(opener.open(0, &blobs[0]), Err(Error::Decryption)));
}

#[test]
fn swapped_chunks_do_not_open() {
    let (mut blobs, mut pointer) = seal(&plaintext(2 * CHUNK_BYTES));
    let opener = AttachmentOpener::new(&parsed(&pointer));
    blobs.swap(0, 1);
    assert!(matches!(opener.open_all(&blobs), Err(Error::Decryption)));

    pointer.chunk_locators.swap(0, 1);
    let swapped = AttachmentOpener::new(&parsed(&pointer));
    assert!(matches!(swapped.open(0, &blobs[0]), Err(Error::Decryption)));
}

#[test]
fn a_truncated_chunk_list_does_not_open() {
    let (blobs, pointer) = seal(&plaintext(3 * CHUNK_BYTES));
    let opener = AttachmentOpener::new(&parsed(&pointer));
    assert!(matches!(
        opener.open_all(&blobs[..2]),
        Err(Error::MalformedBundle)
    ));

    let mut truncated = pointer.clone();
    truncated.chunk_locators.pop();
    truncated.size = 2 * CHUNK_BYTES as u64;
    let opener = AttachmentOpener::new(&parsed(&truncated));
    assert!(matches!(opener.open(1, &blobs[1]), Err(Error::Decryption)));
}

#[test]
fn the_wrong_key_does_not_open() {
    let (blobs, mut pointer) = seal(&plaintext(100));
    pointer.key[0] ^= 1;
    let opener = AttachmentOpener::new(&parsed(&pointer));
    assert!(matches!(opener.open(0, &blobs[0]), Err(Error::Decryption)));
}

#[test]
fn a_size_that_hides_bytes_in_the_padding_does_not_open() {
    let (blobs, mut pointer) = seal(&plaintext(1000));
    pointer.size = 500;
    let opener = AttachmentOpener::new(&parsed(&pointer));
    assert!(matches!(
        opener.open(0, &blobs[0]),
        Err(Error::MalformedBundle)
    ));
}

#[test]
fn a_size_that_implies_another_padded_length_does_not_open() {
    let (blobs, mut pointer) = seal(&plaintext(1000));
    pointer.size = 2000;
    let opener = AttachmentOpener::new(&parsed(&pointer));
    assert!(matches!(
        opener.open(0, &blobs[0]),
        Err(Error::MalformedBundle)
    ));
}

#[test]
fn opening_a_chunk_past_the_pointer_fails() {
    let (blobs, pointer) = seal(&plaintext(10));
    let opener = AttachmentOpener::new(&parsed(&pointer));
    assert!(opener.open(1, &blobs[0]).is_err());
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
