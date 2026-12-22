use prost::Message;

use super::PigeonClient;
use super::checkpoint::consume_key_packages;
use super::checkpoint::stored_group;
use super::group_invitation::{BatchCost, COORDINATOR_ITEM_FRAMING_BYTES, stage_largest_batch};
use super::group_welcome::{keep_group_welcome, take_fetched_welcome};
use super::limits::available_effect_bytes;
use super::pairwise::{is_blocked, is_contact};

use crate::Error;
use crate::client::{AppEvent, ClientOutput, OutboundItem};
use crate::group::{
    CoordinatorBinding, GroupCreationConfig, GroupEngine, GroupId, GroupMutationCandidate,
    GroupRelayRegistration, PigeonGroupPolicy,
};
use crate::identity::{
    GroupJoinMaterial, GroupJoinRequest, IdentityPurpose, SecureIdentity, SigningPublicKey,
};
use crate::storage::{StateStore, TransactionalOpenMlsStorage};
use crate::wire::{PROTOCOL_VERSION, proto};

const JOIN_MATERIAL_ID_SUFFIX: &str = ":material";
/// Join materials that may wait for one contact's relay, about 20 KB each.
const MAX_UNDELIVERED_JOIN_MATERIALS: usize = 32;

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    pub(super) fn stage_create_group(
        &self,
        command_id: &str,
        create: &proto::CreateGroup,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let owner = self.identity.ensure_public_key(IdentityPurpose::Root)?;
        let mut group_id = [0_u8; 32];
        let mut coordination_id = [0_u8; 32];
        getrandom::getrandom(&mut group_id).map_err(|_| Error::Entropy)?;
        getrandom::getrandom(&mut coordination_id).map_err(|_| Error::Entropy)?;
        let group_id = GroupId::from_bytes(group_id);
        let members = create
            .member_identities
            .iter()
            .map(|identity| SigningPublicKey::from_bytes(identity))
            .collect::<Result<Vec<_>, _>>()?;
        if !members.iter().all(|member| is_contact(candidate, *member)) {
            return Err(Error::InvalidKey);
        }
        PigeonGroupPolicy::validate_draft(owner, members, &create.name, &create.relay_url)?;
        let request = GroupJoinRequest::create(
            &self.identity,
            group_id,
            coordination_id,
            create.relay_url.clone(),
        )?;
        let request_payload = request.encode();
        let request_ids: Vec<_> = (0..create.member_identities.len())
            .map(|index| format!("{command_id}:join:{index}"))
            .collect();
        candidate
            .pending_group_creations
            .push(proto::PendingGroupCreation {
                command_id: command_id.to_owned(),
                name: create.name.clone(),
                member_identities: create.member_identities.clone(),
                relay_url: create.relay_url.clone(),
                mesh_enabled: create.mesh_enabled,
                join_materials: vec![Vec::new(); create.member_identities.len()],
                join_request_ids: request_ids.clone(),
                coordinator_public_key: create.coordinator_public_key.clone(),
                group_id: group_id.as_bytes().to_vec(),
                coordination_id: coordination_id.to_vec(),
            });
        if create.member_identities.is_empty() {
            let draft = candidate
                .pending_group_creations
                .pop()
                .ok_or(Error::Serialization)?;
            return self.finish_group_creation(command_id, draft, candidate, output);
        }
        output.outbound.extend(
            create
                .member_identities
                .iter()
                .enumerate()
                .zip(request_ids)
                .map(|((_, member), request_id)| OutboundItem {
                    inner: proto::OutboundItem {
                        item_id: request_id,
                        kind: proto::OutboundKind::GroupJoinRequest as i32,
                        relay_url: create.relay_url.clone(),
                        destination: member.clone(),
                        payload: request_payload.clone(),
                        local_only: false,
                        ..Default::default()
                    },
                }),
        );
        Ok(())
    }

    /// Issues join material for a request the contact `sender` signed itself.
    /// A forwarded request names someone else, who has no chat to receive
    /// the material. A contact who asks again while many answers to them are
    /// undelivered gets no more, so their relay cannot hold up everyone else's.
    pub(super) fn stage_apply_group_join_request(
        &self,
        command_id: &str,
        sender: &proto::StoredPairwiseContact,
        inbound: &proto::ApplyInbound,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let request = GroupJoinRequest::decode(&inbound.payload)?;
        if request.requester_identity().as_slice() != sender.identity {
            return Err(Error::InvalidSignature);
        }
        let undelivered = candidate
            .pending_outbound
            .iter()
            .filter(|item| {
                item.kind == proto::OutboundKind::Pairwise as i32
                    && item.destination == sender.mailbox_address
                    && item.item_id.ends_with(JOIN_MATERIAL_ID_SUFFIX)
            })
            .count();
        if undelivered >= MAX_UNDELIVERED_JOIN_MATERIALS {
            return Err(Error::ResourceLimit("undelivered group join materials"));
        }
        let mut mls_storage = if candidate.openmls_checkpoint.is_empty() {
            TransactionalOpenMlsStorage::new()
        } else {
            TransactionalOpenMlsStorage::from_checkpoint(&candidate.openmls_checkpoint)?
        };
        let material = GroupJoinMaterial::issue_for(
            &self.identity,
            request.requester_identity(),
            request.owner_identity(),
            request.group_id(),
            request.coordination_id(),
            &mut mls_storage,
        )?;
        candidate.openmls_checkpoint = mls_storage.export_checkpoint()?;
        output.outbound.push(OutboundItem {
            inner: proto::OutboundItem {
                item_id: format!("{command_id}{JOIN_MATERIAL_ID_SUFFIX}"),
                kind: proto::OutboundKind::GroupJoinMaterial as i32,
                relay_url: request.relay_url().to_owned(),
                destination: request.requester_identity().to_vec(),
                payload: material.encode(),
                local_only: false,
                ..Default::default()
            },
        });
        Ok(())
    }

    pub(super) fn stage_apply_group_join_material(
        &self,
        command_id: &str,
        inbound: &proto::ApplyInbound,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let owner = self.identity.ensure_public_key(IdentityPurpose::Root)?;
        let material = GroupJoinMaterial::decode(&inbound.payload)?;
        let canonical_material = material.encode();
        if candidate
            .consumed_key_package_hashes
            .iter()
            .any(|hash| hash.as_slice() == material.package_hash())
            || candidate
                .pending_group_creations
                .iter()
                .flat_map(|draft| &draft.join_materials)
                .any(|stored| stored == &canonical_material)
        {
            return Err(Error::InvalidSignature);
        }
        if self.stage_apply_group_addition_material(
            command_id, inbound, &material, candidate, output,
        )? {
            return Ok(());
        }
        let draft_index = candidate
            .pending_group_creations
            .iter()
            .position(|draft| {
                draft.group_id.as_slice() == material.member_keys().group_id().as_bytes()
            })
            .ok_or(Error::InvalidKey)?;
        let draft = &mut candidate.pending_group_creations[draft_index];
        let material_index = draft
            .member_identities
            .iter()
            .position(|member| member.as_slice() == material.member_identity())
            .ok_or(Error::InvalidKey)?;
        let group_id = GroupId::from_bytes(
            draft
                .group_id
                .as_slice()
                .try_into()
                .map_err(|_| Error::InvalidKey)?,
        );
        let coordination_id = draft
            .coordination_id
            .as_slice()
            .try_into()
            .map_err(|_| Error::InvalidKey)?;
        material.verify_for(owner, group_id, coordination_id)?;
        if !draft.join_materials[material_index].is_empty()
            || draft.member_identities[material_index].as_slice() != material.member_identity()
        {
            return Err(Error::InvalidSignature);
        }
        draft.join_materials[material_index] = canonical_material;
        if draft
            .join_materials
            .iter()
            .any(|material| material.is_empty())
        {
            return Ok(());
        }

        let draft = candidate.pending_group_creations.remove(draft_index);
        self.finish_group_creation(command_id, draft, candidate, output)
    }

    fn finish_group_creation(
        &self,
        command_id: &str,
        draft: proto::PendingGroupCreation,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let group_id = GroupId::from_bytes(
            draft
                .group_id
                .as_slice()
                .try_into()
                .map_err(|_| Error::InvalidKey)?,
        );
        let coordination_id: [u8; 32] = draft
            .coordination_id
            .as_slice()
            .try_into()
            .map_err(|_| Error::InvalidKey)?;
        let coordinator_public_key = draft
            .coordinator_public_key
            .as_slice()
            .try_into()
            .map_err(|_| Error::InvalidKey)?;
        let materials = draft
            .join_materials
            .iter()
            .map(|bytes| GroupJoinMaterial::decode(bytes))
            .collect::<Result<Vec<_>, _>>()?;
        let mut build = |batch: usize| -> Result<(CreatedGroup, BatchCost), Error> {
            let mut mls_storage = if candidate.openmls_checkpoint.is_empty() {
                TransactionalOpenMlsStorage::new()
            } else {
                TransactionalOpenMlsStorage::from_checkpoint(&candidate.openmls_checkpoint)?
            };
            let (engine, initial_commit, welcome) = GroupEngine::create_configured(
                &self.identity,
                &mut mls_storage,
                GroupCreationConfig {
                    group_id,
                    name: draft.name.clone(),
                    relay_url: draft.relay_url.clone(),
                    coordinator: CoordinatorBinding::new(coordination_id, coordinator_public_key),
                    mesh_enabled: draft.mesh_enabled,
                },
                materials[..batch].to_vec(),
            )?;
            let event = group_created_event(format!("{command_id}:created"), &engine);
            let registration = self.registration_item(command_id, &engine)?;
            let cost = BatchCost {
                commit_bytes: initial_commit.len(),
                welcome_bytes: welcome.len(),
                effect_bytes: event.inner.encoded_len()
                    + registration.inner.encoded_len()
                    + initial_commit.len()
                    + COORDINATOR_ITEM_FRAMING_BYTES,
            };
            let created = CreatedGroup {
                engine,
                mls_storage,
                initial_commit,
                welcome,
                event,
                registration,
            };
            Ok((created, cost))
        };
        let available = available_effect_bytes(candidate, output);
        let (batch, created) = match stage_largest_batch(materials.len(), available, &mut build)? {
            Some(staged) => staged,
            None => (0, build(0)?.0),
        };
        consume_key_packages(
            candidate,
            materials[..batch]
                .iter()
                .map(|material| material.package_hash()),
        );
        candidate.openmls_checkpoint = created.mls_storage.export_checkpoint()?;
        candidate.groups.push(stored_group(&created.engine));
        let policy = created.engine.policy();
        let first_effect = output.outbound.len();
        output.events.push(created.event);
        output.outbound.push(created.registration);
        if !created.initial_commit.is_empty() {
            output.outbound.push(OutboundItem {
                inner: proto::OutboundItem {
                    item_id: format!("{command_id}:coordinate"),
                    kind: proto::OutboundKind::GroupCoordinator as i32,
                    relay_url: policy.relay_url().to_owned(),
                    destination: policy.coordination_id().to_vec(),
                    payload: proto::GroupCoordinatorSubmission {
                        version: PROTOCOL_VERSION,
                        claimed_base_epoch: 0,
                        candidate: GroupMutationCandidate::new(Vec::new(), created.initial_commit)?
                            .encode(),
                    }
                    .encode_to_vec(),
                    local_only: false,
                    ..Default::default()
                },
            });
        }
        let welcome_ids = keep_group_welcome(
            candidate,
            group_id.as_bytes(),
            policy.relay_url(),
            created.welcome,
            &draft.member_identities[..batch],
            &format!("{command_id}:welcome"),
        )?;
        if batch < materials.len() {
            candidate
                .pending_group_invitations
                .push(proto::PendingGroupInvitation {
                    group_id: group_id.as_bytes().to_vec(),
                    invitees: draft.member_identities[batch..]
                        .iter()
                        .zip(&draft.join_materials[batch..])
                        .map(|(identity, material)| proto::PendingGroupInvitee {
                            identity: identity.clone(),
                            join_material: material.clone(),
                        })
                        .collect(),
                    in_flight: Vec::new(),
                    unreleased_item_ids: output.outbound[first_effect..]
                        .iter()
                        .map(|item| item.inner.item_id.clone())
                        .chain(welcome_ids)
                        .collect(),
                });
        }
        Ok(())
    }

    /// The relay registration that announces a created group.
    fn registration_item(
        &self,
        command_id: &str,
        engine: &GroupEngine,
    ) -> Result<OutboundItem, Error> {
        let policy = engine.policy();
        let registration = GroupRelayRegistration::create(&self.identity, policy, engine.epoch())?;
        Ok(OutboundItem {
            inner: proto::OutboundItem {
                item_id: format!("{command_id}:register"),
                kind: proto::OutboundKind::GroupRelayRegistration as i32,
                relay_url: policy.relay_url().to_owned(),
                destination: policy.coordination_id().to_vec(),
                payload: registration.encode(),
                local_only: false,
                ..Default::default()
            },
        })
    }

    /// Joins from a fetched Welcome drop, only if a pending fetch's notice
    /// names its hash. A Welcome whose adder this client blocked is consumed
    /// without a join or an event, and ends the invite join it answers
    /// (ADR 0015).
    pub(super) fn stage_apply_group_welcome(
        &self,
        command_id: &str,
        inbound: &proto::ApplyInbound,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        take_fetched_welcome(candidate, &inbound.payload)?;
        let mut mls_storage = if candidate.openmls_checkpoint.is_empty() {
            TransactionalOpenMlsStorage::new()
        } else {
            TransactionalOpenMlsStorage::from_checkpoint(&candidate.openmls_checkpoint)?
        };
        let (engine, adder) =
            GroupEngine::join_welcome_from(&self.identity, &mut mls_storage, &inbound.payload)?;
        if candidate
            .groups
            .iter()
            .any(|group| group.group_id.as_slice() == engine.group_id().as_bytes())
        {
            return Err(Error::InvalidSignature);
        }
        if is_blocked(candidate, adder) {
            return settle_invite_join(candidate, engine.group_id(), false);
        }
        candidate.openmls_checkpoint = mls_storage.export_checkpoint()?;
        candidate.groups.push(stored_group(&engine));
        settle_invite_join(candidate, engine.group_id(), true)?;
        output
            .events
            .push(group_created_event(format!("{command_id}:joined"), &engine));
        Ok(())
    }
}

/// Ends the approved invite join for `group_id`, if there is one: joined, or
/// rejected when this client refused the Welcome.
fn settle_invite_join(
    candidate: &mut proto::ClientCheckpoint,
    group_id: GroupId,
    joined: bool,
) -> Result<(), Error> {
    for join in &mut candidate.group_invite_joins {
        let Ok(ticket) = crate::identity::GroupInviteTicket::decode(&join.ticket) else {
            continue;
        };
        if join.progress != proto::GroupInviteProgress::Approved as i32
            || ticket.group_id() != group_id
        {
            continue;
        }
        if joined && join.reply_address.is_empty() {
            join.reply_address = crate::identity::GroupInviteReplyInbox::import_state(
                &join.reply_inbox_state,
                &ticket,
            )?
            .address()
            .to_vec();
        }
        join.reply_inbox_state.clear();
        join.progress = if joined {
            proto::GroupInviteProgress::Joined
        } else {
            proto::GroupInviteProgress::Rejected
        } as i32;
    }
    Ok(())
}

struct CreatedGroup {
    engine: GroupEngine,
    mls_storage: TransactionalOpenMlsStorage,
    initial_commit: Vec<u8>,
    welcome: Vec<u8>,
    event: AppEvent,
    registration: OutboundItem,
}

fn group_created_event(event_id: String, engine: &GroupEngine) -> AppEvent {
    let policy = engine.policy();
    AppEvent {
        inner: proto::AppEvent {
            version: PROTOCOL_VERSION,
            event_id,
            body: Some(proto::app_event::Body::GroupCreated(proto::GroupCreated {
                group_id: engine.group_id().as_bytes().to_vec(),
                owner_identity: policy.owner().to_vec(),
                name: policy.name().to_owned(),
                relay_url: policy.relay_url().to_owned(),
                mesh_enabled: policy.mesh_enabled(),
                epoch: engine.epoch(),
                policy_revision: policy.revision(),
            })),
        },
    }
}
