use pigeon_core::{ContactCard, MemberId, SigningPublicKey};

use crate::PigeonError;

/// A parsed contact card. Every field is a hint until the owner's root key
/// arrives in the chat and hashes to `member_id`; the core checks that.
#[derive(Debug, PartialEq, Eq, uniffi::Record)]
pub struct ContactCardView {
    pub member_id: Vec<u8>,
    pub mailbox_address: Vec<u8>,
    pub name: String,
    pub relay_urls: Vec<String>,
}

/// Parses a scanned or pasted card. A card from before post-quantum Pigeon
/// fails with [`PigeonError::LegacyContactCard`].
#[uniffi::export]
pub fn parse_contact_card(encoded: Vec<u8>) -> Result<ContactCardView, PigeonError> {
    let card = ContactCard::decode(&encoded)?;
    Ok(ContactCardView {
        member_id: card.member_id().as_bytes().to_vec(),
        mailbox_address: card.mailbox_address().to_vec(),
        name: card.name().to_owned(),
        relay_urls: card.relay_urls().to_vec(),
    })
}

/// This device's card for its ML-DSA-65 root key.
#[uniffi::export]
pub fn encode_contact_card(
    root_public_key: Vec<u8>,
    name: String,
    relay_urls: Vec<String>,
) -> Result<Vec<u8>, PigeonError> {
    let root = SigningPublicKey::from_bytes(&root_public_key)?;
    Ok(ContactCard::new(&root, name, relay_urls)?.encode())
}

/// SHA-384 of the member-id domain and an ML-DSA-65 root key, 48 bytes.
#[uniffi::export]
pub fn member_id(root_public_key: Vec<u8>) -> Result<Vec<u8>, PigeonError> {
    Ok(
        MemberId::of(&SigningPublicKey::from_bytes(&root_public_key)?)
            .as_bytes()
            .to_vec(),
    )
}

/// The 32-byte relay mailbox address an ML-DSA-65 key owns.
#[uniffi::export]
pub fn mailbox_address(public_key: Vec<u8>) -> Result<Vec<u8>, PigeonError> {
    Ok(pigeon_core::mailbox_address(&SigningPublicKey::from_bytes(&public_key)?).to_vec())
}

/// The bytes a mailbox key signs to answer the relay's 32-byte challenge
/// nonce. The notification service extension builds the same bytes without
/// the core; the app tests both agree.
#[uniffi::export]
pub fn mailbox_challenge_transcript(nonce: Vec<u8>) -> Result<Vec<u8>, PigeonError> {
    let nonce: [u8; 32] = nonce.try_into().map_err(|_| PigeonError::InvalidKey)?;
    Ok(pigeon_core::mailbox_challenge_transcript(&nonce))
}

/// The 60-digit safety number for two member ids, in groups of five. Both
/// sides compute the same number.
#[uniffi::export]
pub fn safety_number(
    local_member_id: Vec<u8>,
    remote_member_id: Vec<u8>,
) -> Result<String, PigeonError> {
    Ok(pigeon_core::safety_number(
        &MemberId::from_bytes(&local_member_id)?,
        &MemberId::from_bytes(&remote_member_id)?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pigeon_core::SigningKeypair;

    #[test]
    fn a_card_round_trips_and_names_its_owner() {
        let root = SigningKeypair::from_seed(&[1; 32]).public_key();
        let encoded = encode_contact_card(
            root.to_vec(),
            "Alice".into(),
            vec!["wss://relay.example/ws".into()],
        )
        .unwrap();
        let card = parse_contact_card(encoded).unwrap();
        assert_eq!(card.member_id, member_id(root.to_vec()).unwrap());
        assert_eq!(
            card.mailbox_address,
            mailbox_address(root.to_vec()).unwrap()
        );
        assert_eq!(card.name, "Alice");
        let other = member_id(SigningKeypair::from_seed(&[2; 32]).public_key().to_vec()).unwrap();
        assert_eq!(
            safety_number(card.member_id.clone(), other.clone()).unwrap(),
            safety_number(other, card.member_id).unwrap()
        );
    }

    #[test]
    fn a_mailbox_challenge_transcript_needs_a_32_byte_nonce() {
        assert_eq!(
            mailbox_challenge_transcript(vec![7; 32]).unwrap(),
            [b"pigeon/mailbox-challenge/v1".as_slice(), &[7; 32]].concat()
        );
        assert!(matches!(
            mailbox_challenge_transcript(vec![7; 31]),
            Err(PigeonError::InvalidKey)
        ));
    }

    #[test]
    fn an_olm_era_card_is_a_named_error() {
        assert!(matches!(
            parse_contact_card(vec![0x08, 0x03]),
            Err(PigeonError::LegacyContactCard)
        ));
    }
}
