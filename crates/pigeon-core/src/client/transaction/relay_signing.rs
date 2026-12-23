//! Signatures a group relay checks, made inside the identity boundary. The
//! host supplies only public inputs; it never builds a signed transcript or
//! handles the capability key.

use super::PigeonClient;
use super::group_policy::is_recovery;
use super::snapshot::pending_active_capability_id;
use crate::attachment::{BLOB_LOCATOR_BYTES, BlobPutAuthorization, blob_put_transcript};
use crate::group::{PigeonGroupPolicy, group_relay_challenge_transcript, relay_capability_id};
use crate::identity::{IdentityPurpose, SecureIdentity, Signature};
use crate::storage::StateStore;
use crate::wire::{MAX_GROUP_MEMBERS, fixed};
use crate::{Error, GroupId};

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    /// Signs the relay's group-capability challenge.
    pub fn sign_group_relay_challenge(
        &self,
        group_id: GroupId,
        nonce: [u8; 32],
    ) -> Result<Signature, Error> {
        let (coordination_id, capability_id) = self.relay_capability(group_id)?;
        self.sign_with_capability(
            group_id,
            &group_relay_challenge_transcript(coordination_id, capability_id, nonce),
        )
    }

    /// Signs the challenge of the relay connection for `coordination_id`: the
    /// group's own, one it left, or the one that a change this member started
    /// would move it to. The relay there must know the group before it moves, so
    /// it is answered with the capability the change registered.
    pub fn sign_group_relay_challenge_at(
        &self,
        group_id: GroupId,
        coordination_id: [u8; 32],
        nonce: [u8; 32],
    ) -> Result<Signature, Error> {
        let elsewhere = self
            .former_capability(group_id, coordination_id)?
            .or(self.next_capability(group_id, coordination_id)?);
        let Some(capability_id) = elsewhere else {
            return self.sign_group_relay_challenge(group_id, nonce);
        };
        self.sign_with_capability(
            group_id,
            &group_relay_challenge_transcript(coordination_id, capability_id, nonce),
        )
    }

    /// Authorizes storing the blob named `locator` on the group relay for
    /// `readers` members (1 to `MAX_GROUP_MEMBERS`): an ML-DSA-65 signature
    /// by this member's group capability key over [`blob_put_transcript`].
    pub fn sign_group_blob_put(
        &self,
        group_id: GroupId,
        locator: [u8; BLOB_LOCATOR_BYTES],
        readers: u32,
    ) -> Result<BlobPutAuthorization, Error> {
        if readers == 0 || readers as usize > MAX_GROUP_MEMBERS {
            return Err(Error::ResourceLimit("blob readers"));
        }
        let (coordination_id, capability_id) = self.relay_capability(group_id)?;
        let signature = self.sign_with_capability(
            group_id,
            &blob_put_transcript(coordination_id, capability_id, locator, readers),
        )?;
        Ok(BlobPutAuthorization {
            coordination_id,
            capability_id,
            signature,
        })
    }

    /// The group's coordination id and the capability id the relay knows
    /// this member's capability key by. Fails unless the authenticated policy
    /// names the key this identity signs with.
    fn relay_capability(&self, group_id: GroupId) -> Result<([u8; 32], [u8; 32]), Error> {
        let stored = self
            .state
            .groups
            .iter()
            .find(|stored| stored.group_id.as_slice() == group_id.as_bytes())
            .ok_or(Error::InvalidKey)?;
        let policy = PigeonGroupPolicy::decode(&stored.policy)?;
        let local_identity = self.identity.ensure_public_key(IdentityPurpose::Root)?;
        let policy_capability = policy
            .member_capability_key(local_identity)
            .ok_or(Error::InvalidKey)?;
        let signing_capability = self
            .identity
            .ensure_public_key(IdentityPurpose::GroupCapability(*group_id.as_bytes()))?;
        if policy_capability != signing_capability {
            return Err(Error::InvalidSignature);
        }
        let capability_id = pending_active_capability_id(&self.state, policy.group_id())
            .map(<[u8; 32]>::try_from)
            .transpose()
            .map_err(|_| Error::Serialization)?
            .unwrap_or_else(|| {
                relay_capability_id(
                    *policy.group_id().as_bytes(),
                    policy.coordination_id(),
                    stored.epoch,
                    policy.revision(),
                    policy.roster_hash(),
                    policy_capability,
                )
            });
        Ok((policy.coordination_id(), capability_id))
    }

    fn former_capability(
        &self,
        group_id: GroupId,
        coordination_id: [u8; 32],
    ) -> Result<Option<[u8; 32]>, Error> {
        self.state
            .groups
            .iter()
            .filter(|stored| stored.group_id == group_id.as_bytes())
            .flat_map(|stored| &stored.former_mailboxes)
            .find(|former| former.coordination_id == coordination_id)
            .map(|former| fixed(&former.capability_id, Error::Serialization))
            .transpose()
    }

    /// The capability id this member has under a pending change that moves the
    /// group to `coordination_id`, or `None` when there is no such change.
    fn next_capability(
        &self,
        group_id: GroupId,
        coordination_id: [u8; 32],
    ) -> Result<Option<[u8; 32]>, Error> {
        let own = self
            .identity
            .ensure_public_key(IdentityPurpose::GroupCapability(*group_id.as_bytes()))?;
        for pending in &self.state.pending_group_mutations {
            if pending.group_id != group_id.as_bytes() {
                continue;
            }
            let next = PigeonGroupPolicy::decode(&pending.next_policy)?;
            if next.coordination_id() != coordination_id
                || (pending.registration_item_id.is_empty() && !is_recovery(pending)?)
            {
                continue;
            }
            let local_identity = self.identity.ensure_public_key(IdentityPurpose::Root)?;
            if next.member_capability_key(local_identity) != Some(own) {
                return Err(Error::InvalidSignature);
            }
            let epoch = pending
                .base_epoch
                .checked_add(1)
                .ok_or(Error::Serialization)?;
            return Ok(Some(relay_capability_id(
                *next.group_id().as_bytes(),
                coordination_id,
                epoch,
                next.revision(),
                next.roster_hash(),
                own,
            )));
        }
        Ok(None)
    }

    fn sign_with_capability(
        &self,
        group_id: GroupId,
        transcript: &[u8],
    ) -> Result<Signature, Error> {
        self.identity
            .sign(
                IdentityPurpose::GroupCapability(*group_id.as_bytes()),
                transcript,
            )
            .map_err(Error::from)
    }
}
