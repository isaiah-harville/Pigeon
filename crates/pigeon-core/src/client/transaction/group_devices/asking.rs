// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What this device asks others for: a KeyPackage or a chat from a device that
//! is missing, and a change from the admins. Each thing at most once a day.

use super::entry;
use super::sync::Step;
use crate::Error;
use crate::client::transaction::PigeonClient;
use crate::client::transaction::persons::{chat_identity, may_open_chat};
use crate::client::{ClientOutput, OutboundItem};
use crate::directory::{MAX_REMEMBERED_DEVICES, PersonId};
use crate::group::{DeviceRejection, GroupApplication};
use crate::identity::{GroupJoinRequest, MemberId, SecureIdentity};
use crate::storage::StateStore;
use crate::wire::proto;

/// How long this client waits before it asks the same thing again.
const ASK_AGAIN_AFTER_MS: i64 = 24 * 3600 * 1000;

impl<S: StateStore, I: SecureIdentity> PigeonClient<S, I> {
    /// Asks each missing device for a KeyPackage, or first for a chat.
    pub(super) fn stage_ask_devices(
        &self,
        step: &Step,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let room = step
            .policy
            .max_leaves()
            .saturating_sub(step.policy.members().len());
        let room = if step.work.is_urgent() {
            room + 1
        } else {
            room
        };
        for device in step.work.missing.iter().take(room) {
            let Some(identity) = chat_identity(candidate, device) else {
                if let PersonId::Account(person) = step.id
                    && may_open_chat(candidate, &step.id, device)?
                {
                    let relays = step.own_relay_urls;
                    self.stage_open_for_group(person, relays, device, candidate, output)?;
                }
                continue;
            };
            let member_id = device.as_bytes().to_vec();
            let pending = entry(candidate, &step.stored.group_id, &step.person);
            let is_due = pending
                .asked
                .iter()
                .find(|asked| asked.member_id == member_id)
                .is_none_or(|asked| is_past(asked.at_ms, step.now_ms));
            if !is_due {
                continue;
            }
            pending.asked.retain(|asked| asked.member_id != member_id);
            if pending.asked.len() >= MAX_REMEMBERED_DEVICES {
                pending.asked.remove(0);
            }
            pending.asked.push(proto::AskedGroupDevice {
                member_id: member_id.clone(),
                at_ms: step.now_ms,
            });
            pending.sent.retain(|sent| sent.member_id != member_id);
            let request = GroupJoinRequest::create_for_owner(
                &self.identity,
                step.policy.founder(),
                step.policy.group_id(),
                step.policy.coordination_id(),
                step.policy.relay_url(),
            )?
            .in_directory(step.policy.directory());
            output.outbound.push(OutboundItem {
                inner: proto::OutboundItem {
                    item_id: format!("{}:device-join:{}", step.command_id, output.outbound.len()),
                    kind: proto::OutboundKind::GroupJoinRequest as i32,
                    relay_url: step.stored.relay_url.clone(),
                    destination: identity,
                    payload: request.encode(),
                    ..Default::default()
                },
            });
        }
        Ok(())
    }

    /// Sends the admins what this member knows, each thing at most once a day.
    pub(super) fn stage_ask_admins(
        &self,
        step: &Step,
        candidate: &mut proto::ClientCheckpoint,
        output: &mut ClientOutput,
    ) -> Result<(), Error> {
        let mut requests = Vec::new();
        for device in &step.work.rejected {
            let rejection = DeviceRejection::sign(&self.identity, step.policy.group_id(), *device)?;
            requests.push((
                Vec::new(),
                device.as_bytes().to_vec(),
                proto::GroupDeviceRequest {
                    rejection: Some(rejection.to_proto()),
                    ..Default::default()
                },
            ));
        }
        let materials = self.usable_materials(step, candidate);
        if let Some((evidence, materials)) = self.next_evidence(step, materials, candidate)? {
            let digest = evidence.digest().to_vec();
            let evidence = Some(evidence.to_proto());
            if step.work.is_urgent() && materials.is_empty() {
                requests.push((
                    digest.clone(),
                    Vec::new(),
                    proto::GroupDeviceRequest {
                        list: evidence.clone(),
                        ..Default::default()
                    },
                ));
            }
            requests.extend(materials.into_iter().map(|admitted| {
                let device = MemberId::of(&admitted.material.member_identity());
                (
                    digest.clone(),
                    device.as_bytes().to_vec(),
                    proto::GroupDeviceRequest {
                        list: evidence.clone(),
                        join_material: admitted.material.encode(),
                        rejection: None,
                    },
                )
            }));
        }
        for (index, (list_digest, member_id, request)) in requests.into_iter().enumerate() {
            let pending = entry(candidate, &step.stored.group_id, &step.person);
            let is_same = |sent: &proto::SentDeviceRequest| {
                sent.list_digest == list_digest && sent.member_id == member_id
            };
            let is_due = pending
                .sent
                .iter()
                .find(|sent| is_same(sent))
                .is_none_or(|sent| is_past(sent.at_ms, step.now_ms));
            if !is_due {
                continue;
            }
            pending.sent.retain(|sent| !is_same(sent));
            if pending.sent.len() >= MAX_REMEMBERED_DEVICES {
                pending.sent.remove(0);
            }
            pending.sent.push(proto::SentDeviceRequest {
                list_digest,
                member_id,
                at_ms: step.now_ms,
            });
            self.queue_group_application(
                &format!("{}:device-request:{index}", step.command_id),
                &step.stored.group_id,
                GroupApplication::DeviceRequest(request),
                proto::OutboundDelivery::Quiet,
                candidate,
                output,
            )?;
        }
        Ok(())
    }
}

/// Whether `at_ms` is a day ago, or ahead of a clock that was set back.
fn is_past(at_ms: i64, now_ms: i64) -> bool {
    now_ms.saturating_sub(at_ms) >= ASK_AGAIN_AFTER_MS || now_ms < at_ms
}
