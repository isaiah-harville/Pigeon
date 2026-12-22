// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Contact cards and share links, byte-compatible with the iOS app so a
//! terminal user and a phone user can add each other.
//!
//! A card is a `pigeon.wire.v1.ContactCard` (version 4) built and parsed by
//! `pigeon_core::ContactCard`: a display name, the relay URLs the owner reads,
//! the owner's member id, and their mailbox address. It travels as standard
//! base64 (QR payload) or inside
//! `https://pigeonwire.app/contact#card=<base64url>`.

use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine;
use pigeon_core::{ContactCard, Error as CoreError, MemberId};

const SHARE_PREFIX: &str = "https://pigeonwire.app/contact";
const MAX_RELAY_URL_LEN: usize = 2048;
const MAX_NAME_BYTES: usize = 64;
/// How many relays the core lets one card name.
pub const MAX_ADVERTISED_RELAYS: usize = 4;

/// A card the core parsed, with its name sanitized and only the relay URLs
/// this client can connect to.
#[derive(Clone, Debug)]
pub struct VerifiedCard {
    pub member_id: MemberId,
    pub name: String,
    pub relay_urls: Vec<String>,
    /// The encoded card handed to `RegisterPairwiseContact`.
    pub encoded: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum CardError {
    Encoding,
    Legacy,
    Version,
}

impl std::fmt::Display for CardError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Encoding => "not a Pigeon contact card or link",
            Self::Legacy => {
                "this contact card is from an older Pigeon; ask them to share a new card"
            }
            Self::Version => "unsupported contact card version",
        })
    }
}

impl std::error::Error for CardError {}

pub fn share_link(card: &[u8]) -> String {
    format!("{SHARE_PREFIX}#card={}", URL_SAFE_NO_PAD.encode(card))
}

pub fn qr_payload(card: &[u8]) -> String {
    STANDARD.encode(card)
}

/// Accepts a share link (fragment or legacy query form), a `pigeon://contact`
/// link, a bare base64 QR payload, or base64url.
pub fn decode_input(input: &str) -> Result<Vec<u8>, CardError> {
    let trimmed = input.trim();
    let payload = trimmed
        .split_once("#card=")
        .or_else(|| trimmed.split_once("?card="))
        .or_else(|| trimmed.split_once("&card="))
        .map_or(trimmed, |(_, value)| value);
    let payload = payload.split(['&', '#']).next().unwrap_or_default();
    let normalized: String = payload
        .chars()
        .map(|c| match c {
            '-' => '+',
            '_' => '/',
            other => other,
        })
        .filter(|c| *c != '=')
        .collect();
    base64::engine::general_purpose::STANDARD_NO_PAD
        .decode(normalized)
        .map_err(|_| CardError::Encoding)
}

pub fn verify(bytes: &[u8]) -> Result<VerifiedCard, CardError> {
    let card = ContactCard::decode(bytes).map_err(|error| match error {
        CoreError::LegacyContactCard => CardError::Legacy,
        CoreError::UnsupportedVersion { .. } => CardError::Version,
        _ => CardError::Encoding,
    })?;
    Ok(VerifiedCard {
        member_id: card.member_id(),
        name: sanitize_name(card.name()),
        relay_urls: card
            .relay_urls()
            .iter()
            .filter(|url| is_valid_relay_url(url))
            .cloned()
            .collect(),
        encoded: bytes.to_vec(),
    })
}

pub fn is_valid_relay_url(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    url.len() <= MAX_RELAY_URL_LEN
        && matches!(scheme.to_ascii_lowercase().as_str(), "ws" | "wss")
        && !host.is_empty()
        && !host.contains('@')
        && !url.chars().any(char::is_whitespace)
}

/// Display names come from untrusted cards: strip control and bidi-override
/// characters so a name cannot rewrite the terminal or spoof another contact.
/// The result fits the card's 64-byte name limit.
pub fn sanitize_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| !rewrites_display(*c))
        .scan(0, |bytes, c| {
            *bytes += c.len_utf8();
            (*bytes <= MAX_NAME_BYTES).then_some(c)
        })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "Unnamed".into()
    } else {
        trimmed.to_owned()
    }
}

/// Control characters and bidi overrides or marks, which can rewrite a
/// terminal or make one name look like another.
pub fn rewrites_display(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}')
}

/// Message text is untrusted: keep newlines and tabs, drop every other control
/// character (ANSI escapes) and bidi overrides before it reaches a terminal.
pub fn sanitize_message(text: &str) -> String {
    text.chars()
        .filter(|c| {
            (*c == '\n' || *c == '\t' || !c.is_control())
                && !matches!(*c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pigeon_core::wire_proto;
    use prost::Message;

    #[test]
    fn decodes_every_share_form() {
        let card = b"\x08\x03 any bytes \xff\xfe".to_vec();
        for input in [
            share_link(&card),
            qr_payload(&card),
            URL_SAFE_NO_PAD.encode(&card),
            format!("pigeon://contact?card={}", URL_SAFE_NO_PAD.encode(&card)),
            format!("  {}\n", share_link(&card)),
        ] {
            assert_eq!(decode_input(&input).unwrap(), card, "{input}");
        }
        assert_eq!(decode_input("not base64 !!"), Err(CardError::Encoding));
    }

    #[test]
    fn an_olm_era_card_asks_for_a_new_card() {
        let legacy = wire_proto::ContactCard {
            version: 3,
            ..Default::default()
        }
        .encode_to_vec();
        let error = verify(&legacy).unwrap_err();
        assert_eq!(error, CardError::Legacy);
        assert!(error.to_string().contains("share a new card"));
    }

    #[test]
    fn relay_urls_are_validated() {
        assert!(is_valid_relay_url("wss://relay.pigeonwire.app/ws"));
        assert!(is_valid_relay_url("ws://127.0.0.1:8080/ws"));
        assert!(!is_valid_relay_url("https://relay.example/ws"));
        assert!(!is_valid_relay_url("wss://user@relay.example/ws"));
        assert!(!is_valid_relay_url("wss:///ws"));
    }

    #[test]
    fn names_cannot_carry_terminal_escapes() {
        assert_eq!(sanitize_name("\u{1b}[2JMallory\u{202E}"), "[2JMallory");
        assert_eq!(sanitize_name("   "), "Unnamed");
        assert_eq!(sanitize_name(&"é".repeat(40)).len(), 64);
        assert_eq!(sanitize_message("a\u{1b}[31mb\nc\u{202E}"), "a[31mb\nc");
    }
}
