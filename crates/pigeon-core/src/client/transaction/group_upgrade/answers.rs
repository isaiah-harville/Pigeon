// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! What members answered to an offer. Everything is checked when an answer is
//! taken, so reading it later cannot fail, also when its KeyPackage has expired.

#[cfg(test)]
#[path = "answers_tests.rs"]
mod tests;

use crate::Error;
use crate::directory::{AccountName, DeviceGraph, LinkedDevices, PersonId};
use crate::identity::{GroupJoinMaterial, LeafSupport, MemberId};

struct Answer {
    member: MemberId,
    /// `None` for what this client says of its own person.
    material: Option<GroupJoinMaterial>,
    said: Option<DeviceGraph<()>>,
}

impl Answer {
    fn person(&self) -> Option<[u8; 32]> {
        self.said
            .as_ref()
            .map(|said| AccountName::linked(&said.first_device()).digest())
    }

    fn names(&self, device: &MemberId) -> bool {
        self.said
            .as_ref()
            .is_some_and(|said| said.current().contains(device))
    }

    fn removed(&self, device: &MemberId) -> bool {
        self.said
            .as_ref()
            .is_some_and(|said| said.is_removed(device))
    }

    fn shows(&self, device: &MemberId) -> bool {
        self.names(device)
            || self.removed(device)
                && self
                    .said
                    .as_ref()
                    .is_some_and(|said| said.shown_devices().any(|shown| shown == *device))
    }

    fn is_of_same_person(&self, other: &Self) -> bool {
        self.person().is_some() && self.person() == other.person()
    }

    /// Whether the two cannot be in one group: this one shows that `other` is or
    /// was its person's, and `other` says that it is not. A removal alone does not
    /// show that, so it can't shut out a stranger.
    fn contradicts(&self, other: &Self) -> bool {
        self.person() != other.person() && self.shows(&other.member)
    }
}

/// The answers, and what this client says of its own person, which has to fit them
/// too.
pub(super) struct Answers {
    local: MemberId,
    all: Vec<Answer>,
    /// Who answered as one of a person's devices and is known to be removed since.
    gone: Vec<MemberId>,
}

impl Answers {
    pub(super) fn read(
        local: MemberId,
        own: Option<&LinkedDevices>,
        stored: &[Vec<u8>],
    ) -> Result<Self, Error> {
        let mut all = vec![Answer {
            member: local,
            material: None,
            said: own.map(LinkedDevices::shape),
        }];
        for encoded in stored {
            let material = GroupJoinMaterial::decode(encoded)?;
            let said = material.kept_linked_devices()?;
            all.push(Answer {
                member: MemberId::of(&material.member_identity()),
                said: said.map(|said| said.word().devices),
                material: Some(material),
            });
        }
        Ok(Self {
            local,
            all,
            gone: Vec::new(),
        })
    }

    /// Takes the newest answer of a member.
    pub(super) fn take(&mut self, material: GroupJoinMaterial) -> Result<(), Error> {
        let member = MemberId::of(&material.member_identity());
        let said = material.linked_devices()?;
        let LeafSupport::Linked(person) = material.support()? else {
            return Err(Error::InvalidSignature);
        };
        let new = Answer {
            member,
            material: Some(material),
            said: said.map(|said| said.word().devices),
        };
        if new.person() != person {
            return Err(Error::InvalidSignature);
        }
        self.all.retain(|held| held.member != member);
        self.all.push(new);
        Ok(())
    }

    /// The person that `member` says it belongs to.
    pub(super) fn person_of(&self, member: &MemberId) -> Option<PersonId> {
        let said = self.find(member)?.said.as_ref()?;
        Some(AccountName::linked(&said.first_device()).person_id())
    }

    /// Whether `member` answered in a way that fits the others. Where two answers
    /// don't fit, neither counts, because nobody here can tell which one is wrong.
    pub(super) fn has(&self, member: &MemberId) -> bool {
        !self.gone.contains(member)
            && self.find(member).is_some_and(|own| {
                let mut others = self
                    .all
                    .iter()
                    .filter(|other| !self.is_removed(&other.member));
                !others.any(|other| {
                    other.contradicts(own)
                        || own.contradicts(other)
                        || own.is_of_same_person(other) && other.removed(member)
                }) && self.is_shown_with_its_person(own)
                    && !self.removes_local(own)
            })
    }

    fn removes_local(&self, own: &Answer) -> bool {
        own.removed(&self.local)
            && self
                .find(&self.local)
                .is_some_and(|local| local.is_of_same_person(own))
    }

    /// A group takes in a person's devices on one statement that names them all.
    fn is_shown_with_its_person(&self, own: &Answer) -> bool {
        let theirs = || {
            self.all
                .iter()
                .filter(|other| own.is_of_same_person(other) && !self.is_removed(&other.member))
        };
        own.said.is_none() || theirs().any(|one| theirs().all(|other| one.names(&other.member)))
    }

    /// Whether another device of the same person removed `member`. The word of one that
    /// was removed itself does not count, so of two that removed each other, neither
    /// is left out unseen. This client is never left out of the group it makes.
    pub(super) fn is_removed(&self, member: &MemberId) -> bool {
        let is_gone = |answer: &Answer| self.gone.contains(&answer.member);
        if self.gone.contains(member) {
            return true;
        }
        *member != self.local
            && self.find(member).is_some_and(|own| {
                let theirs = || {
                    self.all
                        .iter()
                        .filter(|other| own.is_of_same_person(other) && !is_gone(other))
                };
                theirs().any(|by| {
                    by.removed(member) && !theirs().any(|other| other.removed(&by.member))
                })
            })
    }

    fn find(&self, member: &MemberId) -> Option<&Answer> {
        self.all.iter().find(|answer| answer.member == *member)
    }

    pub(super) fn members(&self) -> Vec<MemberId> {
        let others = self.all.iter().map(|answer| answer.member);
        others.filter(|member| *member != self.local).collect()
    }

    pub(super) fn leave_out(&mut self, gone: Vec<MemberId>) {
        self.gone = gone;
    }

    pub(super) fn retain_members(&mut self, is_kept: impl Fn(&MemberId) -> bool) {
        self.all
            .retain(|answer| answer.member == self.local || is_kept(&answer.member));
    }

    pub(super) fn drop_invalid(
        &mut self,
        is_valid: impl Fn(&GroupJoinMaterial) -> bool,
    ) -> Vec<MemberId> {
        let answers = std::mem::take(&mut self.all);
        let is_kept = |answer: &Answer| {
            self.gone.contains(&answer.member) || answer.material.as_ref().is_none_or(&is_valid)
        };
        let (kept, dropped): (_, Vec<_>) = answers.into_iter().partition(is_kept);
        self.all = kept;
        dropped.into_iter().map(|answer| answer.member).collect()
    }

    pub(super) fn of(self, members: &[MemberId]) -> Vec<GroupJoinMaterial> {
        self.all
            .into_iter()
            .filter(|answer| members.contains(&answer.member))
            .filter_map(|answer| answer.material)
            .collect()
    }

    pub(super) fn encode(&self) -> Vec<Vec<u8>> {
        self.all
            .iter()
            .filter_map(|answer| answer.material.as_ref())
            .map(GroupJoinMaterial::encode)
            .collect()
    }
}
