use prost::Message;

use super::evidence::{ChangeEvidence, DeviceRejection};
use super::policy::GroupPersons;
use crate::Error;
use crate::directory::{DeviceEvidence, PinnedDirectory};
use crate::wire::{
    MAX_GROUP_MEMBERS, MAX_MLS_OBJECT_BYTES, MAX_PROPOSAL_CANDIDATES, PROTOCOL_VERSION,
    check_version, decode_bounded, proto,
};

/// A coordinator-sequenced MLS commit plus every referenced proposal needed to
/// process it. The relay treats these bytes as opaque.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GroupMutationCandidate {
    proposals: Vec<Vec<u8>>,
    commit: Vec<u8>,
    recovery_certificate: Vec<u8>,
    device_lists: Vec<proto::GroupListEvidence>,
    device_rejection: Option<proto::GroupDeviceRejection>,
}

impl GroupMutationCandidate {
    pub fn new(proposals: Vec<Vec<u8>>, commit: Vec<u8>) -> Result<Self, Error> {
        let candidate = Self {
            proposals,
            commit,
            recovery_certificate: Vec::new(),
            device_lists: Vec::new(),
            device_rejection: None,
        };
        candidate.validate()?;
        Ok(candidate)
    }

    /// A commit that changes who, or which devices, are in a version 5 or 6 group.
    pub(crate) fn with_evidence(commit: Vec<u8>, evidence: &ChangeEvidence) -> Result<Self, Error> {
        let mut candidate = Self::new(Vec::new(), commit)?;
        candidate.device_lists = evidence
            .devices
            .iter()
            .map(DeviceEvidence::to_proto)
            .collect();
        candidate.device_rejection = evidence.rejection.as_ref().map(DeviceRejection::to_proto);
        candidate.validate()?;
        Ok(candidate)
    }

    /// The proof of a device change. Only a version 5 or 6 group reads it: clients
    /// that know neither skip these fields, so in an older group a client
    /// that refused or held a commit over them would part from the others.
    pub(crate) fn evidence(
        &self,
        persons: &GroupPersons,
        directory: Option<&PinnedDirectory>,
    ) -> Result<ChangeEvidence, Error> {
        let is_alone = self.recovery_certificate.is_empty() && self.proposals.is_empty();
        let kinds = [
            !self.device_lists.is_empty(),
            self.device_rejection.is_some(),
        ];
        let kinds = kinds.into_iter().filter(|kind| *kind).count();
        if self.device_lists.len() > MAX_GROUP_MEMBERS || kinds > usize::from(is_alone) {
            return Err(Error::MalformedBundle);
        }
        ChangeEvidence::from_proto(
            persons.are_linked(),
            directory,
            &self.device_lists,
            self.device_rejection.as_ref(),
        )
    }

    pub fn with_recovery(commit: Vec<u8>, recovery_certificate: Vec<u8>) -> Result<Self, Error> {
        let candidate = Self {
            proposals: Vec::new(),
            commit,
            recovery_certificate,
            device_lists: Vec::new(),
            device_rejection: None,
        };
        candidate.validate()?;
        Ok(candidate)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        let decoded: proto::GroupMutationCandidate = decode_bounded(
            bytes,
            MAX_MLS_OBJECT_BYTES,
            Error::ResourceLimit("group mutation candidate bytes"),
            Error::MalformedBundle,
        )?;
        check_version(
            "group mutation candidate",
            decoded.version,
            PROTOCOL_VERSION,
        )?;
        let candidate = Self {
            proposals: decoded.proposals,
            commit: decoded.commit,
            recovery_certificate: decoded.recovery_certificate,
            device_lists: decoded.device_lists,
            device_rejection: decoded.device_rejection,
        };
        candidate.validate()?;
        Ok(candidate)
    }

    pub fn encode(&self) -> Vec<u8> {
        self.to_proto().encode_to_vec()
    }

    fn to_proto(&self) -> proto::GroupMutationCandidate {
        proto::GroupMutationCandidate {
            version: PROTOCOL_VERSION,
            proposals: self.proposals.clone(),
            commit: self.commit.clone(),
            recovery_certificate: self.recovery_certificate.clone(),
            device_lists: self.device_lists.clone(),
            device_rejection: self.device_rejection.clone(),
        }
    }

    pub fn proposals(&self) -> &[Vec<u8>] {
        &self.proposals
    }

    pub fn commit(&self) -> &[u8] {
        &self.commit
    }

    pub fn recovery_certificate(&self) -> Option<&[u8]> {
        (!self.recovery_certificate.is_empty()).then_some(self.recovery_certificate.as_slice())
    }

    fn validate(&self) -> Result<(), Error> {
        if self.commit.is_empty() {
            return Err(Error::MalformedBundle);
        }
        if self.proposals.len() > MAX_PROPOSAL_CANDIDATES {
            return Err(Error::ResourceLimit("MLS proposal candidates"));
        }
        if self.commit.len() > MAX_MLS_OBJECT_BYTES {
            return Err(Error::ResourceLimit("MLS commit bytes"));
        }
        if self.recovery_certificate.len() > MAX_MLS_OBJECT_BYTES {
            return Err(Error::ResourceLimit("group recovery certificate bytes"));
        }
        if !self.recovery_certificate.is_empty() && !self.proposals.is_empty() {
            return Err(Error::MalformedBundle);
        }
        for proposal in &self.proposals {
            if proposal.is_empty() {
                return Err(Error::MalformedBundle);
            }
            if proposal.len() > MAX_MLS_OBJECT_BYTES {
                return Err(Error::ResourceLimit("MLS proposal bytes"));
            }
        }
        if self.to_proto().encoded_len() > MAX_MLS_OBJECT_BYTES {
            return Err(Error::ResourceLimit("group mutation candidate bytes"));
        }
        Ok(())
    }
}
