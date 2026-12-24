// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What a 1:1 chat carries, before it is encrypted.

use crate::Error;
use crate::wire::{PAIRWISE_PAYLOAD_VERSION, direct_delivery, proto};

pub(in crate::client::transaction) fn is_receipt(application: &proto::DirectApplication) -> bool {
    use proto::direct_application::Body;
    matches!(
        application.body,
        Some(Body::Acknowledgement(_) | Body::ReadReceipt(_))
    )
}

pub(in crate::client::transaction) fn is_written_by_user(
    application: &proto::DirectApplication,
) -> bool {
    use proto::direct_application::Body;
    matches!(
        application.body,
        Some(Body::Message(_) | Body::Reaction(_) | Body::Edit(_) | Body::Deletion(_))
    )
}

pub(in crate::client::transaction) fn direct_application_payload(
    application: proto::DirectApplication,
    sender_contact_card: Vec<u8>,
) -> proto::PairwisePayload {
    proto::PairwisePayload {
        version: PAIRWISE_PAYLOAD_VERSION,
        sender_contact_card,
        accepts_sealed: true,
        body: Some(proto::pairwise_payload::Body::DirectApplication(
            application,
        )),
        ..Default::default()
    }
}

/// What a relay may do with `payload`. Nothing sent to the user's own devices
/// alerts them.
pub(super) fn payload_delivery(
    payload: &proto::PairwisePayload,
    to_own_device: bool,
) -> proto::OutboundDelivery {
    let delivery = match &payload.body {
        Some(proto::pairwise_payload::Body::DirectApplication(application)) => {
            direct_delivery(application)
        }
        Some(
            proto::pairwise_payload::Body::DeviceNote(_)
            | proto::pairwise_payload::Body::LinkedDevices(_)
            | proto::pairwise_payload::Body::LinkNote(_),
        ) => proto::OutboundDelivery::Quiet,
        _ => proto::OutboundDelivery::Unspecified,
    };
    match delivery {
        proto::OutboundDelivery::Unspecified if to_own_device => proto::OutboundDelivery::Quiet,
        delivery => delivery,
    }
}

pub(super) fn group_control(kind: i32, payload: Vec<u8>) -> Result<proto::PairwisePayload, Error> {
    Ok(proto::PairwisePayload {
        version: PAIRWISE_PAYLOAD_VERSION,
        accepts_sealed: true,
        body: Some(proto::pairwise_payload::Body::GroupControl(
            proto::PairwiseGroupControl {
                content_kind: kind.try_into().map_err(|_| Error::MalformedBundle)?,
                payload,
            },
        )),
        ..Default::default()
    })
}
