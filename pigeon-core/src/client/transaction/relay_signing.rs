//! Signatures a group relay checks, made inside the identity boundary. The
//! host supplies only public inputs; it never builds a signed transcript or
//! handles the capability key.

use super::PigeonClient;
use super::snapshot::pending_active_capability_id;
use crate::attachment::{BLOB_LOCATOR_BYTES, BlobPutAuthorization, blob_put_transcript};
use crate::group::{PigeonGroupPolicy, group_relay_challenge_transcript, relay_capability_id};
use crate::identity::{IdentityPurpose, SecureIdentity, Signature};
use crate::storage::StateStore;
use crate::wire::MAX_GROUP_MEMBERS;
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
