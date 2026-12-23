use sha2::{Digest, Sha256};

use super::{record_processed, security_warning};
use crate::Error;
use crate::client::transaction::checkpoint::{
    apply_delivery_acknowledgement, decode_message_id, encode_message_id,
};
use crate::client::transaction::checkpoint::{find_open_group, open_mls, save_mls};
use crate::client::transaction::{GROUP_SECURITY_REMOVED_DEVICE_CODE, PigeonClient};
use crate::client::{AppEvent, ClientOutput, OutboundItem};
use crate::group::{GroupApplication, GroupEngine, PigeonGroupPolicy, RecoveryControlKind};
use crate::identity::{IdentityPurpose, SecureIdentity, SigningPublicKey};
use crate::storage::{MlsScope, StateStore};
use crate::wire::{MAX_PENDING_OUTBOUND_ENTRIES, PROTOCOL_VERSION, proto};

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    pub(in crate::client::transaction) fn stage_replay_buffered_group_messages(
        &self,
        command_id: &str,
        group_id: &[u8],
        epoch: u64,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let mut index = 0;
        let mut replayed = 0;
        while index < candidate.buffered_group_messages.len() {
            let buffered = &candidate.buffered_group_messages[index];
            if buffered.group_id != group_id || buffered.epoch > epoch {
                index += 1;
                continue;
            }
            let buffered = candidate.buffered_group_messages.remove(index);
            let before = candidate.clone();
            let before_output = output.clone();
            let inbound = proto::ApplyInbound {
                kind: proto::OutboundKind::GroupMessage as i32,
                payload: buffered.ciphertext.clone(),
                request_id: String::new(),
                now_ms: 0,
                former_mailbox: Vec::new(),
            };
            if let Err(error) = self.stage_apply_group_message(
                &format!("{command_id}:buffered:{replayed}"),
                &inbound,
                candidate,
                output,
            ) {
                if !crate::client::transaction::is_rejected_sequenced_input(&error) {
                    return Err(error);
                }
                *candidate = before;
                *output = before_output;
                replayed += 1;
                continue;
            }
            if candidate.pending_events.len() + output.events.len() > MAX_PENDING_OUTBOUND_ENTRIES
                || candidate.pending_outbound.len() + output.outbound.len()
                    > MAX_PENDING_OUTBOUND_ENTRIES
            {
                *candidate = before;
                *output = before_output;
                candidate.buffered_group_messages.insert(index, buffered);
                break;
            }
            replayed += 1;
        }
        Ok(())
    }

    pub(in crate::client::transaction) fn stage_apply_group_message(
        &self,
        command_id: &str,
        inbound: &proto::ApplyInbound,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let ciphertext = crate::GroupCiphertext::decode(&inbound.payload)?;
        let ciphertext_hash = Sha256::digest(&inbound.payload);
        if candidate.processed_group_messages.iter().any(|processed| {
            processed.group_id.as_slice() == ciphertext.group_id().as_bytes()
                && processed.ciphertext_hash.as_slice() == ciphertext_hash.as_slice()
        }) {
            return Ok(());
        }
        let stored = candidate
            .groups
            .iter()
            .find(|group| group.group_id.as_slice() == ciphertext.group_id().as_bytes())
            .cloned()
            .ok_or(Error::InvalidKey)?;
        let buffered_index = candidate
            .buffered_group_messages
            .iter()
            .position(|buffered| {
                buffered.group_id.as_slice() == ciphertext.group_id().as_bytes()
                    && buffered.ciphertext == inbound.payload
            });
        if ciphertext.epoch() > stored.epoch {
            if buffered_index.is_some() {
                return Ok(());
            }
            self.stage_future_group_message(
                command_id,
                inbound,
                &stored,
                &ciphertext,
                candidate,
                output,
            )?;
            return Ok(());
        }
        if let Some(index) = buffered_index {
            candidate.buffered_group_messages.remove(index);
        }
        if crate::group::carries_proposal(&ciphertext) {
            if self.stage_apply_group_leave(command_id, &stored, &ciphertext, candidate, output)? {
                record_processed(candidate, &ciphertext, &[], &ciphertext_hash);
            }
            return Ok(());
        }
        let policy = PigeonGroupPolicy::decode(&stored.policy)?;
        let mut mls_storage = open_mls(candidate, MlsScope::group(&stored.group_id))?;
        let mut engine = GroupEngine::restore(&mls_storage, policy.clone(), stored.epoch)?;
        let received = engine.decrypt_application(&mut mls_storage, &ciphertext)?;
        if candidate.processed_group_messages.iter().any(|processed| {
            processed.group_id.as_slice() == received.group_id().as_bytes()
                && processed.message_id.as_slice() == received.message_id().as_bytes()
                && processed.sender_identity.as_slice() == received.sender_identity()
        }) {
            save_mls(candidate, &mls_storage)?;
            return Ok(());
        }
        let local_identity = self.identity.ensure_public_key(IdentityPurpose::Root)?;
        record_processed(
            candidate,
            &ciphertext,
            &received.sender_identity().to_vec(),
            &ciphertext_hash,
        );
        if !inbound.former_mailbox.is_empty()
            && !policy.members().contains(&received.sender_identity())
        {
            save_mls(candidate, &mls_storage)?;
            output.events.push(security_warning(
                format!("{command_id}:removed-device"),
                &stored,
                GROUP_SECURITY_REMOVED_DEVICE_CODE,
                &ciphertext_hash,
            ));
            return Ok(());
        }
        let sender_person = policy.person_of(received.sender_identity());
        let sender_person_id = self.shown_person(candidate, &stored, received.sender_identity())?;
        match received.application() {
            GroupApplication::Text {
                body,
                reply_to,
                attachments,
                link_preview,
                ..
            } => {
                output.events.push(AppEvent {
                    inner: proto::AppEvent {
                        version: PROTOCOL_VERSION,
                        event_id: format!("{command_id}:received"),
                        body: Some(proto::app_event::Body::GroupMessageReceived(
                            proto::GroupMessageReceived {
                                group_id: received.group_id().as_bytes().to_vec(),
                                message_id: encode_message_id(received.message_id().as_bytes()),
                                sender_identity: received.sender_identity().to_vec(),
                                body: body.clone(),
                                reply_to_message_id: reply_to
                                    .map(|id| encode_message_id(id.as_bytes()))
                                    .unwrap_or_default(),
                                epoch: received.epoch(),
                                attachments: attachments.iter().map(|a| a.to_proto()).collect(),
                                link_preview: link_preview.clone(),
                                sender_person_id,
                            },
                        )),
                    },
                });
                if policy.persons().is_some() && sender_person == policy.person_of(local_identity) {
                    save_mls(candidate, &mls_storage)?;
                    return Ok(());
                }
                // Receipts are queued and sent in batches (see
                // `stage_flush_group_acknowledgements`) so the group mailbox
                // does not grow by one entry per member for every message.
                if candidate.pending_group_acknowledgements.len() >= MAX_PENDING_OUTBOUND_ENTRIES {
                    candidate.pending_group_acknowledgements.remove(0);
                }
                candidate
                    .pending_group_acknowledgements
                    .push(proto::PendingGroupAcknowledgement {
                        group_id: received.group_id().as_bytes().to_vec(),
                        original_sender_identity: received.sender_identity().to_vec(),
                        message_id: received.message_id().as_bytes().to_vec(),
                    });
            }
            GroupApplication::Reaction {
                target, reaction, ..
            } => output.events.push(AppEvent {
                inner: proto::AppEvent {
                    version: PROTOCOL_VERSION,
                    event_id: format!("{command_id}:reaction"),
                    body: Some(proto::app_event::Body::GroupReactionReceived(
                        proto::GroupReactionReceived {
                            group_id: received.group_id().as_bytes().to_vec(),
                            message_id: encode_message_id(received.message_id().as_bytes()),
                            sender_identity: received.sender_identity().to_vec(),
                            target_message_id: encode_message_id(target.as_bytes()),
                            reaction: reaction.clone(),
                            epoch: received.epoch(),
                            sender_person_id,
                        },
                    )),
                },
            }),
            GroupApplication::Acknowledgement { messages } => {
                // Every member receives every batch; only receipts for this
                // device's own messages matter here. Receipts for messages whose
                // ledger was evicted or already settled are ignored, so one
                // stale entry never rejects the rest of the batch.
                let acknowledger = match (policy.persons(), sender_person) {
                    (Some(_), Some(person)) => person.to_bytes(),
                    _ => received.sender_identity().to_vec(),
                };
                for (index, acknowledged) in messages.iter().enumerate() {
                    if acknowledged.original_sender != local_identity {
                        continue;
                    }
                    let Ok(Some((state, delivered, intended))) = apply_delivery_acknowledgement(
                        candidate,
                        received.group_id(),
                        &acknowledger,
                        acknowledged.original_sender,
                        acknowledged.message_id,
                    ) else {
                        continue;
                    };
                    output.events.push(AppEvent {
                        inner: proto::AppEvent {
                            version: PROTOCOL_VERSION,
                            event_id: format!("{command_id}:delivery:{index}"),
                            body: Some(proto::app_event::Body::GroupDeliveryChanged(
                                proto::GroupDeliveryChanged {
                                    group_id: received.group_id().as_bytes().to_vec(),
                                    message_id: encode_message_id(
                                        acknowledged.message_id.as_bytes(),
                                    ),
                                    state: state as i32,
                                    epoch: received.epoch(),
                                    delivered_count: delivered,
                                    intended_count: intended,
                                },
                            )),
                        },
                    });
                }
            }
            GroupApplication::Edit { .. }
            | GroupApplication::Deletion { .. }
            | GroupApplication::ReadReceipt { .. }
            | GroupApplication::Typing { .. } => output.events.extend(self.group_change_event(
                command_id,
                &received,
                &policy,
                sender_person_id,
            )?),
            GroupApplication::RecoveryControl {
                kind,
                recipient,
                payload,
            } => {
                save_mls(candidate, &mls_storage)?;
                if recipient
                    .as_deref()
                    .is_some_and(|recipient| *recipient != local_identity)
                {
                    return Ok(());
                }
                let control = proto::ApplyInbound {
                    kind: proto::OutboundKind::Unspecified as i32,
                    payload: payload.clone(),
                    request_id: inbound.request_id.clone(),
                    now_ms: inbound.now_ms,
                    former_mailbox: Vec::new(),
                };
                match kind {
                    RecoveryControlKind::Proposal => {
                        if !policy.can_endorse_recovery(local_identity) {
                            return Ok(());
                        }
                        self.stage_apply_group_recovery_proposal(
                            command_id,
                            received.group_id(),
                            received.sender_identity(),
                            &control,
                            candidate,
                            output,
                        )?;
                    }
                    RecoveryControlKind::Endorsement => {
                        self.stage_apply_group_recovery_endorsement(
                            command_id,
                            received.group_id(),
                            received.sender_identity(),
                            &control,
                            candidate,
                            output,
                        )?;
                    }
                    RecoveryControlKind::Candidate => {
                        self.stage_apply_group_coordinator(
                            command_id,
                            &proto::ApplyInbound {
                                kind: proto::OutboundKind::GroupCoordinator as i32,
                                ..control
                            },
                            candidate,
                            output,
                        )?;
                    }
                }
                return Ok(());
            }
            GroupApplication::DeviceRequest(request) => self.stage_apply_device_request(
                command_id,
                &policy,
                received.sender_identity(),
                request,
                candidate,
                output,
            )?,
            GroupApplication::DeviceWelcome(welcome) => self.stage_pass_on_welcome(
                command_id,
                &policy,
                received.sender_identity(),
                welcome,
                candidate,
                output,
            )?,
        }
        save_mls(candidate, &mls_storage)?;
        Ok(())
    }

    pub(in crate::client::transaction) fn stage_send_group_message(
        &self,
        command_id: &str,
        send: &proto::SendGroupMessage,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let group_id: [u8; 32] = send
            .group_id
            .as_slice()
            .try_into()
            .map_err(|_| Error::MalformedBundle)?;
        let stored = find_open_group(candidate, &send.group_id)?;
        let policy = PigeonGroupPolicy::decode(&stored.policy)?;
        let mut mls_storage = open_mls(candidate, MlsScope::group(&stored.group_id))?;
        let mut engine = GroupEngine::restore(&mls_storage, policy, stored.epoch)?;
        let sender = self.identity.ensure_public_key(IdentityPurpose::Root)?;
        let reply_to = if send.reply_to_message_id.is_empty() {
            None
        } else {
            Some(decode_message_id(&send.reply_to_message_id)?)
        };
        let ciphertext = engine.encrypt_application(
            &self.identity,
            &mut mls_storage,
            GroupApplication::Text {
                body: send.body.clone(),
                reply_to,
                attachments: crate::attachment::parse_attachments(&send.attachments)?,
                sender_timestamp_ms: send.sender_timestamp_ms,
                link_preview: send.link_preview.clone(),
            },
        )?;
        save_mls(candidate, &mls_storage)?;
        let intended_identities = recipients(engine.policy(), sender);
        let sender_person_id = self.shown_person(candidate, &stored, sender)?;
        if candidate.delivery_ledgers.len() >= MAX_PENDING_OUTBOUND_ENTRIES {
            let expired = candidate.delivery_ledgers.remove(0);
            output.events.push(AppEvent {
                inner: proto::AppEvent {
                    version: PROTOCOL_VERSION,
                    event_id: format!("{command_id}:expired"),
                    body: Some(proto::app_event::Body::GroupDeliveryChanged(
                        proto::GroupDeliveryChanged {
                            group_id: expired.group_id,
                            message_id: encode_message_id(
                                &expired
                                    .message_id
                                    .as_slice()
                                    .try_into()
                                    .map_err(|_| Error::Serialization)?,
                            ),
                            state: proto::GroupDeliveryState::Expired as i32,
                            epoch: expired.epoch,
                            delivered_count: u32::try_from(expired.acknowledged_identities.len())
                                .map_err(|_| Error::Serialization)?,
                            intended_count: u32::try_from(expired.intended_identities.len())
                                .map_err(|_| Error::Serialization)?,
                        },
                    )),
                },
            });
        }
        candidate
            .delivery_ledgers
            .push(proto::StoredDeliveryLedger {
                group_id: group_id.to_vec(),
                message_id: ciphertext.message_id().as_bytes().to_vec(),
                epoch: ciphertext.epoch(),
                original_sender_identity: sender.to_vec(),
                intended_identities: intended_identities.clone(),
                acknowledged_identities: Vec::new(),
                sent: false,
                terminal_state: proto::GroupDeliveryState::Unspecified as i32,
            });
        let message_id = encode_message_id(ciphertext.message_id().as_bytes());
        output.events.push(AppEvent {
            inner: proto::AppEvent {
                version: PROTOCOL_VERSION,
                event_id: format!("{command_id}:local"),
                body: Some(proto::app_event::Body::GroupMessageReceived(
                    proto::GroupMessageReceived {
                        group_id: group_id.to_vec(),
                        message_id: message_id.clone(),
                        sender_identity: sender.to_vec(),
                        body: send.body.clone(),
                        reply_to_message_id: reply_to
                            .map(|id| encode_message_id(id.as_bytes()))
                            .unwrap_or_default(),
                        epoch: ciphertext.epoch(),
                        attachments: send.attachments.clone(),
                        link_preview: send.link_preview.clone(),
                        sender_person_id,
                    },
                )),
            },
        });
        output.events.push(AppEvent {
            inner: proto::AppEvent {
                version: PROTOCOL_VERSION,
                event_id: format!("{command_id}:sending"),
                body: Some(proto::app_event::Body::GroupDeliveryChanged(
                    proto::GroupDeliveryChanged {
                        group_id: group_id.to_vec(),
                        message_id,
                        state: proto::GroupDeliveryState::Sending as i32,
                        epoch: ciphertext.epoch(),
                        delivered_count: 0,
                        intended_count: u32::try_from(intended_identities.len())
                            .map_err(|_| Error::Serialization)?,
                    },
                )),
            },
        });
        output.outbound.push(OutboundItem {
            inner: proto::OutboundItem {
                item_id: command_id.to_owned(),
                kind: proto::OutboundKind::GroupMessage as i32,
                relay_url: stored.relay_url,
                destination: engine.policy().coordination_id().to_vec(),
                payload: ciphertext.encode(),
                ..Default::default()
            },
        });
        Ok(())
    }
}

/// Who a message from `sender` is for, as its delivery is counted: the other
/// persons of the group or, in a group of devices, the other members.
fn recipients(policy: &PigeonGroupPolicy, sender: SigningPublicKey) -> Vec<Vec<u8>> {
    let Some(persons) = policy.persons() else {
        let others = policy.members().iter();
        return others
            .filter(|member| **member != sender)
            .map(|member| member.to_vec())
            .collect();
    };
    let own = policy.person_of(sender);
    persons
        .iter()
        .filter(|(id, person)| Some(**id) != own && !person.devices().is_empty())
        .map(|(id, _)| id.to_bytes())
        .collect()
}
