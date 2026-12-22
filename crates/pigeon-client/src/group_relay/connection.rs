// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! One group relay connection's state, without I/O: the queue of work, the
//! one request in flight, and what each relay frame means for them. Ported
//! from the app's `GroupRelayConnection` and `GroupRelayTransport.handle`.
//!
//! A live item (typing) is sent at most once, as a `signal` on a protocol 10
//! session that is authenticated when it is queued. Otherwise it is retired
//! unsent ([`Connection::take_retired`]), so it never arrives late.

use std::collections::{HashSet, VecDeque};

use super::plan::{Effect, EffectAction, Target};
use super::wire::{Candidate, ClientFrame, Entry, Receipt, ServerFrame, PROTOCOL_VERSION};

/// One request to the relay.
#[derive(Clone, Debug, PartialEq)]
pub enum Operation {
    Effect(Effect),
    /// Entries after the relay's cursor for this capability.
    FetchMessages,
    /// Moves the relay's cursor past entries the core has durably applied.
    Advance(u64),
    /// Coordinator candidates after this sequence.
    FetchCoordinator(u64),
}

impl Operation {
    /// The request's frame on a protocol 10 (`quiet_and_live`) or 9 session.
    /// A coordinator fetch the core asked for reads after
    /// `coordinator_sequence`, the group's sequence when it is sent.
    pub fn frame(&self, coordinator_sequence: u64, quiet_and_live: bool) -> ClientFrame {
        match self {
            Self::Effect(effect) => effect.action.frame(coordinator_sequence, quiet_and_live),
            // The relay reads from the later of this and its stored cursor.
            Self::FetchMessages => ClientFrame::Fetch { after_cursor: 0 },
            Self::Advance(sequence) => ClientFrame::Advance {
                sequence: *sequence,
            },
            Self::FetchCoordinator(sequence) => ClientFrame::CoordinatorFetch {
                after_sequence: *sequence,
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
    /// The relay stored this effect, or took or refused a live one:
    /// acknowledge it to the core, or hand it back with
    /// [`Connection::restore`] if that fails.
    Delivered(Effect),
    /// Another session's `signal`, on a session that has read the backlog:
    /// apply it to the core. Nothing on the relay waits for the outcome.
    Signal(Vec<u8>),
    /// The coordinator ordered this submission: apply the receipt with the
    /// submitted candidate to the core, then acknowledge the effect. If
    /// either fails, hand the effect back with [`Connection::restore`].
    Receipt {
        effect: Effect,
        receipt: Receipt,
    },
    /// Apply these coordinator candidates to the core in order, then
    /// acknowledge `fetch` when the core asked for it and call
    /// [`Connection::candidates_applied`]. If any step fails, hand `fetch`
    /// back with [`Connection::restore`].
    Candidates {
        candidates: Vec<Candidate>,
        fetch: Option<Effect>,
    },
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

/// What the relay lets an authenticated session do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    /// The group's current capability: everything it was granted.
    Full,
    /// A capability the relay replaced: coordinator fetches only, until the
    /// core applies the commit that names this device's new capability and
    /// the reconcile loop reopens the connection with it.
    CatchUp,
}

#[derive(Debug)]
pub struct Connection {
    pub target: Target,
    queue: VecDeque<Operation>,
    awaiting: Option<Operation>,
    ready: bool,
    access: Access,
    fetched_after_connect: bool,
    needs_message_fetch: bool,
    /// The last page was empty and no `wake` has come since.
    read_backlog: bool,
    needs_coordinator_fetch: bool,
    authorization: Authorization,
    quiet_and_live: bool,
    /// Live items to acknowledge to the core unsent.
    retired: Vec<Effect>,
    /// Live items sent or retired, so a later sync does not queue them again.
    spent: HashSet<String>,
}

impl Connection {
    pub fn new(target: Target, confirms_authorization: bool) -> Self {
        Self {
            target,
            queue: VecDeque::new(),
            awaiting: None,
            ready: false,
            access: Access::Full,
            fetched_after_connect: false,
            needs_message_fetch: false,
            read_backlog: false,
            needs_coordinator_fetch: false,
            authorization: Authorization {
                required: confirms_authorization,
                confirmed: false,
            },
            quiet_and_live: false,
            retired: Vec::new(),
            spent: HashSet::new(),
        }
    }

    /// The session's hello chose `protocol`.
    pub fn negotiated(&mut self, protocol: u32) {
        self.quiet_and_live = protocol >= PROTOCOL_VERSION;
    }

    /// The frame for `operation` on this session.
    pub fn frame(&self, operation: &Operation) -> ClientFrame {
        operation.frame(self.target.coordinator_sequence, self.quiet_and_live)
    }

    /// Live items retired unsent since the last call. Acknowledge each to the
    /// core as delivered.
    pub fn take_retired(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.retired)
    }

    /// Moves every queued live item to [`Connection::take_retired`].
    fn retire_live(&mut self) {
        let (live, kept) = std::mem::take(&mut self.queue)
            .into_iter()
            .partition::<VecDeque<_>, _>(
                |operation| matches!(operation, Operation::Effect(effect) if effect.is_live()),
            );
        self.queue = kept;
        for operation in live {
            if let Operation::Effect(effect) = operation {
                self.spent.insert(effect.id.clone());
                self.retired.push(effect);
            }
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
        self.spent
            .retain(|id| pending.iter().any(|effect| effect.id == *id));
        let mut resync = Resync::No;
        for effect in pending {
            if self.contains(&effect.id) || self.spent.contains(&effect.id) {
                continue;
            }
            if self.ready && matches!(effect.action, EffectAction::Register(_)) {
                resync = Resync::Handshake;
            }
            self.queue.push_back(Operation::Effect(effect));
        }
        if !self.ready {
            self.retire_live();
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

    /// The session authenticated; the first request is a message fetch, or
    /// a coordinator fetch when catching up.
    pub fn connected(&mut self, access: Access) {
        self.ready = true;
        self.access = access;
        self.fetched_after_connect = false;
        self.read_backlog = false;
    }

    pub fn catching_up(&self) -> bool {
        self.access == Access::CatchUp
    }

    /// The session ended. The request in flight goes back to the front of
    /// the queue, to be sent again on the next session; live items are
    /// retired instead.
    pub fn disconnected(&mut self) {
        self.ready = false;
        if let Some(operation) = self.awaiting.take() {
            self.queue.push_front(operation);
        }
        self.retire_live();
    }

    /// The next request to send, which becomes the one in flight, or `None`
    /// while one is in flight or before authentication. With nothing queued,
    /// a message fetch and a coordinator fetch follow a new session or a
    /// `wake`.
    pub fn next(&mut self) -> Option<Operation> {
        if !self.ready || self.awaiting.is_some() {
            return None;
        }
        if !self.quiet_and_live || self.catching_up() {
            self.retire_live();
        }
        if self.catching_up() {
            return self.next_catch_up();
        }
        if self.queue.is_empty() {
            let after_connect = !self.fetched_after_connect;
            self.fetched_after_connect = true;
            if after_connect || std::mem::take(&mut self.needs_message_fetch) {
                self.queue.push_back(Operation::FetchMessages);
            }
            if after_connect || std::mem::take(&mut self.needs_coordinator_fetch) {
                self.queue.push_back(Operation::FetchCoordinator(
                    self.target.coordinator_sequence,
                ));
            }
        }
        let operation = self.queue.pop_front()?;
        if let Operation::Effect(effect) = &operation {
            if effect.is_live() {
                self.spent.insert(effect.id.clone());
            }
        }
        self.awaiting = Some(operation.clone());
        Some(operation)
    }

    /// The next coordinator fetch of a catch-up session. Queued effects wait
    /// for a session with the current capability.
    fn next_catch_up(&mut self) -> Option<Operation> {
        let operation = if std::mem::replace(&mut self.fetched_after_connect, true) {
            let index = self
                .queue
                .iter()
                .position(|operation| matches!(operation, Operation::FetchCoordinator(_)))?;
            self.queue.remove(index)?
        } else {
            Operation::FetchCoordinator(self.target.coordinator_sequence)
        };
        self.awaiting = Some(operation.clone());
        Some(operation)
    }

    /// Reads one frame after authentication.
    pub fn on_frame(&mut self, frame: ServerFrame) -> Result<Step, Unexpected> {
        match frame {
            ServerFrame::Wake => {
                self.read_backlog = false;
                self.needs_message_fetch = true;
                self.needs_coordinator_fetch = true;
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
                        action: EffectAction::Append { .. },
                        ..
                    },
                )) if !effect.is_live() => Ok(Step::Delivered(effect)),
                other => {
                    self.awaiting = other;
                    Err(self.unexpected("appended"))
                }
            },
            // A signal comes after everything in the log. Applied before the
            // backlog, it would age out the keys of the messages it skips.
            ServerFrame::Signal { ciphertext } if self.read_backlog => Ok(Step::Signal(ciphertext)),
            ServerFrame::Signal { .. } => Ok(Step::Nothing),
            ServerFrame::Ok => match self.awaiting.take() {
                Some(Operation::Effect(
                    effect @ Effect {
                        action: EffectAction::Control(_),
                        ..
                    },
                )) => Ok(Step::Delivered(effect)),
                Some(Operation::Effect(effect)) if effect.is_live() => Ok(Step::Delivered(effect)),
                Some(Operation::Advance(_)) => Ok(Step::Nothing),
                other => {
                    self.awaiting = other;
                    Err(self.unexpected("ok"))
                }
            },
            ServerFrame::CoordinatorReceipt { receipt } => match self.awaiting.take() {
                Some(Operation::Effect(
                    effect @ Effect {
                        action: EffectAction::Submit { .. },
                        ..
                    },
                )) => Ok(Step::Receipt { effect, receipt }),
                other => {
                    self.awaiting = other;
                    Err(self.unexpected("coordinator_receipt"))
                }
            },
            ServerFrame::CoordinatorCandidates { candidates } => match self.awaiting.take() {
                Some(Operation::FetchCoordinator(_)) => Ok(Step::Candidates {
                    candidates,
                    fetch: None,
                }),
                Some(Operation::Effect(
                    effect @ Effect {
                        action: EffectAction::FetchCoordinator,
                        ..
                    },
                )) => Ok(Step::Candidates {
                    candidates,
                    fetch: Some(effect),
                }),
                other => {
                    self.awaiting = other;
                    Err(self.unexpected("coordinator_candidates"))
                }
            },
            ServerFrame::WelcomeDeposited { locator } => match self.awaiting.take() {
                Some(Operation::Effect(
                    effect @ Effect {
                        action: EffectAction::DepositWelcome { locator: sent, .. },
                        ..
                    },
                )) if sent == locator => Ok(Step::Delivered(effect)),
                other => {
                    self.awaiting = other;
                    Err(self.unexpected("welcome_deposited"))
                }
            },
            ServerFrame::Error { .. } if matches!(&self.awaiting, Some(Operation::Effect(effect)) if effect.is_live()) =>
            {
                let Some(Operation::Effect(effect)) = self.awaiting.take() else {
                    unreachable!("the guard matched a live effect");
                };
                Ok(Step::Delivered(effect))
            }
            ServerFrame::Error { message } => Err(Unexpected(format!(
                "group relay refused a request: {message}"
            ))),
            ServerFrame::CoordinatorKey { .. }
            | ServerFrame::Compatible { .. }
            | ServerFrame::Incompatible { .. }
            | ServerFrame::Challenge { .. }
            | ServerFrame::RegistrationChallenge { .. }
            | ServerFrame::Registered
            | ServerFrame::Replaced => Ok(Step::Nothing),
            ServerFrame::WelcomeDrop { .. } | ServerFrame::WelcomeMissing { .. } => {
                Err(self.unexpected(frame.kind()))
            }
        }
    }

    /// The core durably applied every entry of the last page: move the
    /// relay's cursor past the last one, then fetch the next page.
    pub fn applied(&mut self, last_sequence: Option<u64>) {
        if let Some(sequence) = last_sequence {
            self.queue.push_front(Operation::FetchMessages);
            self.queue.push_front(Operation::Advance(sequence));
        } else {
            self.read_backlog = !self.needs_message_fetch;
        }
    }

    /// The core applied every candidate of the last coordinator page: fetch
    /// the next page after its last sequence, ahead of the queue.
    pub fn candidates_applied(&mut self, last_sequence: Option<u64>) {
        if let Some(sequence) = last_sequence {
            self.queue.push_front(Operation::FetchCoordinator(sequence));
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
            Some(Operation::FetchCoordinator(_)) => "a coordinator fetch",
            Some(Operation::Effect(effect)) => match effect.action {
                EffectAction::Append { .. } if effect.is_live() => "a signal",
                EffectAction::Append { .. } => "an append",
                EffectAction::Register(_) => "a registration",
                EffectAction::Control(_) => "a capability change",
                EffectAction::Submit { .. } => "a coordinator submission",
                EffectAction::FetchCoordinator => "a coordinator fetch",
                EffectAction::DepositWelcome { .. } => "a Welcome deposit",
            },
        };
        Unexpected(format!(
            "group relay sent {frame} while this client awaited {awaiting}"
        ))
    }
}
