// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! A policy change as the checkpoint stores it and as the host hears of it.

use crate::Error;
use crate::directory::PersonId;
use crate::group::{GroupEngine, PigeonGroupPolicy, PolicyEvent, PolicyEventKind};
use crate::identity::SigningPublicKey;
use crate::wire::{PROTOCOL_VERSION, proto};

/// The app events for a canonical policy change: one per member it
/// names, so a batch addition reads as each member being added.
pub(super) fn policy_changed_events(
    command_id: &str,
    prior: &PigeonGroupPolicy,
    engine: &GroupEngine,
    event: &PolicyEvent,
) -> Vec<proto::AppEvent> {
    let policy = engine.policy();
    // One batch can add several persons, so each subject names its own.
    let person_of = |subject: &SigningPublicKey| {
        let added = policy.persons().and_then(|_| policy.person_of(*subject));
        event.person.or(added)
    };
    let mut subjects: Vec<_> = event
        .subjects
        .iter()
        .map(|subject| (subject.to_vec(), person_of(subject), false))
        .chain(
            event
                .removed
                .iter()
                .map(|gone| (gone.to_vec(), prior.person_of(*gone), true)),
        )
        .collect();
    if subjects.is_empty() {
        subjects.push((Vec::new(), event.person, false));
    }
    subjects
        .into_iter()
        .enumerate()
        .map(
            |(index, (subject_identity, person, subject_removed))| proto::AppEvent {
                version: PROTOCOL_VERSION,
                event_id: format!("{command_id}:policy:{index}"),
                body: Some(proto::app_event::Body::GroupPolicyChanged(
                    proto::GroupPolicyChanged {
                        kind: event_kind(event.kind) as i32,
                        group_id: engine.group_id().as_bytes().to_vec(),
                        actor_identity: event.actor.to_vec(),
                        subject_identity,
                        epoch: engine.epoch(),
                        policy_revision: event.revision,
                        name: engine.policy().name().to_owned(),
                        relay_url: engine.policy().relay_url().to_owned(),
                        person_id: person.map_or_else(Vec::new, |person| person.to_bytes()),
                        subject_removed,
                    },
                )),
            },
        )
        .collect()
}

pub(super) fn event_kind(kind: PolicyEventKind) -> proto::GroupPolicyChangeKind {
    match kind {
        PolicyEventKind::MemberAdded => proto::GroupPolicyChangeKind::MemberAdded,
        PolicyEventKind::MemberRemoved => proto::GroupPolicyChangeKind::MemberRemoved,
        PolicyEventKind::MemberLeft => proto::GroupPolicyChangeKind::MemberLeft,
        PolicyEventKind::AdminPromoted => proto::GroupPolicyChangeKind::AdminPromoted,
        PolicyEventKind::AdminDemoted => proto::GroupPolicyChangeKind::AdminDemoted,
        PolicyEventKind::NameChanged => proto::GroupPolicyChangeKind::NameChanged,
        PolicyEventKind::MeshChanged => proto::GroupPolicyChangeKind::MeshChanged,
        PolicyEventKind::RelayChanged => proto::GroupPolicyChangeKind::RelayChanged,
        PolicyEventKind::Dissolved => proto::GroupPolicyChangeKind::Dissolved,
        PolicyEventKind::DevicesChanged => proto::GroupPolicyChangeKind::DevicesChanged,
        PolicyEventKind::DeviceRejected => proto::GroupPolicyChangeKind::DeviceRejected,
    }
}

pub(super) fn decode_event(
    pending: &proto::PendingGroupMutation,
    revision: u64,
) -> Result<PolicyEvent, Error> {
    let kind = match proto::GroupPolicyChangeKind::try_from(pending.event_kind)
        .map_err(|_| Error::Serialization)?
    {
        proto::GroupPolicyChangeKind::MemberAdded => PolicyEventKind::MemberAdded,
        proto::GroupPolicyChangeKind::MemberRemoved => PolicyEventKind::MemberRemoved,
        proto::GroupPolicyChangeKind::MemberLeft => PolicyEventKind::MemberLeft,
        proto::GroupPolicyChangeKind::AdminPromoted => PolicyEventKind::AdminPromoted,
        proto::GroupPolicyChangeKind::AdminDemoted => PolicyEventKind::AdminDemoted,
        proto::GroupPolicyChangeKind::NameChanged => PolicyEventKind::NameChanged,
        proto::GroupPolicyChangeKind::MeshChanged => PolicyEventKind::MeshChanged,
        proto::GroupPolicyChangeKind::RelayChanged => PolicyEventKind::RelayChanged,
        proto::GroupPolicyChangeKind::Dissolved => PolicyEventKind::Dissolved,
        proto::GroupPolicyChangeKind::DevicesChanged => PolicyEventKind::DevicesChanged,
        proto::GroupPolicyChangeKind::DeviceRejected => PolicyEventKind::DeviceRejected,
        proto::GroupPolicyChangeKind::Unspecified => return Err(Error::Serialization),
    };
    let identities = |keys: &[Vec<u8>]| {
        keys.iter()
            .map(|key| key.as_slice().try_into().map_err(|_| Error::InvalidKey))
            .collect::<Result<Vec<_>, _>>()
    };
    Ok(PolicyEvent {
        kind,
        actor: pending
            .actor_identity
            .as_slice()
            .try_into()
            .map_err(|_| Error::InvalidKey)?,
        subjects: identities(&pending.subject_identities)?,
        removed: identities(&pending.removed_identities)?,
        person: match pending.person_id.as_slice() {
            [] => None,
            person => Some(PersonId::from_bytes(person)?),
        },
        revision,
    })
}
