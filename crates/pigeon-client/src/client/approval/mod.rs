// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Old messages for a new device, once the user approves it on an older one
//! (`docs/design/multi-device-history.md`, "Approval on an older device").
//!
//! The host's directory decides which devices are listed, so being listed gives
//! a device nothing old. The user compares a code that both devices show and
//! approves one device, by the member id MLS authenticated. Whatever this
//! module does for a device, it first checks that the device is still one of
//! the user's and came after this one.

mod handshake;
mod news;
mod state;
mod transfer;
mod withdraw;

use pigeon_core::{MemberId, Person};

pub(crate) use self::state::Approvals;
use self::state::{Answer, Asked, Request};
pub(crate) use self::transfer::{Fetch, Fetched, Job, Upload};
use super::device_code::{self, APPROVAL, Devices};
use super::{Client, ClientError, card, new_uuid, now_ms};
use crate::event::{HistoryDirection, HistoryTransfer};

/// How old the user's own device list may be when they approve a device, so one
/// they just removed is not approved from a list that still has it.
const FRESH_LIST_MS: i64 = 10 * 60 * 1000;
const NO_HISTORY: ClientError = ClientError::NotAllowed(
    "this client keeps no history; choose a history option with `use_history` first",
);

/// A newer device of this user's that asked for old messages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceApproval {
    pub device: MemberId,
    /// What the new device says it is called. Anyone who can sign in can choose
    /// it, so a host says that it is a claim.
    pub name: String,
    pub model: String,
    /// When it asked, by this device's clock.
    pub asked_at_ms: i64,
    /// What the new device shows too when the two talk to each other. `None`
    /// until it has answered; the host offers no way to approve before that.
    pub code: Option<String>,
    pub status: ApprovalStatus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApprovalStatus {
    /// The user has not answered. It never turns into an approval.
    Waiting,
    /// The user said not now. They can still approve it.
    NotNow,
    /// The user answered on another of their devices.
    AnsweredElsewhere,
}

/// The code this device shows for an older one it asked for old messages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryCode {
    pub device: MemberId,
    /// The older device's name on the device list.
    pub name: String,
    /// `None` until the older device was open and answered.
    pub code: Option<String>,
}

impl Client {
    /// Asks this user's older devices for old messages, as a device called
    /// `name` of the kind `model`. A host calls it after it turned history on
    /// and signed the user in, and may call it at every launch. Each older
    /// device then asks the user, and sends nothing unless they approve. One that
    /// never answered is asked again.
    pub fn ask_for_old_messages(&mut self, name: &str, model: &str) -> Result<(), ClientError> {
        self.require_history()?;
        self.directory.approvals.label = Some(state::Label {
            name: card::sanitize_name(name),
            model: card::sanitize_name(model),
        });
        for asked in self.directory.approvals.asked.values_mut() {
            if asked.challenge.is_none() {
                asked.asked_at_ms = 0;
            }
        }
        self.save()?;
        self.ask_older_devices()
    }

    /// The codes to show on this device while it waits for old messages, one for
    /// each older device it asked, oldest first. Empty when it has none.
    pub fn history_codes(&self) -> Result<Vec<HistoryCode>, ClientError> {
        let Some(person) = self.own_person()? else {
            return Ok(Vec::new());
        };
        let me = self.member_id();
        let mut codes = Vec::new();
        for (device, asked) in self.current_asked(&person) {
            if asked.tally.is_finished {
                continue;
            }
            let listed = person.list().and_then(|list| list.card_of(&device));
            let devices = Devices {
                purpose: &APPROVAL,
                committer: &me,
                other: &device,
            };
            codes.push(HistoryCode {
                device,
                name: card::sanitize_name(listed.map_or("", |card| card.name())),
                code: asked.challenge.map(|challenge| {
                    device_code::code(devices, &person.id(), &asked.nonce, &challenge)
                }),
            });
        }
        Ok(codes)
    }

    /// Newer devices that want old messages and were not approved here, also
    /// those the user said "not now" to.
    pub fn pending_approvals(&self) -> Result<Vec<DeviceApproval>, ClientError> {
        let Some(person) = self.own_person()? else {
            return Ok(Vec::new());
        };
        let mut approvals = Vec::new();
        for (device, request) in self.current_requests(&person) {
            let status = match request.answer {
                Answer::Waiting => ApprovalStatus::Waiting,
                Answer::NotNow => ApprovalStatus::NotNow,
                Answer::Elsewhere => ApprovalStatus::AnsweredElsewhere,
                Answer::Approved(_) => continue,
            };
            approvals.push(DeviceApproval {
                device,
                name: request.label.name.clone(),
                model: request.label.model.clone(),
                asked_at_ms: request.asked_at_ms,
                code: self.code_for(&person, &device, request),
                status,
            });
        }
        approvals.sort_by_key(|approval| approval.asked_at_ms);
        Ok(approvals)
    }

    /// The user compared the codes and says that `device` is theirs: sends it
    /// the messages this device holds. `code` is the one the prompt showed, so an
    /// approval is never for a device the user did not see. It covers this
    /// device identity alone, and ends when the device leaves the list.
    ///
    /// Fails with [`ClientError::DeviceListTooOld`] unless the host gave this
    /// user's own device list in the last ten minutes. Linked devices have no list to
    /// fetch.
    pub fn approve_history(&mut self, device: &MemberId, code: &str) -> Result<(), ClientError> {
        self.require_history()?;
        self.drop_stale_approvals()?;
        let own = self.core.own_account()?;
        let person = self.own_person()?.ok_or(NOT_ASKED)?;
        let id = key(device);
        let request = self.directory.approvals.requests.get(&id);
        let request = request.ok_or(NOT_ASKED)?;
        if matches!(request.answer, Answer::Approved(_)) {
            return Ok(());
        }
        let shown = self
            .code_for(&person, device, request)
            .ok_or(ClientError::NotAllowed(
                "that device has not answered yet; approve it once its code is here",
            ))?;
        if !device_code::is_same(&shown, code) {
            return Err(ClientError::NotAllowed(
                "that is not the code for this device now; show the user the prompt again",
            ));
        }
        if let Some(own) = own.filter(|own| !own.is_linked()) {
            let given = self.core.list_refreshed_at_ms(&own);
            if given.is_none_or(|given| given < now_ms() - FRESH_LIST_MS) {
                return Err(ClientError::DeviceListTooOld);
            }
        }
        let sending = self.start_sending()?;
        self.answer(&id, Answer::Approved(Box::new(sending)))?;
        self.tell_of_answer(&person, device)
    }

    /// "Not now", also for a device that was approved: sends it nothing, or
    /// nothing more. The device stays in [`Client::pending_approvals`]. For a
    /// device that is not the user's, call [`Client::reject_device`]. What a relay
    /// already has for the device still reaches it.
    pub fn decline_history(&mut self, device: &MemberId) -> Result<(), ClientError> {
        self.drop_stale_approvals()?;
        let id = key(device);
        if !self.directory.approvals.requests.contains_key(&id) {
            return Err(NOT_ASKED);
        }
        self.end_approval(device);
        self.answer(&id, Answer::NotNow)?;
        self.withdraw_notes()
    }

    /// How far old messages have come, to and from each device.
    pub fn history_transfers(&self) -> Result<Vec<HistoryTransfer>, ClientError> {
        let Some(person) = self.own_person()? else {
            return Ok(Vec::new());
        };
        let sending = self
            .current_requests(&person)
            .filter_map(|(device, request)| match &request.answer {
                Answer::Approved(sending) => {
                    Some((device, HistoryDirection::Sending, &sending.tally))
                }
                _ => None,
            });
        let receiving = self
            .current_asked(&person)
            .filter(|(_, asked)| asked.tally.messages > 0 || asked.tally.is_finished)
            .map(|(device, asked)| (device, HistoryDirection::Receiving, &asked.tally));
        Ok(sending
            .chain(receiving)
            .map(|(device, direction, tally)| tally.transfer(key(&device), direction))
            .collect())
    }

    fn answer(&mut self, device: &str, answer: Answer) -> Result<(), ClientError> {
        if let Some(request) = self.directory.approvals.requests.get_mut(device) {
            request.answer = answer;
        }
        self.save()
    }

    fn code_for(&self, person: &Person, device: &MemberId, request: &Request) -> Option<String> {
        let me = self.member_id();
        let devices = Devices {
            purpose: &APPROVAL,
            committer: device,
            other: &me,
        };
        request
            .nonce
            .map(|nonce| device_code::code(devices, &person.id(), &nonce, &request.challenge))
    }

    fn require_history(&self) -> Result<(), ClientError> {
        self.history().map(drop).ok_or(NO_HISTORY)
    }

    /// This user with all their devices, once the account and its list are here.
    fn own_person(&self) -> Result<Option<Person>, ClientError> {
        match self.core.own_account()? {
            Some(own) => Ok(self.core.person(&own.person_id())?),
            None => Ok(None),
        }
    }

    /// Whether this device may give old messages to `device`: both are devices
    /// of this user now, by the list and by their own word, no older device
    /// rejected either, and this one was there first.
    fn may_give_history(&self, person: &Person, device: &MemberId) -> bool {
        let me = self.member_id();
        person.speaks_through(&me) && person.speaks_through(device) && person.is_older(&me, device)
    }

    /// The requests of devices that may still get old messages. One that was
    /// taken off the list and added again is not the one that asked.
    fn current_requests<'a>(
        &'a self,
        person: &'a Person,
    ) -> impl Iterator<Item = (MemberId, &'a Request)> {
        let requests = self.directory.approvals.requests.iter();
        requests.filter_map(|(device, request)| {
            let device = member(device).ok()?;
            let is_same = added_version(person, &device) == Some(request.added_version);
            (is_same && self.may_give_history(person, &device)).then_some((device, request))
        })
    }

    /// The older devices this one asked that may still answer.
    fn current_asked<'a>(
        &'a self,
        person: &'a Person,
    ) -> impl Iterator<Item = (MemberId, &'a Asked)> {
        let me = self.member_id();
        let own = added_version(person, &me);
        let devices = person.effective_devices().into_iter();
        devices.filter_map(move |device| {
            let asked = self.directory.approvals.asked.get(&key(&device))?;
            let may_answer = person.is_older(&device, &me) && asked.own_added_version == own;
            may_answer.then_some((device, asked))
        })
    }

    /// Forgets what was agreed with a device the moment it is not one of the
    /// user's any more, so that being listed again starts over. It runs around
    /// every command, because each can bring one new list.
    pub(super) fn drop_stale_approvals(&mut self) -> Result<(), ClientError> {
        if self.directory.approvals.is_empty() {
            return Ok(());
        }
        self.withdraw_notes()?;
        let Some(person) = self.own_person()? else {
            return Ok(());
        };
        let current: Vec<_> = self
            .current_requests(&person)
            .map(|(id, _)| key(&id))
            .collect();
        let answering: Vec<_> = self
            .current_asked(&person)
            .map(|(id, _)| key(&id))
            .collect();
        let approvals = &mut self.directory.approvals;
        let left: Vec<String> = approvals.requests.keys().cloned().collect();
        let left: Vec<_> = left
            .into_iter()
            .filter(|id| !current.contains(id))
            .collect();
        let asked = approvals.asked.len();
        approvals
            .asked
            .retain(|device, _| answering.contains(device));
        if left.is_empty() && asked == approvals.asked.len() {
            return Ok(());
        }
        for device in left {
            if let Some(request) = self.directory.approvals.requests.remove(&device) {
                self.close_prompt(&device, &request);
                self.directory.approvals.end(&device, &request);
            }
        }
        self.save()?;
        self.withdraw_notes()
    }

    fn close_prompt(&mut self, device: &str, request: &Request) {
        if request.nonce.is_some() && matches!(request.answer, Answer::Waiting) {
            let closed = &mut self.directory.approvals.closed;
            closed.retain(|(_, waiting)| waiting != device);
            closed.push((format!("history-closed:{}", new_uuid()), device.to_owned()));
        }
    }
}

const NOT_ASKED: ClientError = ClientError::NotAllowed(
    "no newer device of this user with that member id asks for old messages",
);

fn added_version(person: &Person, device: &MemberId) -> Option<u64> {
    let mut devices = person.list()?.list().devices().iter();
    let listed = devices.find(|listed| listed.member_id() == *device)?;
    Some(listed.added_version)
}

fn key(device: &MemberId) -> String {
    hex::encode(device.as_bytes())
}

fn member(key: &str) -> Result<MemberId, ClientError> {
    Ok(MemberId::from_bytes(&hex::decode(key).unwrap_or_default())?)
}
