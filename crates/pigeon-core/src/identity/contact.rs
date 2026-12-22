//! What two people exchange to start a chat: the contact card, the relay
//! mailbox address it routes to, and the safety number they compare.
//!
//! A card is small enough for a QR code because it names its owner by member
//! id, the SHA-384 commitment to their ML-DSA-65 root key, instead of carrying
//! the 1,952-byte key. The card is not signed: checking a signature would need
//! that key. The commitment is checked instead when the owner's key first
//! arrives, in their KeyPackage or in the leaf of the Welcome they send.

use prost::Message;
use sha2::{Digest, Sha256, Sha512};

use super::{MemberId, SigningPublicKey};
use crate::Error;
use crate::wire::{MAX_CONTACT_CARD_BYTES, MAX_RELAY_URL_BYTES, decode_bounded, fixed, proto};

/// The card version this core writes and reads. Versions 1 to 3 carried the
/// Olm identity and prekey bundles.
pub const CONTACT_CARD_VERSION: u32 = 4;
const MAX_CARD_NAME_BYTES: usize = 64;
const MAX_CARD_RELAY_URLS: usize = 4;
const MAILBOX_ADDRESS_DOMAIN: &[u8] = b"pigeon/mailbox-address/v1";
const MAILBOX_CHALLENGE_DOMAIN: &[u8] = b"pigeon/mailbox-challenge/v1";
const SAFETY_NUMBER_DOMAIN: &[u8] = b"pigeon.safety-number.v2";
const SAFETY_NUMBER_ITERATIONS: usize = 5200;
const SAFETY_NUMBER_DIGITS_PER_SIDE: usize = 30;

/// The relay mailbox a key owns: SHA-256 of the domain string and the
/// ML-DSA-65 public key. The relay checks a subscriber's key against it.
pub fn mailbox_address(key: &SigningPublicKey) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(MAILBOX_ADDRESS_DOMAIN);
    hash.update(key.as_bytes());
    hash.finalize().into()
}

/// What a mailbox key signs to answer a relay's subscription challenge: the
/// domain string, then the relay's 32-byte nonce. The domain keeps a signature
/// over relay-chosen bytes from passing as any other Pigeon signature. The
/// mailbox address is left out because the key already fixes it.
pub fn mailbox_challenge_transcript(nonce: &[u8; 32]) -> Vec<u8> {
    [MAILBOX_CHALLENGE_DOMAIN, nonce].concat()
}

/// A parsed contact card. Every field is a hint until the owner's root key
/// arrives and hashes to [`ContactCard::member_id`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContactCard {
    member_id: MemberId,
    mailbox_address: [u8; 32],
    name: String,
    relay_urls: Vec<String>,
}

impl ContactCard {
    /// The card for `root`, read at `mailbox_address(root)` on `relay_urls`.
    pub fn new(
        root: &SigningPublicKey,
        name: impl Into<String>,
        relay_urls: Vec<String>,
    ) -> Result<Self, Error> {
        let card = Self {
            member_id: MemberId::of(root),
            mailbox_address: mailbox_address(root),
            name: name.into(),
            relay_urls,
        };
        card.validate()?;
        if card.encode().len() > MAX_CONTACT_CARD_BYTES {
            return Err(Error::ResourceLimit("contact card bytes"));
        }
        Ok(card)
    }

    pub fn member_id(&self) -> MemberId {
        self.member_id
    }

    pub fn mailbox_address(&self) -> [u8; 32] {
        self.mailbox_address
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn relay_urls(&self) -> &[String] {
        &self.relay_urls
    }

    pub fn encode(&self) -> Vec<u8> {
        proto::ContactCard {
            version: CONTACT_CARD_VERSION,
            name: self.name.clone(),
            relay_urls: self.relay_urls.clone(),
            member_id: self.member_id.as_bytes().to_vec(),
            mailbox_address: self.mailbox_address.to_vec(),
        }
        .encode_to_vec()
    }

    /// Parses a card. A card from before post-quantum Pigeon is refused with
    /// [`Error::LegacyContactCard`], so the app can ask for a new one.
    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        let wire: proto::ContactCard = decode_bounded(
            bytes,
            MAX_CONTACT_CARD_BYTES,
            Error::ResourceLimit("contact card bytes"),
            Error::MalformedBundle,
        )?;
        match wire.version {
            CONTACT_CARD_VERSION => {}
            1..CONTACT_CARD_VERSION => return Err(Error::LegacyContactCard),
            version => {
                return Err(Error::UnsupportedVersion {
                    kind: "contact card",
                    version,
                });
            }
        }
        let card = Self {
            member_id: MemberId::from_bytes(&wire.member_id)?,
            mailbox_address: fixed(&wire.mailbox_address, Error::MalformedBundle)?,
            name: wire.name,
            relay_urls: wire.relay_urls,
        };
        card.validate()?;
        Ok(card)
    }

    fn validate(&self) -> Result<(), Error> {
        if self.name.len() > MAX_CARD_NAME_BYTES {
            return Err(Error::ResourceLimit("contact card name bytes"));
        }
        if self.relay_urls.len() > MAX_CARD_RELAY_URLS {
            return Err(Error::ResourceLimit("contact card relay urls"));
        }
        if !self.relay_urls.iter().all(|url| is_relay_url(url)) {
            return Err(Error::MalformedBundle);
        }
        Ok(())
    }
}

/// A relay URL a client may connect to: `wss://`, `ws://` (local testing), or
/// `https://`, with a host and no user info.
pub(crate) fn is_relay_url(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    url.len() <= MAX_RELAY_URL_BYTES
        && matches!(scheme, "wss" | "ws" | "https")
        && !host.is_empty()
        && !host.contains('@')
        && !url.chars().any(char::is_whitespace)
}

/// A relay URL other people are told to use: a TLS scheme and a bounded length.
/// It checks no more than that, because a group's policy stores the URL, and a
/// URL one member's version refused would split the group.
pub(crate) fn is_tls_relay_url(url: &str) -> bool {
    url.len() <= MAX_RELAY_URL_BYTES && (url.starts_with("https://") || url.starts_with("wss://"))
}

/// The 60-digit number two contacts compare in person, in groups of five.
/// Each side's 30 digits come from its member id, iterated through SHA-512
/// under a fixed domain string; the halves are ordered by member id, so both
/// sides compute the same number, and it changes when either root key does.
pub fn safety_number(local: &MemberId, remote: &MemberId) -> String {
    let (first, second) = if local <= remote {
        (local, remote)
    } else {
        (remote, local)
    };
    let digits = safety_digits(first) + &safety_digits(second);
    digits
        .as_bytes()
        .chunks(5)
        .map(|chunk| std::str::from_utf8(chunk).expect("ASCII digits"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn safety_digits(member: &MemberId) -> String {
    let mut digest = [SAFETY_NUMBER_DOMAIN, member.as_bytes()].concat();
    for _ in 0..SAFETY_NUMBER_ITERATIONS {
        let mut hasher = Sha512::new();
        hasher.update(&digest);
        hasher.update(member.as_bytes());
        digest = hasher.finalize().to_vec();
    }
    let mut output = String::with_capacity(SAFETY_NUMBER_DIGITS_PER_SIDE);
    for chunk in digest.chunks(5).take(SAFETY_NUMBER_DIGITS_PER_SIDE / 5) {
        let value = chunk
            .iter()
            .fold(0_u64, |value, byte| (value << 8) | u64::from(*byte));
        output.push_str(&format!("{:05}", value % 100_000));
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::SigningKeypair;

    fn root(seed: u8) -> SigningPublicKey {
        SigningKeypair::from_seed(&[seed; 32]).public_key()
    }

    #[test]
    fn a_card_with_a_name_and_two_relays_fits_well_under_the_qr_budget() {
        let card = ContactCard::new(
            &root(1),
            "Alice Example",
            vec![
                "wss://relay.pigeonwire.app/ws".into(),
                "wss://backup-relay.example.org/ws".into(),
            ],
        )
        .unwrap();
        let encoded = card.encode();
        assert!(encoded.len() < 250, "{} bytes", encoded.len());
        assert_eq!(ContactCard::decode(&encoded).unwrap(), card);
    }

    #[test]
    fn an_olm_era_card_is_refused_by_name() {
        let legacy = proto::ContactCard {
            version: 3,
            ..Default::default()
        }
        .encode_to_vec();
        assert!(matches!(
            ContactCard::decode(&legacy),
            Err(Error::LegacyContactCard)
        ));
    }

    #[test]
    fn a_card_over_the_budget_is_refused() {
        let long = format!("wss://{}.example/ws", "r".repeat(200));
        assert!(ContactCard::new(&root(1), "A", vec![long.clone(), long.clone(), long]).is_err());
    }

    #[test]
    fn safety_number_is_symmetric_and_changes_with_either_key() {
        let (alice, bob, carol) = (
            MemberId::of(&root(1)),
            MemberId::of(&root(2)),
            MemberId::of(&root(3)),
        );
        let number = safety_number(&alice, &bob);
        assert_eq!(number, safety_number(&bob, &alice));
        assert_ne!(number, safety_number(&alice, &carol));
        assert_ne!(number, safety_number(&carol, &bob));
        assert_eq!(number.len(), 60 + 11);
        assert!(
            number
                .split(' ')
                .all(|group| group.len() == 5 && group.bytes().all(|b| b.is_ascii_digit()))
        );
    }
}
