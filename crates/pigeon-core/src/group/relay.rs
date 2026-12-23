use prost::Message;
use sha2::{Digest, Sha256};

use super::{PigeonGroupPolicy, PolicyEvent, relay_capability_id};
use crate::Error;
use crate::directory::GroupList;
use crate::identity::{
    IdentityPurpose, SIGNING_PUBLIC_KEY_BYTES, SecureIdentity, Signature, SigningPublicKey,
};
use crate::wire::{
    MAX_GROUP_MEMBERS, MAX_MLS_OBJECT_BYTES, check_version, decode_bounded, fixed, proto,
};

const REGISTRATION_VERSION: u32 = 2;
const CONTROL_VERSION: u32 = 2;
const REGISTRATION_DOMAIN: &[u8] = b"pigeon.relay.group.registration.v2";
const CHALLENGE_DOMAIN: &[u8] = b"pigeon.relay.group.challenge.v2";
const UNHELD_CONTROLLER_DOMAIN: &[u8] = b"pigeon.group.unheld-controller.v1";

pub(crate) fn challenge_transcript(
    coordination_id: [u8; 32],
    capability_id: [u8; 32],
    nonce: [u8; 32],
) -> Vec<u8> {
    let mut transcript = Vec::with_capacity(CHALLENGE_DOMAIN.len() + 96);
    transcript.extend_from_slice(CHALLENGE_DOMAIN);
    transcript.extend_from_slice(&coordination_id);
    transcript.extend_from_slice(&capability_id);
    transcript.extend_from_slice(&nonce);
    transcript
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupRelayCapability {
    capability_id: [u8; 32],
    public_key: SigningPublicKey,
    can_append: bool,
    can_read: bool,
    can_control: bool,
}

impl GroupRelayCapability {
    pub fn capability_id(&self) -> [u8; 32] {
        self.capability_id
    }

    pub fn public_key(&self) -> SigningPublicKey {
        self.public_key
    }

    pub fn can_append(&self) -> bool {
        self.can_append
    }

    pub fn can_read(&self) -> bool {
        self.can_read
    }

    pub fn can_control(&self) -> bool {
        self.can_control
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupRelayControlKind {
    ReplaceAll,
    RevokeAll,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupRelayControl {
    coordination_id: [u8; 32],
    kind: GroupRelayControlKind,
    capabilities: Vec<GroupRelayCapability>,
    expected_generation: u64,
    new_generation: u64,
    permanent_controller_public_key: SigningPublicKey,
}

impl GroupRelayControl {
    pub fn for_transition(
        prior: &PigeonGroupPolicy,
        next: &PigeonGroupPolicy,
        prior_epoch: u64,
        next_epoch: u64,
        event: &PolicyEvent,
    ) -> Result<Option<Self>, super::PolicyError> {
        Self::for_transition_with_lists(prior, next, prior_epoch, next_epoch, event, &[])
    }

    /// Like [`Self::for_transition`], with the device lists the change's commit
    /// carried.
    pub(crate) fn for_transition_with_lists(
        prior: &PigeonGroupPolicy,
        next: &PigeonGroupPolicy,
        _prior_epoch: u64,
        next_epoch: u64,
        event: &PolicyEvent,
        lists: &[GroupList],
    ) -> Result<Option<Self>, super::PolicyError> {
        prior.validate_event(next, event, lists)?;
        if prior.coordination_id() != next.coordination_id() {
            return Err(super::PolicyError::UnexpectedTransition);
        }
        // Only the permanent controller may revoke a group. Nobody holds a
        // version 5 group's, so its members keep their capabilities, nobody
        // writes, and the relay's lease on the group runs out.
        let revokes = next.dissolved() && next.persons().is_none();
        let kind = if revokes {
            GroupRelayControlKind::RevokeAll
        } else {
            GroupRelayControlKind::ReplaceAll
        };
        let capabilities = if revokes {
            Vec::new()
        } else {
            capabilities_for_policy(next, next_epoch)?
        };
        Ok(Some(Self {
            coordination_id: prior.coordination_id(),
            kind,
            capabilities,
            expected_generation: prior.revision(),
            new_generation: next.revision(),
            permanent_controller_public_key: permanent_controller(next)?,
        }))
    }

    pub fn coordination_id(&self) -> [u8; 32] {
        self.coordination_id
    }

    pub fn kind(&self) -> GroupRelayControlKind {
        self.kind
    }

    pub fn capabilities(&self) -> &[GroupRelayCapability] {
        &self.capabilities
    }

    pub fn expected_generation(&self) -> u64 {
        self.expected_generation
    }

    pub fn new_generation(&self) -> u64 {
        self.new_generation
    }

    pub fn permanent_controller_public_key(&self) -> SigningPublicKey {
        self.permanent_controller_public_key
    }

    pub fn encode(&self) -> Vec<u8> {
        proto::GroupRelayControl {
            version: CONTROL_VERSION,
            coordination_id: self.coordination_id.to_vec(),
            kind: match self.kind {
                GroupRelayControlKind::ReplaceAll => proto::GroupRelayControlKind::ReplaceAll,
                GroupRelayControlKind::RevokeAll => proto::GroupRelayControlKind::RevokeAll,
            } as i32,
            public_key: Vec::new(),
            capabilities: self.capabilities.iter().map(capability_proto).collect(),
            expected_generation: self.expected_generation,
            new_generation: self.new_generation,
            permanent_controller_public_key: self.permanent_controller_public_key.to_vec(),
        }
        .encode_to_vec()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        let control: proto::GroupRelayControl = decode_bounded(
            bytes,
            MAX_MLS_OBJECT_BYTES,
            Error::ResourceLimit("group relay control bytes"),
            Error::Serialization,
        )?;
        let kind = match proto::GroupRelayControlKind::try_from(control.kind)
            .map_err(|_| Error::Serialization)?
        {
            proto::GroupRelayControlKind::ReplaceAll => GroupRelayControlKind::ReplaceAll,
            proto::GroupRelayControlKind::RevokeAll => GroupRelayControlKind::RevokeAll,
            _ => return Err(Error::Serialization),
        };
        if control.version != CONTROL_VERSION
            || control.new_generation != control.expected_generation.saturating_add(1)
        {
            return Err(Error::Serialization);
        }
        let capabilities = control
            .capabilities
            .into_iter()
            .map(capability_from_proto)
            .collect::<Result<Vec<_>, _>>()?;
        match kind {
            GroupRelayControlKind::ReplaceAll => validate_capabilities(&capabilities)?,
            GroupRelayControlKind::RevokeAll if !capabilities.is_empty() => {
                return Err(Error::Serialization);
            }
            GroupRelayControlKind::RevokeAll => {}
        }
        Ok(Self {
            coordination_id: fixed(&control.coordination_id, Error::InvalidKey)?,
            kind,
            capabilities,
            expected_generation: control.expected_generation,
            new_generation: control.new_generation,
            permanent_controller_public_key: SigningPublicKey::from_bytes(
                &control.permanent_controller_public_key,
            )?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupRelayRegistration {
    coordination_id: [u8; 32],
    capabilities: Vec<GroupRelayCapability>,
    signature: Signature,
    authorization_generation: u64,
    permanent_controller_public_key: SigningPublicKey,
}

impl GroupRelayRegistration {
    pub fn create(
        identity: &impl SecureIdentity,
        policy: &PigeonGroupPolicy,
        epoch: u64,
    ) -> Result<Self, Error> {
        let signer = identity.ensure_public_key(IdentityPurpose::GroupCapability(
            *policy.group_id().as_bytes(),
        ))?;
        let controls = |member: &&SigningPublicKey| policy.commits_requests(**member);
        if !policy
            .members()
            .iter()
            .filter(controls)
            .filter_map(|member| policy.member_capability_key(*member))
            .any(|key| key == signer)
        {
            return Err(Error::InvalidSignature);
        }
        let capabilities = capabilities_for_policy(policy, epoch)?;
        let permanent_controller_public_key = permanent_controller(policy)?;
        let signature = identity.sign(
            IdentityPurpose::GroupCapability(*policy.group_id().as_bytes()),
            &registration_transcript(
                policy.coordination_id(),
                policy.revision(),
                permanent_controller_public_key,
                &capabilities,
            ),
        )?;
        Ok(Self {
            coordination_id: policy.coordination_id(),
            capabilities,
            signature,
            authorization_generation: policy.revision(),
            permanent_controller_public_key,
        })
    }

    pub fn verify(&self) -> Result<(), Error> {
        validate_capabilities(&self.capabilities)?;
        if !self.capabilities.iter().any(|capability| {
            capability.public_key == self.permanent_controller_public_key && capability.can_control
        }) {
            return Err(Error::InvalidSignature);
        }
        let transcript = registration_transcript(
            self.coordination_id,
            self.authorization_generation,
            self.permanent_controller_public_key,
            &self.capabilities,
        );
        let valid_signers = self
            .capabilities
            .iter()
            .filter(|capability| capability.can_control)
            .filter(|capability| {
                capability
                    .public_key
                    .verify(&transcript, &self.signature)
                    .is_ok()
            })
            .count();
        (valid_signers == 1)
            .then_some(())
            .ok_or(Error::InvalidSignature)
    }

    pub fn coordination_id(&self) -> [u8; 32] {
        self.coordination_id
    }

    pub fn capabilities(&self) -> &[GroupRelayCapability] {
        &self.capabilities
    }

    pub fn signature(&self) -> Signature {
        self.signature
    }

    pub fn authorization_generation(&self) -> u64 {
        self.authorization_generation
    }

    pub fn permanent_controller_public_key(&self) -> SigningPublicKey {
        self.permanent_controller_public_key
    }

    pub fn encode(&self) -> Vec<u8> {
        proto::GroupRelayRegistration {
            version: REGISTRATION_VERSION,
            coordination_id: self.coordination_id.to_vec(),
            capabilities: self.capabilities.iter().map(capability_proto).collect(),
            signature: self.signature.to_vec(),
            authorization_generation: self.authorization_generation,
            permanent_controller_public_key: self.permanent_controller_public_key.to_vec(),
        }
        .encode_to_vec()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        let value: proto::GroupRelayRegistration = decode_bounded(
            bytes,
            MAX_MLS_OBJECT_BYTES,
            Error::ResourceLimit("group relay registration bytes"),
            Error::Serialization,
        )?;
        check_version(
            "group relay registration",
            value.version,
            REGISTRATION_VERSION,
        )?;
        let registration = Self {
            coordination_id: fixed(&value.coordination_id, Error::InvalidKey)?,
            capabilities: value
                .capabilities
                .into_iter()
                .map(capability_from_proto)
                .collect::<Result<_, _>>()?,
            signature: Signature::from_bytes(&value.signature)?,
            authorization_generation: value.authorization_generation,
            permanent_controller_public_key: SigningPublicKey::from_bytes(
                &value.permanent_controller_public_key,
            )?,
        };
        registration.verify()?;
        Ok(registration)
    }
}

/// The key the relay never lets out of a group's capability set.
fn permanent_controller(
    policy: &PigeonGroupPolicy,
) -> Result<SigningPublicKey, super::PolicyError> {
    match policy.persons() {
        Some(_) => Ok(unheld_controller(&policy.coordination_id())),
        None => policy
            .member_capability_key(policy.founder())
            .ok_or(super::PolicyError::InvalidRoster),
    }
}

/// A public key with no private key, so that no device of a version 5 group is
/// one the group can never remove. It is MGF1-SHA-256 (RFC 8017, appendix B.2.1)
/// over the domain and the coordination id: every member can compute it and see
/// that nobody chose it, as with BIP 341's internal key that nobody can spend.
pub(crate) fn unheld_controller(coordination_id: &[u8; 32]) -> SigningPublicKey {
    let mut key = Vec::with_capacity(SIGNING_PUBLIC_KEY_BYTES + 32);
    for counter in 0_u32.. {
        if key.len() >= SIGNING_PUBLIC_KEY_BYTES {
            break;
        }
        let mut hash = Sha256::new();
        hash.update(UNHELD_CONTROLLER_DOMAIN);
        hash.update(coordination_id);
        hash.update(counter.to_be_bytes());
        key.extend_from_slice(&hash.finalize());
    }
    key.truncate(SIGNING_PUBLIC_KEY_BYTES);
    SigningPublicKey::from_bytes(&key).expect("the key was cut to its length")
}

fn capabilities_for_policy(
    policy: &PigeonGroupPolicy,
    epoch: u64,
) -> Result<Vec<GroupRelayCapability>, super::PolicyError> {
    let roster_hash = policy.roster_hash();
    let capability = |public_key, can_control| GroupRelayCapability {
        capability_id: relay_capability_id(
            *policy.group_id().as_bytes(),
            policy.coordination_id(),
            epoch,
            policy.revision(),
            roster_hash,
            public_key,
        ),
        public_key,
        can_append: true,
        can_read: true,
        can_control,
    };
    let mut capabilities = policy
        .members()
        .iter()
        .map(|member| {
            let public_key = policy
                .member_capability_key(*member)
                .ok_or(super::PolicyError::InvalidRoster)?;
            Ok(capability(public_key, policy.commits_requests(*member)))
        })
        .collect::<Result<Vec<_>, _>>()?;
    if policy.persons().is_some() {
        capabilities.push(capability(permanent_controller(policy)?, true));
    }
    capabilities.sort_unstable_by_key(|capability| capability.capability_id);
    Ok(capabilities)
}

fn validate_capabilities(capabilities: &[GroupRelayCapability]) -> Result<(), Error> {
    if capabilities.is_empty()
        || capabilities.len() > MAX_GROUP_MEMBERS
        || capabilities
            .windows(2)
            .any(|pair| pair[0].capability_id >= pair[1].capability_id)
        || !capabilities.iter().any(|capability| capability.can_control)
        || capabilities.iter().any(|capability| {
            !capability.can_append || !capability.can_read || capability.capability_id == [0; 32]
        })
    {
        return Err(Error::InvalidSignature);
    }
    Ok(())
}

fn capability_proto(capability: &GroupRelayCapability) -> proto::GroupRelayCapability {
    proto::GroupRelayCapability {
        public_key: capability.public_key.to_vec(),
        can_append: capability.can_append,
        can_read: capability.can_read,
        can_control: capability.can_control,
        capability_id: capability.capability_id.to_vec(),
    }
}

fn capability_from_proto(
    value: proto::GroupRelayCapability,
) -> Result<GroupRelayCapability, Error> {
    Ok(GroupRelayCapability {
        capability_id: fixed(&value.capability_id, Error::InvalidKey)?,
        public_key: SigningPublicKey::from_bytes(&value.public_key)?,
        can_append: value.can_append,
        can_read: value.can_read,
        can_control: value.can_control,
    })
}

fn registration_transcript(
    coordination_id: [u8; 32],
    generation: u64,
    permanent_controller_public_key: SigningPublicKey,
    capabilities: &[GroupRelayCapability],
) -> Vec<u8> {
    let mut transcript = Vec::with_capacity(
        REGISTRATION_DOMAIN.len()
            + 44
            + SIGNING_PUBLIC_KEY_BYTES
            + capabilities.len() * (35 + SIGNING_PUBLIC_KEY_BYTES),
    );
    transcript.extend_from_slice(REGISTRATION_DOMAIN);
    transcript.extend_from_slice(&coordination_id);
    transcript.extend_from_slice(&generation.to_be_bytes());
    transcript.extend_from_slice(permanent_controller_public_key.as_bytes());
    transcript.extend_from_slice(&(capabilities.len() as u32).to_be_bytes());
    for capability in capabilities {
        transcript.extend_from_slice(&capability.capability_id);
        transcript.extend_from_slice(capability.public_key.as_bytes());
        transcript.push(capability.can_append.into());
        transcript.push(capability.can_read.into());
        transcript.push(capability.can_control.into());
    }
    transcript
}
