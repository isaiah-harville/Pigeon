// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The code two devices agree on. One commits to its nonce before it sees the
//! other's, so nobody can try nonces until a code matches, as in the short
//! authentication strings of ZRTP (RFC 6189) and Matrix. The digits are made as
//! Matrix makes its decimal ones.

use hkdf::Hkdf;
use pigeon_core::{Error as CoreError, MemberId, PersonId};
use sha2::{Digest, Sha256, Sha384};

pub(super) type Nonce = [u8; 32];

/// What the two devices agree about. A code for one is none for the other.
pub(super) struct Purpose {
    commit_domain: &'static [u8],
    code_domain: &'static [u8],
}

#[cfg(feature = "history")]
pub(super) const APPROVAL: Purpose = Purpose {
    commit_domain: b"pigeon.device-approval.commit.v1",
    code_domain: b"pigeon.device-approval.code.v1",
};
pub(super) const LINKING: Purpose = Purpose {
    commit_domain: b"pigeon.device-linking.commit.v1",
    code_domain: b"pigeon.device-linking.code.v1",
};

/// The two devices of one handshake.
#[derive(Clone, Copy)]
pub(super) struct Devices<'a> {
    pub(super) purpose: &'static Purpose,
    pub(super) committer: &'a MemberId,
    pub(super) other: &'a MemberId,
}

/// `about` is what else the committer says in the same note.
pub(super) fn commitment(devices: Devices<'_>, about: &[u8], nonce: &Nonce) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(devices.purpose.commit_domain);
    hash.update(devices.committer.as_bytes());
    hash.update(devices.other.as_bytes());
    hash.update(about);
    hash.update(nonce);
    hash.finalize().into()
}

/// Three numbers of four digits, 39 bits in all.
pub(super) fn code(
    devices: Devices<'_>,
    person: &PersonId,
    committed: &Nonce,
    other: &Nonce,
) -> String {
    let info = [
        devices.purpose.code_domain,
        devices.committer.as_bytes(),
        devices.other.as_bytes(),
        &person_bytes(person),
    ]
    .concat();
    let mut bits = [0; 5];
    Hkdf::<Sha384>::new(None, &[committed.as_slice(), other].concat())
        .expand(&info, &mut bits)
        .expect("5 bytes is a valid HKDF length");
    let bits = bits
        .iter()
        .fold(0_u64, |bits, byte| bits << 8 | u64::from(*byte));
    let number = |shift: u32| 1000 + (bits >> shift & 0x1fff);
    format!("{} {} {}", number(27), number(14), number(1))
}

/// Whether the user entered this code, however they typed or spaced it.
pub(super) fn is_same(shown: &str, code: &str) -> bool {
    let digits = |text: &str| -> String { text.chars().filter(char::is_ascii_digit).collect() };
    digits(shown) == digits(code)
}

pub(crate) fn person_bytes(person: &PersonId) -> Vec<u8> {
    match person {
        PersonId::Account(id) => [&[1], id.as_slice()].concat(),
        PersonId::Device(member) => [&[2], member.as_bytes().as_slice()].concat(),
    }
}

pub(super) fn nonce() -> Result<Nonce, CoreError> {
    let mut nonce = Nonce::default();
    getrandom::getrandom(&mut nonce).map_err(|_| CoreError::Entropy)?;
    Ok(nonce)
}

#[cfg(all(test, feature = "history"))]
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
            purpose: &APPROVAL,
            committer: &new,
            other: &older,
        };
        let real = code(devices, &person, &[5; 32], &[6; 32]);
        let others = [
            code(
                Devices {
                    committer: &ghost,
                    ..devices
                },
                &person,
                &[5; 32],
                &[6; 32],
            ),
            code(
                Devices {
                    other: &ghost,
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
            purpose: &APPROVAL,
            committer: &new,
            other: &older,
        };
        let person = PersonId::Account([4; 32]);
        assert_eq!(code(devices, &person, &[5; 32], &[6; 32]), "8227 2495 7486");
        assert_eq!(
            hex::encode(commitment(devices, &[], &[5; 32])),
            "cda4ab76cf395f6641c77218f7acb504c7b4d214a251e68aae77150f9b362bff"
        );
        let linking = Devices {
            purpose: &LINKING,
            ..devices
        };
        assert_eq!(code(linking, &person, &[5; 32], &[6; 32]), "1098 2306 6193");
        assert_eq!(
            hex::encode(commitment(linking, new.as_bytes(), &[5; 32])),
            "618ad7947f2deab915b3c790771dd6765757df5a2730d960225eabc23b5d4480"
        );
    }

    #[test]
    fn a_code_is_three_numbers_of_four_digits() {
        let (new, older) = (member(1), member(2));
        let devices = Devices {
            purpose: &APPROVAL,
            committer: &new,
            other: &older,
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
                purpose: &APPROVAL,
                committer: &new,
                other: &older,
            },
            &[],
            &[5; 32],
        );
        for (new, older) in [(&ghost, &older), (&new, &ghost)] {
            assert_ne!(
                commitment(
                    Devices {
                        purpose: &APPROVAL,
                        committer: new,
                        other: older
                    },
                    &[],
                    &[5; 32]
                ),
                real
            );
        }
    }
}
