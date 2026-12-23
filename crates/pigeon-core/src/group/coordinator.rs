use prost::Message;
use sha2::{Digest, Sha256};

use crate::Error;
use crate::identity::{Signature, SigningPublicKey};
use crate::wire::{MAX_MLS_OBJECT_BYTES, PROTOCOL_VERSION, decode_bounded, fixed, proto};

pub const COORDINATOR_RECEIPT_DOMAIN: &[u8] = b"pigeon.relay.coordinator.receipt.v1";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CoordinatorBinding {
    pub coordination_id: [u8; 32],
    pub public_key: SigningPublicKey,
}

impl CoordinatorBinding {
    pub const fn new(coordination_id: [u8; 32], public_key: SigningPublicKey) -> Self {
        Self {
            coordination_id,
            public_key,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CoordinatorReceipt {
    pub coordination_id: [u8; 32],
    pub sequence: u64,
    pub prior_receipt_hash: [u8; 32],
    pub claimed_base_epoch: u64,
    pub entry_hash: [u8; 32],
    pub signature: Signature,
}

impl CoordinatorReceipt {
    pub fn decode_candidate(bytes: &[u8]) -> Result<(Self, Vec<u8>), CoordinatorChainError> {
        let candidate: proto::CoordinatorCandidate = decode_bounded(
            bytes,
            MAX_MLS_OBJECT_BYTES,
            CoordinatorChainError::ResourceLimit,
            CoordinatorChainError::Malformed,
        )?;
        if candidate.candidate.is_empty() || candidate.candidate.len() > MAX_MLS_OBJECT_BYTES {
            return Err(CoordinatorChainError::ResourceLimit);
        }
        let receipt = candidate.receipt.ok_or(CoordinatorChainError::Malformed)?;
        if receipt.version != PROTOCOL_VERSION {
            return Err(CoordinatorChainError::Malformed);
        }
        let decoded = Self {
            coordination_id: fixed(&receipt.coordination_id, CoordinatorChainError::Malformed)?,
            sequence: receipt.sequence,
            prior_receipt_hash: fixed(
                &receipt.prior_receipt_hash,
                CoordinatorChainError::Malformed,
            )?,
            claimed_base_epoch: receipt.claimed_base_epoch,
            entry_hash: fixed(&receipt.entry_hash, CoordinatorChainError::Malformed)?,
            signature: Signature::from_bytes(&receipt.signature)
                .map_err(|_| CoordinatorChainError::Malformed)?,
        };
        Ok((decoded, candidate.candidate))
    }

    pub fn verify(&self, key: &SigningPublicKey, candidate: &[u8]) -> bool {
        if Sha256::digest(candidate).as_slice() != self.entry_hash {
            return false;
        }
        key.verify(&self.signing_transcript(), &self.signature)
            .is_ok()
    }

    pub fn receipt_hash(&self) -> [u8; 32] {
        let mut hasher = Sha256::new();
        hasher.update(self.signing_transcript());
        hasher.update(self.signature.as_bytes());
        hasher.finalize().into()
    }

    fn signing_transcript(&self) -> Vec<u8> {
        coordinator_receipt_transcript(
            self.coordination_id,
            self.sequence,
            self.prior_receipt_hash,
            self.claimed_base_epoch,
            self.entry_hash,
        )
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CoordinatorChainError {
    /// The next receipt follows another history than the chain's.
    Diverged,
    Fork,
    Frozen,
    InvalidReceipt,
    Malformed,
    MissingReceipt,
    ResourceLimit,
}

/// A receipt's place in the order, and the hash that covers it and every receipt
/// before it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ChainPlace {
    pub sequence: u64,
    pub receipt_hash: [u8; 32],
}

impl ChainPlace {
    pub(crate) fn encode(&self) -> Vec<u8> {
        [&self.sequence.to_be_bytes()[..], &self.receipt_hash].concat()
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, Error> {
        let bytes: &[u8; 40] = bytes.try_into().map_err(|_| Error::MalformedBundle)?;
        let (sequence, receipt_hash) = bytes.split_at(8);
        let place = Self {
            sequence: u64::from_be_bytes(sequence.try_into().expect("8 bytes")),
            receipt_hash: receipt_hash.try_into().expect("32 bytes"),
        };
        if place.sequence == 0 {
            return Err(Error::MalformedBundle);
        }
        Ok(place)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CoordinatorChain {
    coordination_id: [u8; 32],
    verifying_key: SigningPublicKey,
    last_sequence: u64,
    receipt_head: [u8; 32],
    last_prior_hash: [u8; 32],
    accepted_receipts: BTreeMap<u64, ([u8; 32], [u8; 32])>,
    frozen: bool,
    start_missing: bool,
}

impl CoordinatorChain {
    pub fn new(coordination_id: [u8; 32], verifying_key: SigningPublicKey) -> Self {
        Self {
            coordination_id,
            verifying_key,
            last_sequence: 0,
            receipt_head: [0; 32],
            last_prior_hash: [0; 32],
            accepted_receipts: BTreeMap::new(),
            frozen: false,
            start_missing: false,
        }
    }

    /// The chain of a member who reads on from `place`, the last receipt that
    /// whoever added them had accepted.
    pub fn starting_at(
        coordination_id: [u8; 32],
        verifying_key: SigningPublicKey,
        place: ChainPlace,
    ) -> Self {
        Self {
            last_sequence: place.sequence,
            receipt_head: place.receipt_hash,
            ..Self::new(coordination_id, verifying_key)
        }
    }

    /// Where the chain stands, once it has accepted a receipt.
    pub fn place(&self) -> Option<ChainPlace> {
        (self.last_sequence > 0).then_some(ChainPlace {
            sequence: self.last_sequence,
            receipt_hash: self.receipt_head,
        })
    }

    /// Whether `receipt` is one to read or to warn about, whatever this client
    /// read of the order before it joined.
    pub(crate) fn awaits(&self, receipt: &CoordinatorReceipt) -> bool {
        !self.frozen
            && (self.is_next(receipt)
                || self.accepted_receipts.is_empty() && receipt.sequence > self.last_sequence)
    }

    fn is_next(&self, receipt: &CoordinatorReceipt) -> bool {
        self.last_sequence.checked_add(1) == Some(receipt.sequence)
    }

    /// Records that a member who has read nothing since they joined was given a
    /// receipt that does not follow the change they joined at. Returns whether
    /// that is news.
    pub(crate) fn miss_start(&mut self) -> bool {
        self.accepted_receipts.is_empty() && !std::mem::replace(&mut self.start_missing, true)
    }

    pub fn accept(
        &mut self,
        receipt: &CoordinatorReceipt,
        candidate: &[u8],
    ) -> Result<bool, CoordinatorChainError> {
        if self.frozen {
            return Err(CoordinatorChainError::Frozen);
        }
        if receipt.coordination_id != self.coordination_id
            || !receipt.verify(&self.verifying_key, candidate)
        {
            return Err(CoordinatorChainError::InvalidReceipt);
        }
        let receipt_hash = receipt.receipt_hash();
        if receipt.sequence <= self.last_sequence {
            let Some((accepted_prior, accepted_hash)) =
                self.accepted_receipts.get(&receipt.sequence)
            else {
                return Err(CoordinatorChainError::InvalidReceipt);
            };
            if receipt_hash == *accepted_hash {
                return Ok(false);
            }
            if receipt.prior_receipt_hash == *accepted_prior {
                self.frozen = true;
                return Err(CoordinatorChainError::Fork);
            }
            return Err(CoordinatorChainError::InvalidReceipt);
        }
        if !self.is_next(receipt) {
            return Err(CoordinatorChainError::MissingReceipt);
        }
        if receipt.prior_receipt_hash != self.receipt_head {
            return Err(CoordinatorChainError::Diverged);
        }
        self.last_sequence = receipt.sequence;
        self.last_prior_hash = receipt.prior_receipt_hash;
        self.receipt_head = receipt_hash;
        self.start_missing = false;
        self.accepted_receipts
            .insert(receipt.sequence, (receipt.prior_receipt_hash, receipt_hash));
        while self.accepted_receipts.len() > 256 {
            self.accepted_receipts.pop_first();
        }
        Ok(true)
    }

    pub(crate) fn is_start_missing(&self) -> bool {
        self.start_missing
    }

    pub fn is_frozen(&self) -> bool {
        self.frozen
    }

    pub fn last_sequence(&self) -> u64 {
        self.last_sequence
    }

    pub fn receipt_head(&self) -> [u8; 32] {
        self.receipt_head
    }

    pub(crate) fn encode(&self) -> Vec<u8> {
        proto::CoordinatorChainState {
            version: PROTOCOL_VERSION,
            coordination_id: self.coordination_id.to_vec(),
            verifying_key: self.verifying_key.to_vec(),
            last_sequence: self.last_sequence,
            receipt_head: self.receipt_head.to_vec(),
            last_prior_hash: self.last_prior_hash.to_vec(),
            accepted_receipts: self
                .accepted_receipts
                .iter()
                .map(|(sequence, (prior_receipt_hash, receipt_hash))| {
                    proto::CoordinatorChainEntry {
                        sequence: *sequence,
                        prior_receipt_hash: prior_receipt_hash.to_vec(),
                        receipt_hash: receipt_hash.to_vec(),
                    }
                })
                .collect(),
            frozen: self.frozen,
            start_missing: self.start_missing,
        }
        .encode_to_vec()
    }

    pub(crate) fn decode(
        bytes: &[u8],
        coordination_id: [u8; 32],
        verifying_key: SigningPublicKey,
    ) -> Result<Self, CoordinatorChainError> {
        let state: proto::CoordinatorChainState = decode_bounded(
            bytes,
            MAX_MLS_OBJECT_BYTES,
            CoordinatorChainError::ResourceLimit,
            CoordinatorChainError::Malformed,
        )?;
        let entry_count = state.accepted_receipts.len();
        if state.version != PROTOCOL_VERSION
            || fixed::<32, _>(&state.coordination_id, CoordinatorChainError::Malformed)?
                != coordination_id
            || SigningPublicKey::from_bytes(&state.verifying_key)
                .map_err(|_| CoordinatorChainError::Malformed)?
                != verifying_key
            || entry_count > 256
        {
            return Err(CoordinatorChainError::Malformed);
        }
        let accepted_receipts = state
            .accepted_receipts
            .into_iter()
            .map(|entry| {
                Ok((
                    entry.sequence,
                    (
                        fixed::<32, _>(
                            &entry.prior_receipt_hash,
                            CoordinatorChainError::Malformed,
                        )?,
                        fixed::<32, _>(&entry.receipt_hash, CoordinatorChainError::Malformed)?,
                    ),
                ))
            })
            .collect::<Result<BTreeMap<_, _>, CoordinatorChainError>>()?;
        if accepted_receipts.len() != entry_count {
            return Err(CoordinatorChainError::Malformed);
        }
        let chain = Self {
            coordination_id,
            verifying_key,
            last_sequence: state.last_sequence,
            receipt_head: fixed(&state.receipt_head, CoordinatorChainError::Malformed)?,
            last_prior_hash: fixed(&state.last_prior_hash, CoordinatorChainError::Malformed)?,
            accepted_receipts,
            frozen: state.frozen,
            start_missing: state.start_missing,
        };
        chain.validate_checkpoint()?;
        Ok(chain)
    }

    fn validate_checkpoint(&self) -> Result<(), CoordinatorChainError> {
        if self.last_sequence == 0 {
            return (self.receipt_head == [0; 32]
                && self.last_prior_hash == [0; 32]
                && self.accepted_receipts.is_empty())
            .then_some(())
            .ok_or(CoordinatorChainError::Malformed);
        }
        let Some((last_sequence, (last_prior, last_hash))) =
            self.accepted_receipts.last_key_value()
        else {
            return (self.last_prior_hash == [0; 32])
                .then_some(())
                .ok_or(CoordinatorChainError::Malformed);
        };
        if *last_sequence != self.last_sequence
            || *last_prior != self.last_prior_hash
            || *last_hash != self.receipt_head
            || self
                .accepted_receipts
                .iter()
                .zip(self.accepted_receipts.iter().skip(1))
                .any(
                    |((left_sequence, (_, left_hash)), (right_sequence, (right_prior, _)))| {
                        *right_sequence != left_sequence + 1 || right_prior != left_hash
                    },
                )
        {
            return Err(CoordinatorChainError::Malformed);
        }
        Ok(())
    }
}

pub fn coordinator_receipt_transcript(
    coordination_id: [u8; 32],
    sequence: u64,
    prior_receipt_hash: [u8; 32],
    claimed_base_epoch: u64,
    entry_hash: [u8; 32],
) -> Vec<u8> {
    let mut transcript = Vec::with_capacity(COORDINATOR_RECEIPT_DOMAIN.len() + 112);
    transcript.extend_from_slice(COORDINATOR_RECEIPT_DOMAIN);
    transcript.extend_from_slice(&coordination_id);
    transcript.extend_from_slice(&sequence.to_be_bytes());
    transcript.extend_from_slice(&prior_receipt_hash);
    transcript.extend_from_slice(&claimed_base_epoch.to_be_bytes());
    transcript.extend_from_slice(&entry_hash);
    transcript
}

use std::collections::BTreeMap;
