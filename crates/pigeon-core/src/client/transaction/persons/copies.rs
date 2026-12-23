// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! The ids of the copies of one message, one for each device it is for.

use crate::identity::MemberId;

const COPY_MARK: &str = "#";
const OWN_DEVICES: &str = "own";

/// The id one device's copy is queued under. The first copy keeps the message
/// id, so a person with one device looks as they always did.
pub(super) fn copy_id(id: &str, copy: usize, device: &MemberId) -> String {
    if copy == 0 {
        return id.to_owned();
    }
    let device: String = device.as_bytes()[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("{id}{COPY_MARK}{device}")
}

/// The id of the copies for this user's own devices.
pub(super) fn own_devices_id(id: &str) -> String {
    format!("{id}{COPY_MARK}{OWN_DEVICES}")
}

pub(in crate::client::transaction) fn is_copy_of(item_id: &str, id: &str) -> bool {
    item_id
        .strip_prefix(id)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(COPY_MARK))
}

/// What an outbound 1:1 item is a copy of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ItemCopy<'a> {
    /// The id every device's copy shares.
    pub message_id: &'a str,
    /// It goes to another device of this user's.
    pub is_for_own_device: bool,
}

impl<'a> ItemCopy<'a> {
    pub fn of(item_id: &'a str) -> Self {
        let (message_id, copy) = item_id.split_once(COPY_MARK).unwrap_or((item_id, ""));
        Self {
            message_id,
            is_for_own_device: copy.split(COPY_MARK).next() == Some(OWN_DEVICES),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_item_id_says_which_message_it_copies_and_whose_device_gets_it() {
        let device = MemberId::from_bytes(&[7; 48]).unwrap();
        for (id, copy, is_for_own_device) in [
            ("m1", 0, false),
            ("m1", 1, false),
            ("m1#own", 0, true),
            ("m1#own", 1, true),
        ] {
            let item_id = copy_id(id, copy, &device);
            assert_eq!(
                ItemCopy::of(&item_id),
                ItemCopy {
                    message_id: "m1",
                    is_for_own_device,
                }
            );
        }
    }
}
