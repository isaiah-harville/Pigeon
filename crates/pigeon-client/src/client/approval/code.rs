// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The code two devices show. The new device commits to its nonce before it
//! sees the other's, so nobody can try nonces until a code matches, as in the
//! short authentication strings of ZRTP (RFC 6189) and Matrix. The digits are
//! made as Matrix makes its decimal ones.

use hkdf::Hkdf;
use pigeon_core::{MemberId, PersonId};
use sha2::{Digest, Sha256, Sha384};

use crate::history::person_bytes;

pub(super) type Nonce = [u8; 32];

const COMMIT_DOMAIN: &[u8] = b"pigeon.device-approval.commit.v1";
const CODE_DOMAIN: &[u8] = b"pigeon.device-approval.code.v1";

/// The two devices of one handshake.
#[derive(Clone, Copy)]
pub(super) struct Devices<'a> {
    pub(super) new: &'a MemberId,
    pub(super) older: &'a MemberId,
}

pub(super) fn commitment(devices: Devices<'_>, nonce: &Nonce) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(COMMIT_DOMAIN);
    hash.update(devices.new.as_bytes());
    hash.update(devices.older.as_bytes());
    hash.update(nonce);
    hash.finalize().into()
}

/// Three numbers of four digits, 39 bits in all.
pub(super) fn code(
    devices: Devices<'_>,
    person: &PersonId,
    new_nonce: &Nonce,
    older_nonce: &Nonce,
) -> String {
    let info = [
        CODE_DOMAIN,
        devices.new.as_bytes(),
        devices.older.as_bytes(),
        &person_bytes(person),
    ]
    .concat();
    let mut bits = [0; 5];
    Hkdf::<Sha384>::new(None, &[new_nonce.as_slice(), older_nonce].concat())
        .expand(&info, &mut bits)
        .expect("5 bytes is a valid HKDF length");
    let bits = bits
        .iter()
        .fold(0_u64, |bits, byte| bits << 8 | u64::from(*byte));
    let number = |shift: u32| 1000 + (bits >> shift & 0x1fff);
    format!("{} {} {}", number(27), number(14), number(1))
}

/// Whether the user approved this code, however it was typed or spaced.
pub(super) fn is_same(shown: &str, code: &str) -> bool {
    let digits = |text: &str| -> String { text.chars().filter(char::is_ascii_digit).collect() };
    digits(shown) == digits(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(byte: u8) -> MemberId {
        MemberId::from_bytes(&[byte; 48]).unwrap()
    }

    #[test]
    fn every_part_of_the_handshake_is_in_the_code() {
        let (new, older, ghost) = (member(1), member(2), member(3));
        let person = PersonId::Account([4; 32]);
        let devices = Devices {
            new: &new,
            older: &older,
        };
        let real = code(devices, &person, &[5; 32], &[6; 32]);
        let others = [
            code(
                Devices {
                    new: &ghost,
                    ..devices
                },
                &person,
                &[5; 32],
                &[6; 32],
            ),
            code(
                Devices {
                    older: &ghost,
                    ..devices
                },
                &person,
                &[5; 32],
                &[6; 32],
            ),
            code(devices, &PersonId::Account([7; 32]), &[5; 32], &[6; 32]),
            code(devices, &person, &[8; 32], &[6; 32]),
            code(devices, &person, &[5; 32], &[8; 32]),
            code(devices, &person, &[6; 32], &[5; 32]),
        ];
        assert!(others.iter().all(|other| *other != real));
    }

    #[test]
    fn the_code_and_the_commitment_never_change() {
        let (new, older) = (member(1), member(2));
        let devices = Devices {
            new: &new,
            older: &older,
        };
        let person = PersonId::Account([4; 32]);
        assert_eq!(code(devices, &person, &[5; 32], &[6; 32]), "8227 2495 7486");
        assert_eq!(
            hex::encode(commitment(devices, &[5; 32])),
            "cda4ab76cf395f6641c77218f7acb504c7b4d214a251e68aae77150f9b362bff"
        );
    }

    #[test]
    fn a_code_is_three_numbers_of_four_digits() {
        let (new, older) = (member(1), member(2));
        let devices = Devices {
            new: &new,
            older: &older,
        };
        for byte in 0..=255 {
            let code = code(devices, &PersonId::Account([4; 32]), &[byte; 32], &[6; 32]);
            let parts: Vec<_> = code.split(' ').collect();
            assert_eq!(parts.len(), 3);
            assert!(
                parts
                    .iter()
                    .all(|part| (1000..=9191).contains(&part.parse::<u32>().unwrap()))
            );
        }
    }

    #[test]
    fn a_commitment_is_to_both_devices() {
        let (new, older, ghost) = (member(1), member(2), member(3));
        let real = commitment(
            Devices {
                new: &new,
                older: &older,
            },
            &[5; 32],
        );
        for (new, older) in [(&ghost, &older), (&new, &ghost)] {
            assert_ne!(commitment(Devices { new, older }, &[5; 32]), real);
        }
    }
}
