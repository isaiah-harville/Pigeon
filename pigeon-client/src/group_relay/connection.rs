// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! One group relay connection's state, without I/O: the queue of work, the
//! one request in flight, and what each relay frame means for them. Ported
//! from the app's `GroupRelayConnection` and `GroupRelayTransport.handle`.

use std::collections::VecDeque;

use super::plan::{Effect, EffectAction, Target};
use super::wire::{ClientFrame, Entry, ServerFrame};

/// One request to the relay.
#[derive(Clone, Debug, PartialEq)]
pub enum Operation {
    Effect(Effect),
    /// Entries after the relay's cursor for this capability.
    FetchMessages,
    /// Moves the relay's cursor past entries the core has durably applied.
    Advance(u64),
}

impl Operation {
    pub fn frame(&self) -> ClientFrame {
        match self {
            Self::Effect(effect) => effect.action.frame(),
            // The relay reads from the later of this and its stored cursor.
            Self::FetchMessages => ClientFrame::Fetch { after_cursor: 0 },
            Self::Advance(sequence) => ClientFrame::Advance {
                sequence: *sequence,
            },
        }
    }
}

/// What the session does with a frame after the connection read it.
#[derive(Debug, PartialEq)]
pub enum Step {
    Nothing,
    /// Apply these entries to the core in order, then call
    /// [`Connection::applied`].
    Apply(Vec<Entry>),
    /// The relay stored this effect: acknowledge it to the core, or hand it
    /// back with [`Connection::restore`] if that fails.
    Delivered(Effect),
}

/// A frame the connection did not expect: the session reconnects.
#[derive(Debug, PartialEq, Eq)]
pub struct Unexpected(pub String);

/// Whether a sync needs a new session.
#[derive(Debug, PartialEq, Eq)]
pub enum Resync {
    No,
    /// A registration arrived while the session was past its handshake. The
    /// relay accepts a registration only before authentication, so the
    /// session starts over and registers first.
    Handshake,
}

/// The confirmation a connection owes the core after authenticating, so a
/// new capability takes over from the prior one only once the relay knows it.
#[derive(Debug)]
struct Authorization {
    required: bool,
    confirmed: bool,
}

#[derive(Debug)]
pub struct Connection {
    pub target: Target,
    queue: VecDeque<Operation>,
    awaiting: Option<Operation>,
    ready: bool,
    fetched_after_connect: bool,
    needs_message_fetch: bool,
    authorization: Authorization,
}

impl Connection {
    pub fn new(target: Target, confirms_authorization: bool) -> Self {
        Self {
            target,
            queue: VecDeque::new(),
            awaiting: None,
            ready: false,
            fetched_after_connect: false,
            needs_message_fetch: false,
            authorization: Authorization {
                required: confirms_authorization,
                confirmed: false,
            },
        }
    }

    /// Applies a reconcile: `target` is the group's current target when this
    /// connection was kept, and `pending` is every effect the core still
    /// holds for it. Effects the core no longer holds leave the queue; new
    /// ones join its end.
    pub fn sync(&mut self, target: Option<Target>, pending: Vec<Effect>) -> Resync {
        if let Some(target) = target {
            self.target = target;
            self.authorization.required = true;
        }
        self.queue.retain(|operation| match operation {
            Operation::Effect(effect) => pending.iter().any(|item| item.id == effect.id),
            _ => true,
        });
        let mut resync = Resync::No;
        for effect in pending {
            if self.contains(&effect.id) {
                continue;
            }
            if self.ready && matches!(effect.action, EffectAction::Register(_)) {
                resync = Resync::Handshake;
            }
            self.queue.push_back(Operation::Effect(effect));
        }
        resync
    }

    fn contains(&self, id: &str) -> bool {
        let is = |operation: &Operation| matches!(operation, Operation::Effect(effect) if effect.id == id);
        self.awaiting.as_ref().is_some_and(is) || self.queue.iter().any(is)
    }

    /// Takes the first queued registration, to send before authenticating. It
    /// is the request in flight until [`Connection::registered`].
    pub fn take_registration(&mut self) -> Option<Effect> {
        let index = self.queue.iter().position(|operation| {
            matches!(
                operation,
                Operation::Effect(Effect {
                    action: EffectAction::Register(_),
                    ..
                })
            )
        })?;
        let Some(Operation::Effect(effect)) = self.queue.remove(index) else {
            unreachable!("the position matched an effect");
        };
        self.awaiting = Some(Operation::Effect(effect.clone()));
        Some(effect)
    }

    /// The registration taken by [`Connection::take_registration`] was
    /// acknowledged to the core.
    pub fn registered(&mut self) {
        self.awaiting = None;
    }

    pub fn needs_confirmation(&self) -> bool {
        self.authorization.required && !self.authorization.confirmed
    }

    pub fn confirmed(&mut self) {
        self.authorization.confirmed = true;
    }

    /// The session authenticated; the first request is a message fetch.
    pub fn connected(&mut self) {
        self.ready = true;
        self.fetched_after_connect = false;
    }

    /// The session ended. The request in flight goes back to the front of
    /// the queue, to be sent again on the next session.
    pub fn disconnected(&mut self) {
        self.ready = false;
        if let Some(operation) = self.awaiting.take() {
            self.queue.push_front(operation);
        }
    }

    /// The next request to send, which becomes the one in flight, or `None`
    /// while one is in flight or before authentication. With nothing queued,
    /// a fetch follows a new session or a `wake`.
    pub fn next(&mut self) -> Option<Operation> {
        if !self.ready || self.awaiting.is_some() {
            return None;
        }
        if self.queue.is_empty() {
            if !self.fetched_after_connect {
                self.fetched_after_connect = true;
                self.queue.push_back(Operation::FetchMessages);
            } else if self.needs_message_fetch {
                self.needs_message_fetch = false;
                self.queue.push_back(Operation::FetchMessages);
            }
        }
        let operation = self.queue.pop_front()?;
        self.awaiting = Some(operation.clone());
        Some(operation)
    }

    /// Reads one frame after authentication.
    pub fn on_frame(&mut self, frame: ServerFrame) -> Result<Step, Unexpected> {
        match frame {
            ServerFrame::Wake => {
                self.needs_message_fetch = true;
                Ok(Step::Nothing)
            }
            ServerFrame::Entries { entries } => match self.awaiting {
                Some(Operation::FetchMessages) => {
                    self.awaiting = None;
                    Ok(Step::Apply(entries))
                }
                _ => Err(self.unexpected("entries")),
            },
            ServerFrame::Appended { .. } => match self.awaiting.take() {
                Some(Operation::Effect(
                    effect @ Effect {
                        action: EffectAction::Append(_),
                        ..
                    },
                )) => Ok(Step::Delivered(effect)),
                other => {
                    self.awaiting = other;
                    Err(self.unexpected("appended"))
                }
            },
            ServerFrame::Ok => match self.awaiting.take() {
                Some(Operation::Effect(
                    effect @ Effect {
                        action: EffectAction::Control(_),
                        ..
                    },
                )) => Ok(Step::Delivered(effect)),
                Some(Operation::Advance(_)) => Ok(Step::Nothing),
                other => {
                    self.awaiting = other;
                    Err(self.unexpected("ok"))
                }
            },
            ServerFrame::Error { message } => Err(Unexpected(format!(
                "group relay refused a request: {message}"
            ))),
            ServerFrame::Compatible { .. }
            | ServerFrame::Incompatible { .. }
            | ServerFrame::Challenge { .. }
            | ServerFrame::RegistrationChallenge { .. }
            | ServerFrame::Registered => Ok(Step::Nothing),
        }
    }

    /// The core durably applied every entry of the last page: move the
    /// relay's cursor past the last one, then fetch the next page.
    pub fn applied(&mut self, last_sequence: Option<u64>) {
        if let Some(sequence) = last_sequence {
            self.queue.push_front(Operation::FetchMessages);
            self.queue.push_front(Operation::Advance(sequence));
        }
    }

    /// Hands back an effect the core could not acknowledge, as the request in
    /// flight, so the next session sends it again.
    pub fn restore(&mut self, effect: Effect) {
        self.awaiting = Some(Operation::Effect(effect));
    }

    fn unexpected(&self, frame: &str) -> Unexpected {
        let awaiting = match &self.awaiting {
            None => "nothing",
            Some(Operation::FetchMessages) => "a fetch",
            Some(Operation::Advance(_)) => "an advance",
            Some(Operation::Effect(effect)) => match effect.action {
                EffectAction::Append(_) => "an append",
                EffectAction::Register(_) => "a registration",
                EffectAction::Control(_) => "a capability change",
            },
        };
        Unexpected(format!(
            "group relay sent {frame} while this client awaited {awaiting}"
        ))
    }
}
