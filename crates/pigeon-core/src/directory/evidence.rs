// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What shows a group that a change of a person's devices is theirs, and not the
//! idea of the admin who commits it.

use super::{AccountName, DirectoryError, GroupList, PersonId, PinnedDirectory, SpokenDevices};
use crate::Error;
use crate::wire::{fixed, proto};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeviceEvidence {
    /// The person's directory lists the devices.
    Listed(GroupList),
    /// One of the person's own devices says which they are.
    Linked(Box<SpokenDevices>),
}

impl DeviceEvidence {
    /// Reads what a version 5 group goes by. Clients that know no other version skip
    /// `linked_devices`, so refusing a commit over it would part this one from them.
    pub(crate) fn read_list(
        directory: Option<&PinnedDirectory>,
        evidence: &proto::GroupListEvidence,
    ) -> Result<Self, Error> {
        let signer = fixed(&evidence.signer_id, Error::MalformedBundle)?;
        GroupList::read(directory, &evidence.signed_list, signer)
            .map(Self::Listed)
            .map_err(|_| Error::InvalidSignature)
    }

    /// Reads what a version 6 group goes by.
    pub(crate) fn read_linked(evidence: &proto::GroupListEvidence) -> Result<Self, Error> {
        if !evidence.signed_list.is_empty() || !evidence.signer_id.is_empty() {
            return Err(Error::MalformedBundle);
        }
        let said = SpokenDevices::verify(&evidence.linked_devices).map_err(DirectoryError::Link)?;
        Ok(Self::Linked(Box::new(said)))
    }

    pub(crate) fn to_proto(&self) -> proto::GroupListEvidence {
        match self {
            Self::Listed(list) => proto::GroupListEvidence {
                signed_list: list.held().signed().to_vec(),
                signer_id: list.signer().to_vec(),
                linked_devices: Vec::new(),
            },
            Self::Linked(said) => proto::GroupListEvidence {
                linked_devices: said.encode(),
                ..Default::default()
            },
        }
    }

    pub(crate) fn account(&self) -> AccountName {
        match self {
            Self::Listed(list) => list.held().list().account().clone(),
            Self::Linked(said) => said.account(),
        }
    }

    pub(crate) fn person_id(&self) -> PersonId {
        self.account().person_id()
    }

    pub(crate) fn digest(&self) -> [u8; 32] {
        match self {
            Self::Listed(list) => list.held().digest(),
            Self::Linked(said) => said.digest(),
        }
    }

    pub(crate) fn as_list(&self) -> Option<&GroupList> {
        match self {
            Self::Listed(list) => Some(list),
            Self::Linked(_) => None,
        }
    }

    pub(crate) fn as_said(&self) -> Option<&SpokenDevices> {
        match self {
            Self::Listed(_) => None,
            Self::Linked(said) => Some(said),
        }
    }
}
