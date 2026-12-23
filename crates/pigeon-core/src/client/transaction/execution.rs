use super::PigeonClient;
use super::group_welcome::stage_send_group_welcomes;
use super::limits::{Growth, check_next, open_checkpoint};
use super::snapshot::{is_rejected_sequenced_input, pending_active_capability_id};
use crate::Error;
use crate::client::{ClientCommand, ClientOutput, GroupInviteEnvelopeOutcome, GroupMessageOutcome};
use crate::group::{PigeonGroupPolicy, relay_capability_id};
use crate::identity::{IdentityPurpose, SecureIdentity};
use crate::storage::{NextCheckpoint, StateStore};
use crate::wire::{CHECKPOINT_VERSION, proto};

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    pub fn new(store: S, identity: I) -> Result<Self, Error> {
        let state = match store.load()? {
            Some(checkpoint) => open_checkpoint(checkpoint)?,
            None => proto::ClientCheckpoint {
                version: CHECKPOINT_VERSION,
                ..Default::default()
            },
        };
        Ok(Self {
            store,
            identity,
            state,
            verified_policies: Default::default(),
            snapshot: Default::default(),
            directory: None,
        })
    }

    pub fn execute(&mut self, command: ClientCommand) -> Result<ClientOutput, Error> {
        if self
            .state
            .applied_command_ids
            .iter()
            .any(|existing| existing == command.command_id())
            && !self.acknowledges_pending_effects(&command)
            && !self.is_unread_coordinator_entry(&command)
        {
            return Ok(ClientOutput::empty(self.state.generation));
        }

        let Some((candidate, output)) = self.stage_command(&command)? else {
            return Ok(ClientOutput::empty(self.state.generation));
        };
        // When the follow-up work does not fit, the command lands without it, so
        // a full client can still take what frees it.
        let (followed, follow_up) =
            self.stage_follow_up(&command, candidate.clone(), output.clone());
        let followed = self.settle(&command, followed, follow_up, Growth::Limited);
        let settled = match followed {
            Ok(settled) => settled,
            Err(_) => {
                match self.settle(&command, candidate, output, Growth::of(command.body()?)) {
                    // A host sends the receipt before it acknowledges the event,
                    // so refusing one would keep a full client from draining.
                    Err(Error::ClientFull(_)) if is_delivery_receipt(command.body()?) => {
                        return Ok(ClientOutput::empty(self.state.generation));
                    }
                    settled => settled?,
                }
            }
        };
        self.store.replace(
            self.state.generation,
            &NextCheckpoint::new(&self.state, &settled.state),
        )?;
        self.state = settled.state;
        Ok(settled.output)
    }

    /// Whether `command` acknowledges something still pending. Hosts derive an
    /// acknowledgement's command id from the effect's, so a repeated id is no
    /// reason to leave a pending effect in place.
    fn acknowledges_pending_effects(&self, command: &ClientCommand) -> bool {
        let Ok(proto::client_command::Body::AcknowledgeEffects(acknowledgement)) = command.body()
        else {
            return false;
        };
        self.state
            .pending_events
            .iter()
            .any(|event| acknowledgement.event_ids.contains(&event.event_id))
            || self
                .state
                .pending_outbound
                .iter()
                .any(|item| acknowledgement.outbound_item_ids.contains(&item.item_id))
    }

    /// Stages what `command` itself does, or returns `None` when it changes
    /// nothing worth a checkpoint.
    fn stage_command(
        &self,
        command: &ClientCommand,
    ) -> Result<Option<(proto::ClientCheckpoint, ClientOutput)>, Error> {
        let effect_base = effect_id_base(&command.inner.command_id);
        let mut candidate = self.state.clone();
        let mut output = ClientOutput::empty(candidate.generation + 1);
        match command.body()? {
            body @ (proto::client_command::Body::SendGroupEdit(_)
            | proto::client_command::Body::SendGroupDeletion(_)
            | proto::client_command::Body::SendGroupReadReceipts(_)
            | proto::client_command::Body::SendGroupTyping(_)) => {
                self.stage_send_group_change(&effect_base, body, &mut candidate, &mut output)?
            }
            proto::client_command::Body::CreateGroupInvite(value) => {
                self.stage_create_group_invite(value, &mut candidate)?
            }
            proto::client_command::Body::RevokeGroupInvite(value) => {
                self.stage_revoke_group_invite(value, &mut candidate)?
            }
            proto::client_command::Body::StartGroupInviteJoin(value) => self
                .stage_start_group_invite_join(&effect_base, value, &mut candidate, &mut output)?,
            proto::client_command::Body::ApplyGroupInviteInboxEnvelope(value) => {
                stage_invite_envelope(&mut candidate, &mut output, |candidate, output| {
                    self.stage_apply_group_invite_inbox_envelope(
                        &effect_base,
                        value,
                        candidate,
                        output,
                    )
                })?
            }
            proto::client_command::Body::DecideGroupInviteRequest(value) => self
                .stage_decide_group_invite_request(
                    &effect_base,
                    value,
                    &mut candidate,
                    &mut output,
                )?,
            proto::client_command::Body::ApplyGroupInviteReply(value) => {
                stage_invite_envelope(&mut candidate, &mut output, |candidate, output| {
                    self.stage_apply_group_invite_reply(&effect_base, value, candidate, output)
                })?
            }
            proto::client_command::Body::RefreshGroupInvites(value) => {
                if !self.stage_refresh_group_invites(value.now_ms, &mut candidate)? {
                    return Ok(None);
                }
            }
            proto::client_command::Body::CreateGroup(create) => {
                self.stage_create_group(&effect_base, create, &mut candidate, &mut output)?;
            }
            proto::client_command::Body::ApplyInbound(inbound) => {
                let inbound_kind = proto::OutboundKind::try_from(inbound.kind).ok();
                if inbound_kind == Some(proto::OutboundKind::GroupMessage) {
                    output.group_message_outcome = GroupMessageOutcome::Accepted;
                }
                let pristine = candidate.clone();
                if let Err(error) =
                    self.stage_apply_inbound(&effect_base, inbound, &mut candidate, &mut output)
                {
                    if is_rejected_sequenced_input(&error)
                        && inbound_kind == Some(proto::OutboundKind::GroupCoordinator)
                    {
                        candidate = pristine;
                        output = ClientOutput::empty(candidate.generation + 1);
                        if !self.stage_consume_rejected_group_coordinator(
                            &effect_base,
                            inbound,
                            &mut candidate,
                            &mut output,
                        )? {
                            return Err(error);
                        }
                    } else if is_rejected_sequenced_input(&error)
                        && inbound_kind == Some(proto::OutboundKind::GroupMessage)
                    {
                        // The relay sequence is durable only after this empty
                        // classification transaction lands. Cryptographic and
                        // policy state remain exactly as they were.
                        candidate = pristine;
                        output = ClientOutput::empty(candidate.generation + 1);
                        output.group_message_outcome = GroupMessageOutcome::Rejected;
                    } else {
                        return Err(error);
                    }
                }
                // A blocked member's KeyPackage changes nothing. Leaving the
                // command unrecorded lets the same envelope, which hosts key
                // by its hash, count once that member is unblocked.
                if inbound_kind == Some(proto::OutboundKind::Pairwise)
                    && candidate == self.state
                    && output.outbound.is_empty()
                    && output.events.is_empty()
                {
                    return Ok(None);
                }
            }
            proto::client_command::Body::SendGroupMessage(send) => {
                self.stage_send_group_message(&effect_base, send, &mut candidate, &mut output)?;
            }
            proto::client_command::Body::SendGroupReaction(send) => {
                self.stage_send_group_reaction(&effect_base, send, &mut candidate, &mut output)?;
            }
            proto::client_command::Body::ChangeGroupPolicy(change) => {
                self.stage_change_group_policy(&effect_base, change, &mut candidate, &mut output)?;
            }
            proto::client_command::Body::AcknowledgeEffects(acknowledgement) => {
                let mut released_events = Vec::new();
                candidate.deferred_events.retain(|deferred| {
                    if acknowledgement
                        .outbound_item_ids
                        .iter()
                        .any(|id| id == &deferred.outbound_item_id)
                    {
                        if let Some(event) = deferred.event.clone() {
                            released_events.push(event);
                        }
                        false
                    } else {
                        true
                    }
                });
                candidate.pending_outbound.retain(|item| {
                    !acknowledgement
                        .outbound_item_ids
                        .iter()
                        .any(|id| id == &item.item_id)
                });
                candidate.pending_events.retain(|event| {
                    !acknowledgement
                        .event_ids
                        .iter()
                        .any(|id| id == &event.event_id)
                });
                output.events.extend(
                    released_events
                        .into_iter()
                        .map(|inner| crate::client::AppEvent { inner }),
                );
            }
            proto::client_command::Body::ConfirmGroupRelayAuthorization(confirmation) => {
                let stored = candidate
                    .groups
                    .iter()
                    .find(|stored| stored.group_id == confirmation.group_id)
                    .ok_or(Error::InvalidKey)?;
                let policy = PigeonGroupPolicy::decode(&stored.policy)?;
                // An admin keeps its prior capability until its relay control
                // lands; confirming that one releases nothing.
                if pending_active_capability_id(&candidate, policy.group_id())
                    == Some(confirmation.capability_id.as_slice())
                {
                    return Ok(None);
                }
                let local_identity = self.identity.ensure_public_key(IdentityPurpose::Root)?;
                let capability_public_key = policy
                    .member_capability_key(local_identity)
                    .ok_or(Error::InvalidKey)?;
                let current_capability_id = relay_capability_id(
                    *policy.group_id().as_bytes(),
                    policy.coordination_id(),
                    stored.epoch,
                    policy.revision(),
                    policy.roster_hash(),
                    capability_public_key,
                );
                if confirmation.capability_id.as_slice() != current_capability_id {
                    return Err(Error::InvalidSignature);
                }
                let mut released_events = Vec::new();
                candidate.deferred_events.retain(|deferred| {
                    if deferred.group_id == confirmation.group_id
                        && !deferred.release_capability_id.is_empty()
                    {
                        if let Some(event) = deferred.event.clone() {
                            released_events.push(event);
                        }
                        false
                    } else {
                        true
                    }
                });
                output.events.extend(
                    released_events
                        .into_iter()
                        .map(|inner| crate::client::AppEvent { inner }),
                );
            }
            proto::client_command::Body::RecoverGroup(recovery) => {
                self.stage_recover_group(&effect_base, recovery, &mut candidate, &mut output)?;
            }
            proto::client_command::Body::FlushGroupAcknowledgements(flush) => {
                // Hosts flush on timers and at unlock; with nothing queued the
                // command commits nothing, so idle timers cost no checkpoint write.
                if !candidate
                    .pending_group_acknowledgements
                    .iter()
                    .any(|pending| flush.group_id.is_empty() || pending.group_id == flush.group_id)
                {
                    return Ok(None);
                }
                self.stage_flush_group_acknowledgements(
                    &effect_base,
                    (!flush.group_id.is_empty()).then_some(flush.group_id.as_slice()),
                    &mut candidate,
                    &mut output,
                )?;
            }
            proto::client_command::Body::BeginGroupRecovery(recovery) => {
                self.stage_begin_group_recovery(
                    &effect_base,
                    recovery,
                    &mut candidate,
                    &mut output,
                )?;
            }
            proto::client_command::Body::RegisterPairwiseContact(register) => {
                let items = self.stage_register_pairwise_contact(register, &mut candidate)?;
                output.outbound.extend(
                    items
                        .into_iter()
                        .map(|inner| crate::client::OutboundItem { inner }),
                );
            }
            proto::client_command::Body::SetPairwiseRelationship(set) => {
                self.stage_set_pairwise_relationship(set, &mut candidate)?;
            }
            proto::client_command::Body::RemovePairwiseContact(remove) => {
                self.stage_remove_pairwise_contact(remove, &mut candidate)?;
            }
            proto::client_command::Body::UnblockPairwiseContact(unblock) => {
                self.stage_unblock_pairwise_contact(unblock, &mut candidate)?;
            }
            proto::client_command::Body::SendDirectApplication(send) => {
                let items = self.stage_send_direct_application(send, &mut candidate)?;
                output.outbound.extend(
                    items
                        .into_iter()
                        .map(|inner| crate::client::OutboundItem { inner }),
                );
            }
            body @ (proto::client_command::Body::SetOwnAccount(_)
            | proto::client_command::Body::ApplyDeviceList(_)
            | proto::client_command::Body::SendToPerson(_)
            | proto::client_command::Body::AddPerson(_)
            | proto::client_command::Body::RemovePerson(_)
            | proto::client_command::Body::UnblockPerson(_)
            | proto::client_command::Body::RejectDevice(_)
            | proto::client_command::Body::TellOwnDevices(_)) => {
                if !self.stage_person_command(&effect_base, body, &mut candidate, &mut output)? {
                    return Ok(None);
                }
            }
            proto::client_command::Body::SendPairwiseControl(send) => {
                self.stage_send_pairwise_control(&effect_base, send, &mut candidate, &mut output)?;
            }
        }
        Ok(Some((candidate, output)))
    }

    /// Stages the work any command may have released. Each step belongs to its
    /// own group or contact and is staged again at the end of the next command,
    /// so one that fails is left out and stops nothing else.
    fn stage_follow_up(
        &self,
        command: &ClientCommand,
        candidate: proto::ClientCheckpoint,
        output: ClientOutput,
    ) -> (proto::ClientCheckpoint, ClientOutput) {
        type Step<'a> =
            &'a dyn Fn(&mut proto::ClientCheckpoint, &mut ClientOutput) -> Result<(), Error>;
        let id = effect_id_base(&command.inner.command_id);
        let mut staged = (candidate, output);
        let mut attempt = |step: Step| {
            let mut next = staged.clone();
            if step(&mut next.0, &mut next.1).is_ok() {
                staged = next;
            }
        };

        attempt(&|candidate, output| self.stage_settle_persons(&id, candidate, output));
        attempt(&|candidate, output| self.stage_release_held(&id, candidate, output));
        if let Ok(proto::client_command::Body::ApplyInbound(inbound)) = command.body()
            && inbound.kind == proto::OutboundKind::GroupCoordinator as i32
            && inbound.now_ms > 0
        {
            attempt(&|candidate, output| {
                self.stage_flush_public_group_invites(&id, inbound.now_ms, candidate, output)
            });
        }
        attempt(&|candidate, output| {
            let groups: Vec<_> = candidate
                .groups
                .iter()
                .map(|group| (group.group_id.clone(), group.epoch))
                .collect();
            groups.iter().try_for_each(|(group_id, epoch)| {
                self.stage_replay_buffered_group_messages(&id, group_id, *epoch, candidate, output)
            })
        });
        attempt(&|candidate, output| {
            self.stage_flush_full_acknowledgement_batches(&id, candidate, output)
        });
        attempt(&|candidate, output| self.stage_add_pending_invitees(&id, candidate, output));
        attempt(&stage_send_group_welcomes);
        staged
    }

    /// Queues `output` in `candidate` and makes it the next generation.
    fn settle(
        &self,
        command: &ClientCommand,
        mut candidate: proto::ClientCheckpoint,
        mut output: ClientOutput,
        growth: Growth,
    ) -> Result<Settled, Error> {
        self.stage_wrap_addressed_controls(&mut candidate, &mut output)?;
        candidate
            .pending_outbound
            .extend(output.outbound.iter().map(|item| item.inner.clone()));
        candidate
            .pending_events
            .extend(output.events.iter().map(|event| event.inner.clone()));
        super::persons::drop_unused(&mut candidate);
        candidate.generation += 1;
        if candidate.applied_command_ids.len() >= crate::MAX_PENDING_OUTBOUND_ENTRIES {
            candidate.applied_command_ids.remove(0);
        }
        candidate
            .applied_command_ids
            .push(command.inner.command_id.clone());
        check_next(&self.state, &candidate, growth)?;
        Ok(Settled {
            state: candidate,
            output,
        })
    }
}

/// A transaction ready to save: its next state, and what the host gets once it
/// is durable.
struct Settled {
    state: proto::ClientCheckpoint,
    output: ClientOutput,
}

/// Command ids longer than this are hashed before the core derives effect ids
/// from them, which leaves room for the suffixes it appends within the
/// `MAX_STABLE_ID_BYTES` a host may acknowledge.
const MAX_EFFECT_ID_BASE_BYTES: usize = 80;

/// The prefix of every effect id a command derives. A command id that would
/// push an effect id past `MAX_STABLE_ID_BYTES` maps to the first 128 bits
/// of its SHA-256, so the same command always derives the same ids.
fn effect_id_base(command_id: &str) -> String {
    if command_id.len() <= MAX_EFFECT_ID_BASE_BYTES {
        return command_id.to_owned();
    }
    super::pairwise::derived_item_id("sha256", command_id.as_bytes())
}

fn is_delivery_receipt(body: &proto::client_command::Body) -> bool {
    let application = match body {
        proto::client_command::Body::SendDirectApplication(send) => &send.application,
        proto::client_command::Body::SendToPerson(send) => &send.application,
        _ => return false,
    };
    matches!(
        application
            .as_ref()
            .and_then(|application| application.body.as_ref()),
        Some(proto::direct_application::Body::Acknowledgement(_))
    )
}

fn stage_invite_envelope(
    candidate: &mut proto::ClientCheckpoint,
    output: &mut ClientOutput,
    stage: impl FnOnce(&mut proto::ClientCheckpoint, &mut ClientOutput) -> Result<(), Error>,
) -> Result<(), Error> {
    let pristine = candidate.clone();
    match stage(candidate, output) {
        Ok(()) => output.invite_envelope_outcome = GroupInviteEnvelopeOutcome::Accepted,
        Err(error) if !error.may_clear() => {
            *candidate = pristine;
            *output = ClientOutput::empty(candidate.generation + 1);
            output.invite_envelope_outcome = GroupInviteEnvelopeOutcome::Rejected;
        }
        Err(error) => return Err(error),
    }
    Ok(())
}
