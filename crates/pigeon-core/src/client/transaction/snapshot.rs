use std::sync::PoisonError;

use prost::Message;
use sha2::{Digest, Sha256};

use super::group_devices::forget_former_mailboxes;
use super::group_policy::GROUP_SECURITY_COORDINATOR_FORK_CODE;
use super::pairwise::{Admission, AppliedPairwise, hold_payload, remember_pairwise_digest};
use super::persons::{Notices, person_of};
use super::{
    GROUP_SECURITY_MISSING_CHANGES_CODE, GROUP_SECURITY_REJECTED_COORDINATOR_ENTRY_CODE,
    PigeonClient,
};
use crate::Error;
use crate::client::{ClientOutput, ClientSnapshot};
use crate::group::{CoordinatorChainError, PigeonGroupPolicy, relay_capability_id};
use crate::identity::{IdentityPurpose, SecureIdentity};
use crate::storage::{NextCheckpoint, SealedCheckpoint, StateStore};
use crate::wire::{PROTOCOL_VERSION, proto};

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    pub fn checkpoint_generation(&self) -> u64 {
        self.state.generation
    }

    /// The whole client state as one object, for a host that moves it to
    /// another store. It opens every chat, and the store must seal it.
    pub fn whole_checkpoint(&self) -> Result<SealedCheckpoint, Error> {
        Ok(NextCheckpoint::new(&self.state, &self.state).whole()?)
    }

    /// Returns the durable application projection without mutating or replacing
    /// the checkpoint. Hosts use this to rebuild UI state after a crash or
    /// relaunch; the core checkpoint remains the sole group-state authority.
    pub fn snapshot(&self) -> Result<ClientSnapshot, Error> {
        let mut cached = self.snapshot.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(snapshot) = cached
            .as_ref()
            .filter(|snapshot| snapshot.inner.checkpoint_generation == self.state.generation)
        {
            return Ok(snapshot.clone());
        }
        let snapshot = self.project_snapshot()?;
        *cached = Some(snapshot.clone());
        Ok(snapshot)
    }

    /// For a change that no checkpoint holds.
    pub(super) fn forget_snapshot(&mut self) {
        let cached = self.snapshot.get_mut();
        *cached.unwrap_or_else(PoisonError::into_inner) = None;
    }

    fn project_snapshot(&self) -> Result<ClientSnapshot, Error> {
        let local_identity = self
            .identity
            .ensure_public_key(crate::IdentityPurpose::Root)?;
        let policies = self.verified_policies.resolve(
            self.state
                .groups
                .iter()
                .map(|stored| stored.policy.as_slice()),
            PigeonGroupPolicy::decode,
        )?;
        let groups = self
            .state
            .groups
            .iter()
            .zip(policies)
            .map(|(stored, policy)| {
                let chain = crate::group::CoordinatorChain::decode(
                    &stored.coordinator_chain,
                    policy.coordination_id(),
                    policy.coordinator_public_key(),
                )
                .map_err(|_| Error::InvalidSignature)?;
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
                    coordinator_sequence: chain.last_sequence(),
                    changes_missing: chain.is_start_missing(),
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
                    persons: self.group_persons_snapshot(stored, &policy)?,
                    held_commit: stored.held_commit.clone(),
                    former_mailboxes: stored.former_mailboxes.clone(),
                    upgrade: Some(self.group_upgrade_state(stored, &policy)?),
                })
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let pairwise_contacts = self
            .state
            .pairwise_contacts
            .iter()
            .map(|contact| {
                Ok(proto::PairwiseContactState {
                    identity: contact.identity.clone(),
                    relationship: contact.relationship,
                    introduction_received: contact.introduction_received,
                    introduction_sent: contact.introduction_sent,
                    member_id: contact.member_id.clone(),
                    established: !contact.group_id.is_empty(),
                    mailbox_address: contact.mailbox_address.clone(),
                    person_id: person_of(contact)?
                        .filter(|_| contact.joined || !contact.opened_for.is_empty())
                        .map_or_else(Vec::new, |person| person.to_vec()),
                    waiting: contact.queued.len() as u32,
                    missed_messages: contact.missed_messages,
                })
            })
            .collect::<Result<_, Error>>()?;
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
        forget_former_mailboxes(candidate, inbound.now_ms);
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
                let mut events = Vec::new();
                let mut notices = Notices {
                    command_id,
                    events: &mut events,
                };
                let applied =
                    self.stage_apply_pairwise(inbound, candidate, &mut opened, &mut notices)?;
                output.events.append(&mut events);
                output.outbound.extend(
                    opened
                        .into_iter()
                        .map(|inner| crate::client::OutboundItem { inner }),
                );
                let applied = match applied {
                    AppliedPairwise::Payload(applied) => *applied,
                    AppliedPairwise::ChatState => {
                        remember_pairwise_digest(candidate, envelope_hash);
                        return Ok(());
                    }
                    AppliedPairwise::Blocked => return Ok(()),
                };
                match applied.admission {
                    Admission::Deliver => self.stage_receive_payload(
                        command_id,
                        applied.contact,
                        applied.payload,
                        &envelope_hash,
                        candidate,
                        output,
                    )?,
                    Admission::Hold => hold_payload(candidate, applied.contact, &applied.payload)?,
                    Admission::Drop => {}
                }
                remember_pairwise_digest(candidate, envelope_hash);
                Ok(())
            }
            proto::OutboundKind::GroupJoinRequest | proto::OutboundKind::GroupJoinMaterial => {
                Err(Error::InvalidSignature)
            }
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
    ///
    /// A member who has read nothing since they joined gets one warning when an
    /// entry does not follow the change they joined at; the chain stays there.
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
        let is_own = is_own_submission(candidate, &opaque_candidate);
        let (event, code) = match chain.accept(&receipt, &opaque_candidate) {
            Ok(_) => {
                candidate.groups[index].held_commit = None;
                (
                    "rejected-coordinator-entry",
                    GROUP_SECURITY_REJECTED_COORDINATOR_ENTRY_CODE,
                )
            }
            Err(CoordinatorChainError::MissingReceipt) if !is_own && chain.miss_start() => {
                ("missing-changes", GROUP_SECURITY_MISSING_CHANGES_CODE)
            }
            Err(CoordinatorChainError::Diverged) if chain.miss_start() => {
                ("diverged-order", GROUP_SECURITY_COORDINATOR_FORK_CODE)
            }
            Err(_) => return Ok(false),
        };
        candidate.groups[index].coordinator_chain = chain.encode();
        output.events.push(crate::client::AppEvent {
            inner: proto::AppEvent {
                version: PROTOCOL_VERSION,
                event_id: format!("{command_id}:{event}"),
                body: Some(proto::app_event::Body::GroupSecurityWarning(
                    proto::GroupSecurityWarning {
                        group_id,
                        code,
                        evidence_id: receipt.receipt_hash().to_vec(),
                        epoch,
                    },
                )),
            },
        });
        Ok(true)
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

/// Whether an entry of a group's ordered log or coordinator stream is passed
/// over for good. Every later entry waits behind it, so only a failure of this
/// device holds the stream: one that a member could cause, or that another
/// attempt cannot fix, does not. A leave proposal that finds this admin's
/// group busy is passed over too, since its sender proposes it again at the
/// next epoch.
pub(super) fn is_rejected_sequenced_input(error: &Error) -> bool {
    !error.may_clear() || matches!(error, Error::Serialization | Error::GroupBusy(_))
}

/// Whether this client submitted `opaque_candidate`. The relay answers a
/// submission with its place, which another admin's change may come before.
fn is_own_submission(candidate: &proto::ClientCheckpoint, opaque_candidate: &[u8]) -> bool {
    candidate
        .pending_outbound
        .iter()
        .filter(|item| item.kind == proto::OutboundKind::GroupCoordinator as i32)
        .filter_map(|item| proto::GroupCoordinatorSubmission::decode(item.payload.as_slice()).ok())
        .any(|submission| submission.candidate == opaque_candidate)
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
