// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use pigeon_client::route::{self, Disposition};
use pigeon_core::{Error as CoreError, IdentityError, PolicyError, StorageError};

use crate::PigeonError;

/// Whether what the core refused may be forgotten, or must be tried again.
#[derive(Debug, PartialEq, uniffi::Enum)]
pub enum InboundDisposition {
    Consumed,
    Retry,
}

/// Whether a 1:1 frame the core refused with `error` may be deleted from the
/// relay. The FFI error already merged some core errors, so each variant is
/// judged as the core error it stands for.
#[uniffi::export]
pub fn pairwise_failure_disposition(error: PigeonError) -> InboundDisposition {
    let core = match error {
        PigeonError::InvalidKey => CoreError::InvalidKey,
        PigeonError::InvalidSignature => CoreError::InvalidSignature,
        PigeonError::MalformedBundle => CoreError::MalformedBundle,
        PigeonError::Entropy => CoreError::Entropy,
        PigeonError::Decryption => CoreError::Decryption,
        PigeonError::Serialization => CoreError::Serialization,
        PigeonError::ResourceLimit => CoreError::ResourceLimit("ffi"),
        PigeonError::ClientFull => CoreError::ClientFull("ffi"),
        PigeonError::GroupBusy => CoreError::GroupBusy("ffi"),
        PigeonError::UnsupportedVersion => CoreError::UnsupportedVersion {
            kind: "ffi",
            version: 0,
        },
        PigeonError::Persistence => CoreError::Persistence(StorageError::Unavailable),
        PigeonError::Identity => CoreError::Identity(IdentityError::Unavailable),
        PigeonError::GroupPolicy => CoreError::GroupPolicy(PolicyError::Unauthorized),
        PigeonError::Mls => CoreError::Mls("ffi"),
        PigeonError::LegacyContactCard => CoreError::LegacyContactCard,
    };
    match route::failure_disposition(&core) {
        Disposition::Consumed => InboundDisposition::Consumed,
        Disposition::Retry => InboundDisposition::Retry,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_one_to_one_frame_keeps_the_disposition_of_the_core_error_behind_it() {
        for error in [
            CoreError::InvalidKey,
            CoreError::InvalidSignature,
            CoreError::MalformedBundle,
            CoreError::Decryption,
            CoreError::LegacyContactCard,
            CoreError::ResourceLimit("inbox"),
            CoreError::UnsupportedVersion {
                kind: "envelope",
                version: 9,
            },
            CoreError::UnsupportedCiphersuite(1),
            CoreError::ClientFull("effects"),
            CoreError::GroupBusy("group mutation"),
            CoreError::Entropy,
            CoreError::Serialization,
            CoreError::Persistence(StorageError::Unavailable),
            CoreError::Identity(IdentityError::SigningFailed),
            CoreError::GroupPolicy(PolicyError::Unauthorized),
            CoreError::Mls("merge"),
        ] {
            let expected = match route::failure_disposition(&error) {
                Disposition::Consumed => InboundDisposition::Consumed,
                Disposition::Retry => InboundDisposition::Retry,
            };
            let description = format!("{error:?}");
            assert_eq!(
                pairwise_failure_disposition(PigeonError::from(error)),
                expected,
                "{description}"
            );
        }
    }
}
