// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Events about approvals. Each is worked out from what this device remembers
//! and stays until the host acknowledges it, also after a restart.

use super::state::{Answer, Tally, TransferId};
use crate::client::{Client, ClientError};
use crate::event::{Event, EventBody, HistoryDirection, PersonEvent};

fn event(id: String, event: PersonEvent) -> Event {
    Event {
        id,
        body: EventBody::Person(event),
    }
}

fn short(nonce: &[u8]) -> String {
    hex::encode(&nonce[..8])
}

fn wanted_id(device: &str, challenge: &[u8]) -> String {
    format!("history-approval:{device}:{}", short(challenge))
}

fn code_id(device: &str, challenge: &[u8]) -> String {
    format!("history-code:{device}:{}", short(challenge))
}

fn progress_id(
    device: &str,
    direction: HistoryDirection,
    transfer: &TransferId,
    tally: &Tally,
) -> String {
    let (messages, is_finished) = tally.current();
    let transfer = short(transfer);
    format!("history-sync:{device}:{direction:?}:{transfer}:{messages}:{is_finished}")
}

fn is_news(tally: &Tally) -> bool {
    tally.current() != tally.reported.unwrap_or_default()
}

fn progress(
    device: &str,
    direction: HistoryDirection,
    transfer: &TransferId,
    tally: &Tally,
) -> Option<Event> {
    is_news(tally).then(|| {
        event(
            progress_id(device, direction, transfer, tally),
            PersonEvent::HistoryTransferred(tally.transfer(device.to_owned(), direction)),
        )
    })
}

impl Client {
    pub(in crate::client) fn next_approval_event(&mut self) -> Result<Option<Event>, ClientError> {
        self.drop_stale_approvals()?;
        let approvals = &self.directory.approvals;
        if let Some((id, device)) = approvals.closed.first() {
            let device = device.clone();
            return Ok(Some(event(
                id.clone(),
                PersonEvent::HistoryApprovalClosed { device },
            )));
        }
        let wanted = approvals.requests.iter().find(|(_, request)| {
            let is_waiting = matches!(request.answer, Answer::Waiting);
            is_waiting && request.nonce.is_some() && !request.is_reported
        });
        if let Some((device, request)) = wanted {
            return Ok(Some(event(
                wanted_id(device, &request.challenge),
                PersonEvent::HistoryApprovalWanted {
                    device: device.clone(),
                },
            )));
        }
        for (device, asked) in &approvals.asked {
            if let Some(challenge) = asked.challenge.filter(|_| !asked.is_code_reported) {
                return Ok(Some(event(
                    code_id(device, &challenge),
                    PersonEvent::HistoryCodeReady {
                        device: device.clone(),
                    },
                )));
            }
            if let Some(news) = progress(
                device,
                HistoryDirection::Receiving,
                &asked.transfer,
                &asked.tally,
            ) {
                return Ok(Some(news));
            }
        }
        Ok(approvals.requests.iter().find_map(|(device, request)| {
            let Answer::Approved(sending) = &request.answer else {
                return None;
            };
            progress(
                device,
                HistoryDirection::Sending,
                &sending.id,
                &sending.tally,
            )
        }))
    }

    /// Returns whether `id` named one of these events.
    pub(in crate::client) fn forget_approval_event(
        &mut self,
        id: &str,
    ) -> Result<bool, ClientError> {
        let approvals = &mut self.directory.approvals;
        let mut found = approvals.closed.iter().any(|(closed, _)| closed == id);
        approvals.closed.retain(|(closed, _)| closed != id);
        for (device, request) in &mut approvals.requests {
            if wanted_id(device, &request.challenge) == id {
                request.is_reported = true;
                found = true;
            }
            if let Answer::Approved(sending) = &mut request.answer {
                found |= report(
                    device,
                    HistoryDirection::Sending,
                    &sending.id,
                    &mut sending.tally,
                    id,
                );
            }
        }
        for (device, asked) in &mut approvals.asked {
            if asked
                .challenge
                .is_some_and(|challenge| code_id(device, &challenge) == id)
            {
                asked.is_code_reported = true;
                found = true;
            }
            found |= report(
                device,
                HistoryDirection::Receiving,
                &asked.transfer,
                &mut asked.tally,
                id,
            );
        }
        if found {
            self.save()?;
        }
        Ok(found)
    }
}

fn report(
    device: &str,
    direction: HistoryDirection,
    transfer: &TransferId,
    tally: &mut Tally,
    id: &str,
) -> bool {
    let is_this = progress_id(device, direction, transfer, tally) == id;
    if is_this {
        tally.reported = Some(tally.current());
    }
    is_this
}
