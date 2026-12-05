use sha2::{Digest, Sha256};

use super::pairwise::AppliedPairwise;
use super::{GROUP_SECURITY_REJECTED_COORDINATOR_ENTRY_CODE, PigeonClient};
use crate::Error;
use crate::client::{ClientOutput, ClientSnapshot};
use crate::group::{PigeonGroupPolicy, group_relay_challenge_transcript, relay_capability_id};
use crate::identity::{IdentityPurpose, SecureIdentity, Signature};
use crate::storage::StateStore;
use crate::wire::{PROTOCOL_VERSION, proto};

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    pub fn checkpoint_generation(&self) -> u64 {
        self.state.generation
    }

    /// Returns the durable application projection without mutating or replacing
    /// the checkpoint. Hosts use this to rebuild UI state after a crash or
    /// relaunch; the core checkpoint remains the sole group-state authority.
    pub fn snapshot(&self) -> Result<ClientSnapshot, Error> {
        let local_identity = self
            .identity
            .ensure_public_key(crate::IdentityPurpose::Root)?;
        let groups = self
            .state
            .groups
            .iter()
            .map(|stored| {
                let policy = PigeonGroupPolicy::decode(&stored.policy)?;
                let coordinator_sequence = crate::group::CoordinatorChain::decode(
                    &stored.coordinator_chain,
                    policy.coordination_id(),
                    policy.coordinator_public_key(),
                )
                .map_err(|_| Error::InvalidSignature)?
                .last_sequence();
                let capability_public_key = policy.member_capability_key(local_identity);
                let pending_capability_id =
                    pending_active_capability_id(&self.state, policy.group_id())
                        .map(<[u8]>::to_vec);
                Ok(proto::GroupState {
                    group_id: policy.group_id().as_bytes().to_vec(),
                    owner_identity: policy.owner().to_vec(),
                    admin_identities: policy
                        .admins()
                        .iter()
                        .map(|identity| identity.to_vec())
                        .collect(),
                    member_identities: policy
                        .members()
                        .iter()
                        .map(|identity| identity.to_vec())
                        .collect(),
                    name: policy.name().to_owned(),
                    relay_url: policy.relay_url().to_owned(),
                    coordination_id: policy.coordination_id().to_vec(),
                    mesh_enabled: policy.mesh_enabled(),
                    epoch: stored.epoch,
                    policy_revision: policy.revision(),
                    dissolved: policy.dissolved(),
                    capability_public_key: capability_public_key
                        .map_or_else(Vec::new, |key| key.to_vec()),
                    coordinator_public_key: policy.coordinator_public_key().to_vec(),
                    capability_id: pending_capability_id.unwrap_or_else(|| {
                        capability_public_key.map_or_else(Vec::new, |key| {
                            relay_capability_id(
                                *policy.group_id().as_bytes(),
                                policy.coordination_id(),
                                stored.epoch,
                                policy.revision(),
                                policy.roster_hash(),
                                key,
                            )
                            .to_vec()
                        })
                    }),
                    coordinator_sequence,
                    local_leave_pending: self
                        .state
                        .pending_group_leaves
                        .iter()
                        .any(|pending| pending.group_id == stored.group_id),
                    pending_invitee_identities: self
                        .state
                        .pending_group_invitations
                        .iter()
                        .filter(|invitation| invitation.group_id == stored.group_id)
                        .flat_map(|invitation| &invitation.invitees)
                        .map(|invitee| invitee.identity.clone())
                        .collect(),
                })
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let pairwise_contacts = self
            .state
            .pairwise_contacts
            .iter()
            .map(|contact| proto::PairwiseContactState {
                identity: contact.identity.clone(),
                relationship: contact.relationship,
                introduction_received: contact.introduction_received,
                introduction_sent: contact.introduction_sent,
                member_id: contact.member_id.clone(),
                established: !contact.group_id.is_empty(),
                mailbox_address: contact.mailbox_address.clone(),
            })
            .collect();
        Ok(ClientSnapshot {
            inner: proto::ClientSnapshot {
                checkpoint_generation: self.state.generation,
                groups,
                pending_outbound: self
                    .state
                    .pending_outbound
                    .iter()
                    .filter(|item| !super::pairwise::is_addressed_group_control(item.kind))
                    .cloned()
                    .collect(),
                pending_events: self.state.pending_events.clone(),
                pairwise_contacts,
                group_invites: self.group_invite_snapshot()?,
                group_invite_joins: self.group_invite_join_snapshot()?,
            },
        })
    }

    /// Signs the relay's group-capability challenge inside the identity/core
    /// boundary. The host supplies only the authenticated group id and nonce;
    /// it never constructs the signed transcript or handles the private key.
    pub fn sign_group_relay_challenge(
        &self,
        group_id: crate::GroupId,
        nonce: [u8; 32],
    ) -> Result<Signature, Error> {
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
        self.identity
            .sign(
                IdentityPurpose::GroupCapability(*group_id.as_bytes()),
                &group_relay_challenge_transcript(policy.coordination_id(), capability_id, nonce),
            )
            .map_err(Error::from)
    }

    /// This client's member id, the commitment its contact card carries.
    pub fn member_id(&self) -> Result<crate::MemberId, Error> {
        Ok(crate::MemberId::of(
            &self.identity.ensure_public_key(IdentityPurpose::Root)?,
        ))
    }

    /// This client's encoded contact card, read at its root key's mailbox on
    /// `relay_urls`.
    pub fn contact_card(
        &self,
        name: impl Into<String>,
        relay_urls: Vec<String>,
    ) -> Result<Vec<u8>, Error> {
        let root = self.identity.ensure_public_key(IdentityPurpose::Root)?;
        Ok(crate::ContactCard::new(&root, name, relay_urls)?.encode())
    }

    pub fn store(&self) -> &S {
        &self.store
    }

    pub(super) fn stage_apply_inbound(
        &self,
        command_id: &str,
        inbound: &proto::ApplyInbound,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        match proto::OutboundKind::try_from(inbound.kind).map_err(|_| Error::MalformedBundle)? {
            proto::OutboundKind::Pairwise => {
                let envelope_hash = Sha256::digest(&inbound.payload).to_vec();
                if candidate
                    .consumed_pairwise_envelope_hashes
                    .contains(&envelope_hash)
                {
                    return Ok(());
                }
                let mut opened = Vec::new();
                let applied = self.stage_apply_pairwise(inbound, candidate, &mut opened)?;
                output.outbound.extend(
                    opened
                        .into_iter()
                        .map(|inner| crate::client::OutboundItem { inner }),
                );
                let applied = match applied {
                    AppliedPairwise::Payload(applied) => applied,
                    AppliedPairwise::ChatState => {
                        remember_pairwise_envelope(candidate, envelope_hash);
                        return Ok(());
                    }
                    AppliedPairwise::Blocked => return Ok(()),
                };
                let contact = candidate.pairwise_contacts[applied.contact].clone();
                let suppress_direct_event = applied.suppress_direct_event;
                let sender_contact_card = applied.payload.sender_contact_card;
                match applied.payload.body.ok_or(Error::MalformedBundle)? {
                    proto::pairwise_payload::Body::DirectApplication(application) => {
                        crate::wire::validate_direct_application(&application)?;
                        if !suppress_direct_event {
                            if let Some(proto::direct_application::Body::Acknowledgement(ack)) =
                                &application.body
                            {
                                candidate.pending_outbound.retain(|item| {
                                    item.item_id != ack.message_id
                                        || item.kind != proto::OutboundKind::Pairwise as i32
                                        || item.destination != contact.mailbox_address
                                });
                            }
                            let event_id = direct_application_event_id(
                                &contact.member_id,
                                &application.application_id,
                            );
                            output.events.push(crate::client::AppEvent {
                                inner: proto::AppEvent {
                                    version: PROTOCOL_VERSION,
                                    event_id,
                                    body: Some(proto::app_event::Body::DirectApplicationReceived(
                                        proto::DirectApplicationReceived {
                                            sender_identity: contact.identity,
                                            application: Some(application),
                                            sender_contact_card,
                                            sender_member_id: contact.member_id,
                                        },
                                    )),
                                },
                            });
                        }
                    }
                    proto::pairwise_payload::Body::GroupControl(control) => {
                        let inner = proto::ApplyInbound {
                            kind: i32::try_from(control.content_kind)
                                .map_err(|_| Error::MalformedBundle)?,
                            payload: control.payload,
                            request_id: inbound.request_id.clone(),
                            now_ms: inbound.now_ms,
                        };
                        match proto::OutboundKind::try_from(inner.kind)
                            .map_err(|_| Error::MalformedBundle)?
                        {
                            proto::OutboundKind::GroupJoinRequest => self
                                .stage_apply_group_join_request(
                                    command_id,
                                    &contact.identity,
                                    &inner,
                                    candidate,
                                    output,
                                ),
                            proto::OutboundKind::GroupJoinMaterial => self
                                .stage_apply_group_join_material(
                                    command_id, &inner, candidate, output,
                                ),
                            proto::OutboundKind::GroupWelcome => {
                                super::group_welcome::stage_fetch_welcome(
                                    command_id,
                                    &inner.payload,
                                    None,
                                    candidate,
                                    output,
                                )
                            }
                            proto::OutboundKind::GroupLeaveProposal => self
                                .stage_apply_group_leave_proposal(
                                    command_id, &inner, candidate, output,
                                ),
                            _ => Err(Error::MalformedBundle),
                        }?;
                    }
                }
                remember_pairwise_envelope(candidate, envelope_hash);
                Ok(())
            }
            proto::OutboundKind::GroupJoinRequest
            | proto::OutboundKind::GroupJoinMaterial
            | proto::OutboundKind::GroupLeaveProposal => Err(Error::InvalidSignature),
            proto::OutboundKind::GroupWelcome => {
                self.stage_apply_group_welcome(command_id, inbound, candidate, output)
            }
            proto::OutboundKind::GroupMessage => {
                self.stage_apply_group_message(command_id, inbound, candidate, output)
            }
            proto::OutboundKind::GroupCoordinator => {
                self.stage_apply_group_coordinator(command_id, inbound, candidate, output)
            }
            _ => Err(Error::MalformedBundle),
        }
    }

    /// Advances an authenticated coordinator receipt even when its opaque
    /// candidate is invalid. Coordinator sequence numbers are a shared ordered
    /// stream: rejecting an entry without durably consuming its receipt would
    /// make every later valid entry fail with a missing predecessor.
    pub(super) fn stage_consume_rejected_group_coordinator(
        &self,
        command_id: &str,
        inbound: &proto::ApplyInbound,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<bool, Error> {
        let (receipt, opaque_candidate) =
            crate::group::CoordinatorReceipt::decode_candidate(&inbound.payload)
                .map_err(|_| Error::InvalidSignature)?;
        let Some(index) = candidate.groups.iter().position(|stored| {
            PigeonGroupPolicy::decode(&stored.policy)
                .is_ok_and(|policy| policy.coordination_id() == receipt.coordination_id)
        }) else {
            return Ok(false);
        };
        let stored = &candidate.groups[index];
        let policy = PigeonGroupPolicy::decode(&stored.policy)?;
        let mut chain = crate::group::CoordinatorChain::decode(
            &stored.coordinator_chain,
            policy.coordination_id(),
            policy.coordinator_public_key(),
        )
        .map_err(|_| Error::InvalidSignature)?;
        let group_id = stored.group_id.clone();
        let epoch = stored.epoch;
        match chain.accept(&receipt, &opaque_candidate) {
            Ok(_) => {
                candidate.groups[index].coordinator_chain = chain.encode();
                output.events.push(crate::client::AppEvent {
                    inner: proto::AppEvent {
                        version: PROTOCOL_VERSION,
                        event_id: format!("{command_id}:rejected-coordinator-entry"),
                        body: Some(proto::app_event::Body::GroupSecurityWarning(
                            proto::GroupSecurityWarning {
                                group_id,
                                code: GROUP_SECURITY_REJECTED_COORDINATOR_ENTRY_CODE,
                                evidence_id: receipt.receipt_hash().to_vec(),
                                epoch,
                            },
                        )),
                    },
                });
                Ok(true)
            }
            Err(_) => Ok(false),
        }
    }
}

/// The capability a group connection must keep authenticating with while a
/// relay-control replacement is still in flight. The snapshot and the relay
/// challenge signer must agree on it, or authentication fails until the
/// replacement lands.
pub(super) fn pending_active_capability_id(
    state: &proto::ClientCheckpoint,
    group_id: crate::GroupId,
) -> Option<&[u8]> {
    state
        .deferred_events
        .iter()
        .find(|deferred| {
            deferred.group_id.as_slice() == group_id.as_bytes()
                && !deferred.active_capability_id.is_empty()
        })
        .map(|deferred| deferred.active_capability_id.as_slice())
}

pub(super) fn is_rejected_sequenced_input(error: &Error) -> bool {
    matches!(
        error,
        Error::InvalidKey
            | Error::InvalidSignature
            | Error::MalformedBundle
            | Error::Serialization
            | Error::ResourceLimit(_)
            | Error::UnsupportedVersion { .. }
            | Error::GroupPolicy(_)
            | Error::Mls(_)
            | Error::Decryption
    )
}

pub(super) fn is_rejected_invite_envelope(error: &Error) -> bool {
    matches!(
        error,
        Error::InvalidKey
            | Error::InvalidSignature
            | Error::MalformedBundle
            | Error::Serialization
            | Error::ResourceLimit(_)
            | Error::UnsupportedVersion { .. }
            | Error::Decryption
    )
}

fn remember_pairwise_envelope(candidate: &mut proto::ClientCheckpoint, envelope_hash: Vec<u8>) {
    if candidate.consumed_pairwise_envelope_hashes.len() >= crate::MAX_PENDING_OUTBOUND_ENTRIES {
        candidate.consumed_pairwise_envelope_hashes.remove(0);
    }
    candidate
        .consumed_pairwise_envelope_hashes
        .push(envelope_hash);
}

fn direct_application_event_id(sender_member_id: &[u8], application_id: &str) -> String {
    let mut digest = Sha256::new();
    digest.update(b"pigeon.direct-application.event.v2\0");
    digest.update(sender_member_id);
    digest.update(application_id.as_bytes());
    format!("direct-application:{:x}", digest.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_capability_skips_authorization_waits_for_the_same_group() {
        let group_id = crate::GroupId::from_bytes([7; 32]);
        let state = proto::ClientCheckpoint {
            deferred_events: vec![
                proto::DeferredAppEvent {
                    group_id: group_id.as_bytes().to_vec(),
                    release_capability_id: vec![1; 32],
                    ..Default::default()
                },
                proto::DeferredAppEvent {
                    group_id: group_id.as_bytes().to_vec(),
                    outbound_item_id: "relay-control".into(),
                    active_capability_id: vec![2; 32],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };

        assert_eq!(
            pending_active_capability_id(&state, group_id),
            Some([2; 32].as_slice())
        );
        assert_eq!(
            pending_active_capability_id(&state, crate::GroupId::from_bytes([8; 32])),
            None
        );
    }
}
