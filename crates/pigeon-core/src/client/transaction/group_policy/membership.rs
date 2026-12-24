use prost::Message;

use super::GROUP_SECURITY_COORDINATOR_FORK_CODE;
use super::events::event_kind;
use crate::Error;
use crate::client::transaction::PigeonClient;
use crate::client::transaction::checkpoint::{
    consume_key_packages, find_open_group, find_stored_group, open_mls, save_mls, stored_chain,
};
use crate::client::transaction::group_invitation::{
    invitee_not_added_event, remove_pending_invitee,
};
use crate::client::transaction::group_invite::end_joined_requests;
use crate::client::transaction::pairwise::is_contact;
use crate::client::{AppEvent, ClientOutput, OutboundItem};
use crate::directory::{DirectoryError, PersonId};
use crate::group::{
    AdmittedMaterial, ChangeEvidence, CoordinatorReceipt, GroupAction, GroupEngine,
    GroupMutationCandidate, PendingMutation, PigeonGroupPolicy,
};
use crate::identity::{
    GroupJoinMaterial, GroupJoinRequest, IdentityPurpose, SecureIdentity, SigningPublicKey,
};
use crate::storage::{MlsScope, StateStore, TransactionalOpenMlsStorage};
use crate::wire::{MAX_GROUP_MEMBERS, PROTOCOL_VERSION, proto};

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    pub(in crate::client::transaction) fn stage_apply_group_addition_material(
        &self,
        command_id: &str,
        material: &GroupJoinMaterial,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<bool, Error> {
        let Some(addition_index) = candidate
            .pending_group_additions
            .iter()
            .position(|addition| {
                addition.group_id.as_slice() == material.member_keys().group_id().as_bytes()
                    && addition.member_identity.as_slice() == material.member_identity()
            })
        else {
            return Ok(false);
        };
        let addition = candidate.pending_group_additions[addition_index].clone();
        let stored = find_stored_group(candidate, &addition.group_id)?;
        let policy = PigeonGroupPolicy::decode(&stored.policy)?;
        let actor = self.identity.ensure_public_key(IdentityPurpose::Root)?;
        material.verify_for_requester(
            actor,
            policy.founder(),
            policy.group_id(),
            policy.coordination_id(),
        )?;
        if material.member_identity().as_slice() != addition.member_identity {
            return Err(Error::InvalidSignature);
        }
        candidate.pending_group_additions.remove(addition_index);
        if let Some(person) = person_here(&policy, material)? {
            if !self.keep_material(&policy, &person, actor, material, candidate)? {
                output.events.push(invitee_not_added_event(
                    format!("{command_id}:invitee-not-added"),
                    &stored,
                    addition.member_identity,
                    &DirectoryError::NoList.into(),
                ));
            }
            return Ok(true);
        }
        if candidate
            .pending_group_mutations
            .iter()
            .any(|pending| pending.group_id == addition.group_id)
        {
            queue_invitee(candidate, addition, material)?;
            return Ok(true);
        }
        let staged =
            self.build_group_addition(&stored, policy, candidate, vec![material.clone()])?;
        self.stage_group_addition(command_id, &stored, staged, candidate, output)?;
        Ok(true)
    }

    /// Builds the commit that adds every member in `materials` from the
    /// checkpoint's MLS state, without changing the checkpoint.
    pub(in crate::client::transaction) fn build_group_addition(
        &self,
        stored: &proto::StoredGroup,
        policy: PigeonGroupPolicy,
        candidate: &proto::ClientCheckpoint,
        materials: Vec<GroupJoinMaterial>,
    ) -> Result<StagedAddition, Error> {
        let mut mls_storage = open_mls(candidate, MlsScope::group(&stored.group_id))?;
        let is_of_persons = policy.persons().is_some();
        let mut engine = GroupEngine::restore(&mls_storage, policy, stored.epoch)?;
        let read = stored_chain(stored, engine.policy())?.place();
        let destinations = materials
            .iter()
            .map(|material| material.member_identity().to_vec())
            .collect();
        let package_hashes = materials
            .iter()
            .map(GroupJoinMaterial::package_hash)
            .collect();
        let (pending, evidence) = if is_of_persons {
            let evidence = self.evidence_for(candidate, engine.policy().directory(), &materials)?;
            let requester = self.identity.ensure_public_key(IdentityPurpose::Root)?;
            let admitted = materials
                .into_iter()
                .map(|material| AdmittedMaterial {
                    requester,
                    material,
                })
                .collect();
            let devices = evidence.devices.clone();
            let pending = engine.stage_add_persons(
                &self.identity,
                &mut mls_storage,
                admitted,
                devices,
                read,
            )?;
            (pending, evidence)
        } else {
            let pending =
                engine.stage_add_members(&self.identity, &mut mls_storage, materials, read)?;
            (pending, ChangeEvidence::default())
        };
        Ok(StagedAddition {
            mls_storage,
            pending,
            destinations,
            package_hashes,
            evidence,
        })
    }

    /// Records a built change of who is in the group and submits its commit to
    /// the coordinator. A Welcome is kept until the commit is canonical.
    pub(in crate::client::transaction) fn stage_group_addition(
        &self,
        command_id: &str,
        stored: &proto::StoredGroup,
        staged: StagedAddition,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let StagedAddition {
            mls_storage,
            pending,
            destinations,
            package_hashes,
            evidence,
        } = staged;
        let welcome = match pending.welcome() {
            Some(welcome) => welcome.to_vec(),
            None if destinations.is_empty() => Vec::new(),
            None => return Err(Error::Serialization),
        };
        save_mls(candidate, &mls_storage)?;
        consume_key_packages(candidate, package_hashes);
        let coordinator_candidate =
            GroupMutationCandidate::with_evidence(pending.commit().to_vec(), &evidence)?.encode();
        candidate
            .pending_group_mutations
            .push(pending_group_mutation(
                stored.group_id.clone(),
                stored.epoch,
                &pending,
                welcome,
                destinations,
                coordinator_candidate.clone(),
            ));
        let policy = PigeonGroupPolicy::decode(&stored.policy)?;
        if self.stage_register_move(command_id, &policy, &pending, stored, candidate, output)? {
            return Ok(());
        }
        output.outbound.push(coordinator_submission(
            command_id,
            stored,
            policy.coordination_id(),
            coordinator_candidate,
        ));
        Ok(())
    }

    pub(super) fn stage_invite_group_member(
        &self,
        command_id: &str,
        change: &proto::ChangeGroupPolicy,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        if candidate
            .pending_group_mutations
            .iter()
            .any(|pending| pending.group_id == change.group_id)
        {
            return Err(Error::GroupBusy("group mutation"));
        }
        let stored = find_open_group(candidate, &change.group_id)?;
        let policy = PigeonGroupPolicy::decode(&stored.policy)?;
        let actor = self.identity.ensure_public_key(IdentityPurpose::Root)?;
        let subject = SigningPublicKey::from_bytes(&change.subject_identity)?;
        policy.can_invite(actor, subject)?;
        if !is_contact(candidate, subject) {
            return Err(Error::InvalidKey);
        }
        let request = GroupJoinRequest::create_for_owner(
            &self.identity,
            policy.founder(),
            policy.group_id(),
            policy.coordination_id(),
            policy.relay_url(),
        )?
        .in_directory(policy.directory());
        end_joined_requests(candidate, policy.group_id(), subject)?;
        let request_id = format!("{command_id}:join");
        await_addition(
            candidate,
            proto::PendingGroupAddition {
                request_id: request_id.clone(),
                group_id: change.group_id.clone(),
                member_identity: subject.to_vec(),
            },
        );
        output.outbound.push(OutboundItem {
            inner: proto::OutboundItem {
                item_id: request_id,
                kind: proto::OutboundKind::GroupJoinRequest as i32,
                relay_url: stored.relay_url,
                destination: subject.to_vec(),
                payload: request.encode(),
                ..Default::default()
            },
        });
        Ok(())
    }
}

/// Waits for one member's join material. Inviting the same member again
/// replaces the earlier wait, whose request may have been lost.
pub(in crate::client::transaction) fn await_addition(
    candidate: &mut proto::ClientCheckpoint,
    addition: proto::PendingGroupAddition,
) {
    candidate.pending_group_additions.retain(|waiting| {
        waiting.group_id != addition.group_id || waiting.member_identity != addition.member_identity
    });
    candidate.pending_group_additions.push(addition);
}

/// Adds an invitee whose material arrived during another change to the
/// invitees the core adds once the group is free.
fn queue_invitee(
    candidate: &mut proto::ClientCheckpoint,
    addition: proto::PendingGroupAddition,
    material: &GroupJoinMaterial,
) -> Result<(), Error> {
    let invitee = proto::PendingGroupInvitee {
        identity: addition.member_identity,
        join_material: material.encode(),
    };
    let Some(invitation) = candidate
        .pending_group_invitations
        .iter_mut()
        .find(|invitation| invitation.group_id == addition.group_id)
    else {
        candidate
            .pending_group_invitations
            .push(proto::PendingGroupInvitation {
                group_id: addition.group_id,
                invitees: vec![invitee],
                ..Default::default()
            });
        return Ok(());
    };
    invitation
        .invitees
        .retain(|waiting| waiting.identity != invitee.identity);
    if invitation.invitees.len() + invitation.in_flight.len() + 1 >= MAX_GROUP_MEMBERS {
        return Err(Error::ResourceLimit("pending group invitees"));
    }
    invitation.invitees.push(invitee);
    Ok(())
}

/// Cancels the additions of `member` that have no commit yet, in `group_id` or
/// in every group. Returns whether there was one.
pub(in crate::client::transaction) fn cancel_invitations(
    candidate: &mut proto::ClientCheckpoint,
    group_id: Option<&[u8]>,
    member: &[u8],
) -> bool {
    let (cancelled, kept) = std::mem::take(&mut candidate.pending_group_additions)
        .into_iter()
        .partition::<Vec<_>, _>(|addition| {
            addition.member_identity == member
                && group_id.is_none_or(|group_id| addition.group_id == group_id)
        });
    candidate.pending_group_additions = kept;
    candidate.pending_outbound.retain(|item| {
        !cancelled
            .iter()
            .any(|addition| addition.request_id == item.item_id)
    });
    let groups: Vec<_> = candidate
        .pending_group_invitations
        .iter()
        .map(|invitation| invitation.group_id.clone())
        .filter(|invited| group_id.is_none_or(|group_id| invited == group_id))
        .collect();
    let mut removed = !cancelled.is_empty();
    for group in groups {
        removed |= remove_pending_invitee(candidate, &group, member);
    }
    removed
}

pub(super) fn coordinator_fork_event(
    command_id: &str,
    stored: &proto::StoredGroup,
    receipt: &CoordinatorReceipt,
) -> AppEvent {
    AppEvent {
        inner: proto::AppEvent {
            version: PROTOCOL_VERSION,
            event_id: format!("{command_id}:coordinator-fork"),
            body: Some(proto::app_event::Body::GroupSecurityWarning(
                proto::GroupSecurityWarning {
                    group_id: stored.group_id.clone(),
                    code: GROUP_SECURITY_COORDINATOR_FORK_CODE,
                    evidence_id: receipt.receipt_hash().to_vec(),
                    epoch: stored.epoch,
                },
            )),
        },
    }
}

pub(super) fn pending_group_mutation(
    group_id: Vec<u8>,
    base_epoch: u64,
    pending: &PendingMutation,
    welcome: Vec<u8>,
    welcome_destinations: Vec<Vec<u8>>,
    coordinator_candidate: Vec<u8>,
) -> proto::PendingGroupMutation {
    proto::PendingGroupMutation {
        group_id,
        base_epoch,
        commit: pending.commit().to_vec(),
        next_policy: pending.next_policy().encode(),
        event_kind: event_kind(pending.event().kind) as i32,
        actor_identity: pending.event().actor.to_vec(),
        subject_identities: pending
            .event()
            .subjects
            .iter()
            .map(|subject| subject.to_vec())
            .collect(),
        welcome,
        welcome_destinations,
        coordinator_candidate,
        removed_identities: pending
            .event()
            .removed
            .iter()
            .map(|removed| removed.to_vec())
            .collect(),
        person_id: pending
            .event()
            .person
            .map_or_else(Vec::new, |person| person.to_bytes()),
        registration_item_id: String::new(),
    }
}

pub(in crate::client::transaction) fn coordinator_submission(
    command_id: &str,
    stored: &proto::StoredGroup,
    coordination_id: [u8; 32],
    candidate: Vec<u8>,
) -> OutboundItem {
    OutboundItem {
        inner: proto::OutboundItem {
            item_id: format!("{command_id}:coordinate"),
            kind: proto::OutboundKind::GroupCoordinator as i32,
            relay_url: stored.relay_url.clone(),
            destination: coordination_id.to_vec(),
            payload: proto::GroupCoordinatorSubmission {
                version: PROTOCOL_VERSION,
                claimed_base_epoch: stored.epoch,
                candidate,
            }
            .encode_to_vec(),
            ..Default::default()
        },
    }
}

pub(super) fn action_from_change(
    change: &proto::ChangeGroupPolicy,
    actor: SigningPublicKey,
) -> Result<GroupAction, Error> {
    let kind =
        proto::GroupPolicyChangeKind::try_from(change.kind).map_err(|_| Error::MalformedBundle)?;
    let subject = || SigningPublicKey::from_bytes(&change.subject_identity);
    match kind {
        proto::GroupPolicyChangeKind::MemberRemoved => Ok(GroupAction::Remove {
            actor,
            subject: subject()?,
        }),
        proto::GroupPolicyChangeKind::AdminPromoted => Ok(GroupAction::Promote {
            actor,
            subject: subject()?,
        }),
        proto::GroupPolicyChangeKind::AdminDemoted => Ok(GroupAction::Demote {
            actor,
            subject: subject()?,
        }),
        proto::GroupPolicyChangeKind::NameChanged => Ok(GroupAction::Rename {
            actor,
            name: change.string_value.clone(),
        }),
        proto::GroupPolicyChangeKind::RelayChanged => Ok(GroupAction::SetRelay {
            actor,
            relay_url: change.string_value.clone(),
        }),
        proto::GroupPolicyChangeKind::Dissolved => Ok(GroupAction::Dissolve { actor }),
        _ => Err(Error::MalformedBundle),
    }
}

/// The person in the group whose device `material` joins, if there is one.
pub(in crate::client::transaction) fn person_here(
    policy: &PigeonGroupPolicy,
    material: &GroupJoinMaterial,
) -> Result<Option<PersonId>, Error> {
    let Some(persons) = policy.persons() else {
        return Ok(None);
    };
    let claimed = material.support()?.person().map(PersonId::Account);
    let said = material.linked_devices()?.map(|said| said.word());
    Ok(claimed.filter(|id| {
        let stands_alone = said
            .as_ref()
            .is_some_and(|said| said.person_id() == *id && persons.has_person_of(said));
        persons.get(id).is_some() || stands_alone
    }))
}

/// A commit that adds or removes members, built but not yet recorded in the checkpoint.
pub(in crate::client::transaction) struct StagedAddition {
    pub(in crate::client::transaction) mls_storage: TransactionalOpenMlsStorage,
    pub(in crate::client::transaction) pending: PendingMutation,
    /// The members its Welcome is for.
    pub(in crate::client::transaction) destinations: Vec<Vec<u8>>,
    pub(in crate::client::transaction) package_hashes: Vec<[u8; 32]>,
    pub(in crate::client::transaction) evidence: ChangeEvidence,
}
