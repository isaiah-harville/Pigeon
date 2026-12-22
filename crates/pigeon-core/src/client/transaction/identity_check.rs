// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use openmls::prelude::{GroupId, MlsGroup};
use openmls_traits::OpenMlsProvider;

use super::PigeonClient;
use crate::Error;
use crate::identity::{IdentityPurpose, MlsLeafBinding, SecureIdentity, SigningPublicKey};
use crate::storage::{StateStore, TransactionalOpenMlsStorage};
use crate::wire::proto;

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    /// Checks that this client's identity made its leaf in every chat and
    /// group the checkpoint holds, for a host that joins a checkpoint and a
    /// key store it received separately. Fails with [`Error::InvalidKey`] when
    /// the root or the MLS signing key is another one. A checkpoint with no
    /// chats and no groups names no identity, so any passes.
    pub fn verify_identity(&self) -> Result<(), Error> {
        if self.state.openmls_checkpoint.is_empty() {
            return Ok(());
        }
        let root = self.identity.ensure_public_key(IdentityPurpose::Root)?;
        let mls = self.identity.ensure_public_key(IdentityPurpose::Mls)?;
        let storage = TransactionalOpenMlsStorage::from_checkpoint(&self.state.openmls_checkpoint)?;
        for group_id in group_ids(&self.state) {
            let group =
                MlsGroup::load(storage.provider().storage(), &GroupId::from_slice(group_id))
                    .map_err(|_| Error::Serialization)?;
            let Some(leaf) = group.as_ref().and_then(MlsGroup::own_leaf_node) else {
                continue;
            };
            let signer = SigningPublicKey::from_bytes(leaf.signature_key().as_slice())?;
            if MlsLeafBinding::from_leaf(leaf)?.root_public_key() != root || signer != mls {
                return Err(Error::InvalidKey);
            }
        }
        Ok(())
    }
}

fn group_ids(state: &proto::ClientCheckpoint) -> impl Iterator<Item = &[u8]> {
    let chats = state
        .pairwise_contacts
        .iter()
        .map(|contact| contact.group_id.as_slice())
        .filter(|id| !id.is_empty());
    let groups = state.groups.iter().map(|group| group.group_id.as_slice());
    chats.chain(groups)
}
