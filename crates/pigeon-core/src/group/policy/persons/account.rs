// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What a version 5 group knows of an account from its signed device lists.

use std::collections::BTreeSet;

use super::super::PolicyError;
use super::{ids_from_proto, ids_to_proto};
use crate::directory::{AccountName, GroupList, Seniority, SignerId};
use crate::identity::MemberId;
use crate::wire::{fixed, proto};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct GroupAccount {
    pub(super) name: AccountName,
    pub(super) version: u64,
    pub(super) digest: [u8; 32],
    pub(super) signer: SignerId,
    pub(super) listed: BTreeSet<MemberId>,
    pub(super) seniority: Seniority,
}

impl GroupAccount {
    /// The devices in `known` count as older than any other: whoever adds the
    /// person knows them as theirs, whatever the directory says of their age.
    pub(super) fn first(list: &GroupList, known: &BTreeSet<MemberId>) -> Self {
        let devices = list.held().list();
        let known = known.iter().copied().filter(|id| list.held().lists(id));
        Self {
            name: devices.account().clone(),
            version: devices.version(),
            digest: list.held().digest(),
            signer: list.signer(),
            listed: listed(list),
            seniority: Seniority::first(devices, known),
        }
    }

    pub(super) fn take(&mut self, list: &GroupList) -> Result<(), PolicyError> {
        let next = list.held().list();
        let is_same = list.held().digest() == self.digest;
        match (is_same, list.signer() == self.signer) {
            (true, _) => {
                self.signer = list.signer();
                return Ok(());
            }
            _ if next.version() > self.version => self.seniority.take(next, self.version),
            (false, false) => self.seniority.start_versions_over(next),
            _ => return Err(PolicyError::StaleDeviceList),
        }
        self.version = next.version();
        self.digest = list.held().digest();
        self.signer = list.signer();
        self.listed = listed(list);
        Ok(())
    }

    pub(super) fn effective(&self) -> Vec<MemberId> {
        self.seniority.effective(self.listed.iter().copied())
    }

    pub(super) fn to_proto(&self) -> proto::GroupAccount {
        proto::GroupAccount {
            account: self.name.account().to_owned(),
            list_version: self.version,
            list_digest: self.digest.to_vec(),
            signer_id: self.signer.to_vec(),
            listed_ids: ids_to_proto(&self.listed),
            seen_offset: self.seniority.offset,
            seen: self.seniority.seen_to_proto(),
            rejections: self.seniority.rejections_to_proto(),
        }
    }

    pub(super) fn from_proto(
        directory: &str,
        account: &proto::GroupAccount,
    ) -> Result<Self, PolicyError> {
        Ok(Self {
            name: AccountName::new(directory, &account.account)
                .map_err(|_| PolicyError::Malformed)?,
            version: account.list_version,
            digest: fixed(&account.list_digest, PolicyError::Malformed)?,
            signer: fixed(&account.signer_id, PolicyError::Malformed)?,
            listed: ids_from_proto(&account.listed_ids)?,
            seniority: Seniority::from_proto(
                &account.seen,
                &account.rejections,
                account.seen_offset,
            )
            .map_err(|_| PolicyError::Malformed)?,
        })
    }
}

fn listed(list: &GroupList) -> BTreeSet<MemberId> {
    let devices = list.held().list().devices().iter();
    devices.map(|device| device.member_id()).collect()
}
