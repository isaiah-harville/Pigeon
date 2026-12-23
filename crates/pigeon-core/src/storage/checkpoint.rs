// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! One generation of the client's state as a store sees it: whole, or in parts
//! that are written only when they change.
//!
//! What changed is found by comparing the two generations, never tracked by
//! the code that changes them, so nothing can forget to save a chat.

use std::collections::HashMap;

use prost::Message;
use sha2::{Digest, Sha256};

use super::mls_state::{self, group_owner};
use super::{SealedCheckpoint, StorageError};
use crate::Error;
use crate::wire::{CHECKPOINT_VERSION, check_version, proto};

const CONTACT: u8 = b'c';
const PERSON: u8 = b'p';
const MLS: u8 = b'm';
const WAITING: u8 = b'w';

/// What a store loaded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StoredCheckpoint {
    Whole(SealedCheckpoint),
    Parts {
        generation: u64,
        main: Vec<u8>,
        /// Every part the store keeps, in any order.
        parts: Vec<StoredPart>,
    },
}

/// A part as its store kept it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredPart {
    pub id: Vec<u8>,
    pub bytes: Vec<u8>,
}

/// The generation a transaction made, for a store to replace the last one with.
pub struct NextCheckpoint<'a> {
    previous: &'a proto::ClientCheckpoint,
    next: &'a proto::ClientCheckpoint,
}

/// A chat, a group's MLS state, an unused KeyPackage, a person, or a payload
/// that waits for devices.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NextPart<'a> {
    contact: Option<&'a proto::StoredPairwiseContact>,
    person: Option<&'a proto::StoredPerson>,
    mls: Option<&'a proto::StoredMlsState>,
    waiting: Option<&'a proto::WaitingPayload>,
    changed: bool,
}

impl<'a> NextCheckpoint<'a> {
    /// The step from `previous`, which the store holds, to `next`. The client
    /// makes these; a store's own tests can too.
    pub fn new(previous: &'a proto::ClientCheckpoint, next: &'a proto::ClientCheckpoint) -> Self {
        Self { previous, next }
    }

    pub fn generation(&self) -> u64 {
        self.next.generation
    }

    /// Everything as one object, in the format every release has read.
    pub fn whole(&self) -> Result<SealedCheckpoint, StorageError> {
        let state = proto::ClientCheckpoint {
            openmls_checkpoint: mls_state::merge(&self.next.mls_states)
                .map_err(|_| StorageError::Corrupt)?,
            mls_states: Vec::new(),
            ..self.next.clone()
        };
        let bytes = state.encode_to_vec();
        Ok(SealedCheckpoint {
            generation: self.next.generation,
            sha256: Sha256::digest(&bytes).into(),
            bytes,
        })
    }

    /// What a store in parts writes every time. It names every part, so a
    /// store cannot load one generation's main with another's parts missing.
    pub fn main(&self) -> Vec<u8> {
        let part_ids = parts_of(self.next).iter().map(NextPart::id).collect();
        proto::CheckpointMain {
            state: Some(without_parts(self.next)),
            part_ids,
        }
        .encode_to_vec()
    }

    /// Every part of this generation. A store that has none yet writes all of
    /// them, and one that has the generation before writes those that changed.
    /// It forgets each part that is no longer here.
    pub fn parts(&self) -> Vec<NextPart<'a>> {
        let previous = parts_of(self.previous);
        let previous: HashMap<_, _> = previous.iter().map(|part| (part.id(), part)).collect();
        parts_of(self.next)
            .into_iter()
            .map(|part| NextPart {
                changed: previous.get(&part.id()) != Some(&&part),
                ..part
            })
            .collect()
    }
}

impl<'a> NextPart<'a> {
    fn of(part: &'a proto::CheckpointPart) -> Self {
        Self {
            contact: part.contact.as_ref(),
            person: part.person.as_ref(),
            mls: part.mls.as_ref(),
            waiting: part.waiting.as_ref(),
            changed: false,
        }
    }

    /// Names the part in every generation that has it.
    pub fn id(&self) -> Vec<u8> {
        if let Some(contact) = self.contact {
            [&[CONTACT], contact.member_id.as_slice()].concat()
        } else if let Some(person) = self.person {
            [&[PERSON], person.person_id.as_slice()].concat()
        } else if let Some(waiting) = self.waiting {
            [&[WAITING], waiting.waiting_id.as_slice()].concat()
        } else {
            let owner = self.mls.map_or(&[][..], |mls| &mls.owner);
            [&[MLS], owner].concat()
        }
    }

    pub fn is_changed(&self) -> bool {
        self.changed
    }

    pub fn encode(&self) -> Vec<u8> {
        proto::CheckpointPart {
            contact: self.contact.cloned(),
            person: self.person.cloned(),
            mls: self.mls.cloned(),
            waiting: self.waiting.cloned(),
        }
        .encode_to_vec()
    }
}

/// A contact's chat goes with the contact, so an ordinary message writes one
/// part.
fn parts_of(state: &proto::ClientCheckpoint) -> Vec<NextPart<'_>> {
    let mut mls: HashMap<_, _> = state
        .mls_states
        .iter()
        .map(|mls| (mls.owner.as_slice(), mls))
        .collect();
    let contacts: Vec<_> = state
        .pairwise_contacts
        .iter()
        .map(|contact| NextPart {
            contact: Some(contact),
            mls: mls.remove(group_owner(&contact.group_id).as_slice()),
            ..Default::default()
        })
        .collect();
    let persons = state.persons.iter().map(|person| NextPart {
        person: Some(person),
        ..Default::default()
    });
    let alone = state
        .mls_states
        .iter()
        .filter(|state| mls.contains_key(state.owner.as_slice()))
        .map(|state| NextPart {
            mls: Some(state),
            ..Default::default()
        });
    let waiting = state.waiting_payloads.iter().map(|waiting| NextPart {
        waiting: Some(waiting),
        ..Default::default()
    });
    contacts
        .into_iter()
        .chain(persons)
        .chain(alone)
        .chain(waiting)
        .collect()
}

fn without_parts(state: &proto::ClientCheckpoint) -> proto::ClientCheckpoint {
    proto::ClientCheckpoint {
        pairwise_contacts: Vec::new(),
        persons: Vec::new(),
        waiting_payloads: Vec::new(),
        mls_states: Vec::new(),
        ..state.clone()
    }
}

impl StoredCheckpoint {
    /// Decodes what a store loaded into the state it holds in memory. Refuses
    /// it when it is over `max_bytes`, or a part is missing, repeated, extra,
    /// or not what its id says.
    pub(crate) fn into_state(self, max_bytes: usize) -> Result<proto::ClientCheckpoint, Error> {
        let (generation, state) = match self {
            Self::Whole(sealed) => (sealed.generation, split_whole(&sealed, max_bytes)?),
            Self::Parts {
                generation,
                main,
                parts,
            } => {
                let bytes = main.len() + parts.iter().map(|part| part.bytes.len()).sum::<usize>();
                if bytes > max_bytes {
                    return Err(StorageError::Corrupt.into());
                }
                (generation, join(&main, &parts)?)
            }
        };
        if state.generation != generation || !mls_state::are_well_formed(&state.mls_states) {
            return Err(StorageError::Corrupt.into());
        }
        Ok(state)
    }
}

fn split_whole(
    sealed: &SealedCheckpoint,
    max_bytes: usize,
) -> Result<proto::ClientCheckpoint, Error> {
    if sealed.bytes.len() > max_bytes || Sha256::digest(&sealed.bytes).as_slice() != sealed.sha256 {
        return Err(StorageError::Corrupt.into());
    }
    let mut state = decode::<proto::ClientCheckpoint>(&sealed.bytes)?;
    check_version("client checkpoint", state.version, CHECKPOINT_VERSION)?;
    if !state.mls_states.is_empty() {
        return Err(StorageError::Corrupt.into());
    }
    state.mls_states = mls_state::split(&std::mem::take(&mut state.openmls_checkpoint))
        .map_err(|_| StorageError::Corrupt)?;
    Ok(state)
}

fn join(main: &[u8], parts: &[StoredPart]) -> Result<proto::ClientCheckpoint, Error> {
    let main = decode::<proto::CheckpointMain>(main)?;
    let mut state = main.state.ok_or(StorageError::Corrupt)?;
    check_version("client checkpoint", state.version, CHECKPOINT_VERSION)?;
    if parts.len() != main.part_ids.len() || without_parts(&state) != state {
        return Err(StorageError::Corrupt.into());
    }
    let mut parts: HashMap<_, _> = parts
        .iter()
        .map(|part| (part.id.as_slice(), part.bytes.as_slice()))
        .collect();
    for id in &main.part_ids {
        let bytes = parts.remove(id.as_slice()).ok_or(StorageError::Corrupt)?;
        let part = decode::<proto::CheckpointPart>(bytes)?;
        if NextPart::of(&part).id() != *id {
            return Err(StorageError::Corrupt.into());
        }
        state.pairwise_contacts.extend(part.contact);
        state.persons.extend(part.person);
        state.mls_states.extend(part.mls);
        state.waiting_payloads.extend(part.waiting);
    }
    state
        .mls_states
        .sort_unstable_by(|left, right| left.owner.cmp(&right.owner));
    Ok(state)
}

fn decode<M: Message + Default>(bytes: &[u8]) -> Result<M, StorageError> {
    M::decode(bytes).map_err(|_| StorageError::Corrupt)
}
