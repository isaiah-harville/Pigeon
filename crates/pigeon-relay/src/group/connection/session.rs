// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use std::sync::atomic::Ordering;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use rand::RngCore;
use sha2::{Digest, Sha256};

use super::authentication;
use super::delivery::{
    batch_candidates, batch_entries, capacity_error, generic_error, malformed_error, ok_or_error,
    prune_subscribers, push_scope, remove_subscriber, wake_and_push_readers,
};
use super::live::{self, protocol_10_required};
use super::welcome_drop::{self, WelcomeFetches};
use super::ConnectionState;
use crate::clock::now;
use crate::coordinator::protocol::CandidateWire;
use crate::group::protocol::{
    decode_capability, decode_public_key, gate_group_message, registration_transcript,
    verify_admission_solution, verify_registration, GroupClientMsg, GroupEntryWire,
    GroupProtocolGate, GroupServerMsg, GROUP_SIGNAL_PROTOCOL_VERSION,
};
use crate::group::store::{GroupCapability, StoreError};
use crate::group::RegistrationAttempts;
use crate::limits::MAX_GROUP_FRAME_BYTES;
use crate::push;
use crate::signal::SignalBudget;
use crate::socket::outbound::{Closed, Outbox};
use crate::socket::{Socket, Upgraded};
use crate::source::Source;

/// One connection's protocol state.
struct Session {
    state: ConnectionState,
    source: Source,
    connection_id: u64,
    outbox: Outbox,
    negotiated: Option<u32>,
    signals: SignalBudget,
    pending: authentication::Pending,
    authenticated: Option<GroupCapability>,
    registration_attempts: RegistrationAttempts,
    registration_challenge: Option<([u8; 32], [u8; 32], u64)>,
    welcome_fetches: WelcomeFetches,
}

pub(super) async fn handle_socket(socket: Upgraded, state: ConnectionState, source: Source) {
    let connection_id = state.connection_ids.fetch_add(1, Ordering::Relaxed);
    let (mut socket, outbox) = Socket::split(socket);
    let mut session = Session {
        state,
        source,
        connection_id,
        outbox,
        negotiated: None,
        signals: SignalBudget::default(),
        pending: None,
        authenticated: None,
        registration_attempts: RegistrationAttempts::default(),
        registration_challenge: None,
        welcome_fetches: WelcomeFetches::default(),
    };
    while let Some(text) = socket.next_text(session.authenticated.is_some()).await {
        if session.answer(&text).await.is_err() {
            break;
        }
    }
    remove_subscriber(
        &session.state,
        session.authenticated.as_ref(),
        connection_id,
    );
}

/// Whether the reply can be as large as a group frame.
fn answers_with_a_page(message: &GroupClientMsg) -> bool {
    matches!(
        message,
        GroupClientMsg::Fetch { .. }
            | GroupClientMsg::CoordinatorFetch { .. }
            | GroupClientMsg::FetchWelcome { .. }
    )
}

impl Session {
    async fn answer(&mut self, text: &str) -> Result<(), Closed> {
        let gated = match serde_json::from_str::<GroupClientMsg>(text) {
            Ok(message) => gate_group_message(message, &mut self.negotiated),
            Err(_) => GroupProtocolGate::Reply(malformed_error()),
        };
        let message = match gated {
            GroupProtocolGate::Proceed(message) => message,
            GroupProtocolGate::Reply(response) => return self.outbox.send(&response).await,
        };
        if answers_with_a_page(&message) {
            let room = self.outbox.reserve(MAX_GROUP_FRAME_BYTES).await?;
            let response = self.handle(message);
            self.outbox.send_in(room, &response).await?;
        } else {
            let response = self.handle(message);
            self.outbox.send(&response).await?;
        }
        if let Some(capability) = self.authenticated.as_ref() {
            let mut store = self.state.service.store.lock().unwrap();
            if store.can_read(capability) || store.can_append(capability) {
                store.touch(capability.coordination_id, now());
            }
        }
        Ok(())
    }

    fn handle(&mut self, message: GroupClientMsg) -> GroupServerMsg {
        let Self {
            state,
            source,
            connection_id,
            outbox,
            negotiated,
            signals,
            pending,
            authenticated,
            registration_attempts,
            registration_challenge,
            welcome_fetches,
        } = self;
        match message {
            GroupClientMsg::Register {
                coordination_id,
                authorization_generation,
                permanent_controller_public_key,
                capabilities,
                signature,
                admission_solution,
            } => {
                if !registration_attempts.admit() {
                    return generic_error();
                }
                let result = verify_registration(
                    &coordination_id,
                    authorization_generation,
                    &permanent_controller_public_key,
                    &capabilities,
                    &signature,
                )
                .and_then(|registration| {
                    let now = now();
                    let existing = state
                        .service
                        .store
                        .lock()
                        .unwrap()
                        .contains_group(&registration.coordination_id);
                    if !existing {
                        let transcript = registration_transcript(
                            registration.coordination_id,
                            registration.authorization_generation,
                            registration.permanent_controller_public_key,
                            &registration.capabilities,
                        );
                        let digest: [u8; 32] = Sha256::digest(&transcript).into();
                        let verified = admission_solution
                            .as_deref()
                            .and_then(|encoded| B64.decode(encoded).ok())
                            .and_then(|bytes| <[u8; 8]>::try_from(bytes).ok())
                            .is_some_and(|solution| {
                                registration_challenge.take().is_some_and(
                                    |(nonce, expected_digest, issued_at)| {
                                        expected_digest == digest
                                            && now.saturating_sub(issued_at) < 60
                                            && verify_admission_solution(
                                                &nonce,
                                                &transcript,
                                                &solution,
                                                state.admission_difficulty,
                                            )
                                    },
                                )
                            });
                        if !verified {
                            if admission_solution.is_some() {
                                return Err(StoreError::Unauthorized);
                            }
                            let mut nonce = [0_u8; 32];
                            rand::thread_rng().fill_bytes(&mut nonce);
                            *registration_challenge = Some((nonce, digest, now));
                            return Ok(GroupServerMsg::RegistrationChallenge {
                                nonce: B64.encode(nonce),
                                difficulty: state.admission_difficulty,
                            });
                        }
                    }
                    let mut store = state.service.store.lock().unwrap();
                    if !store.contains_group(&registration.coordination_id)
                        && !(source.admit_registration()
                            && source.admit(&[store.group_demand()])
                            && state
                                .service
                                .registration_admission
                                .lock()
                                .unwrap()
                                .admit(now))
                    {
                        return Err(StoreError::AtCapacity);
                    }
                    store.register_at(registration, now)?;
                    Ok(GroupServerMsg::Registered)
                });
                match result {
                    Ok(response) => response,
                    Err(StoreError::AtCapacity) => capacity_error(),
                    Err(_) => generic_error(),
                }
            }
            GroupClientMsg::Authenticate {
                coordination_id,
                capability_id,
            } => authentication::challenge(state, pending, &coordination_id, &capability_id),
            GroupClientMsg::Auth { signature } => authentication::answer(
                state,
                *connection_id,
                outbox,
                pending,
                authenticated,
                &signature,
                *negotiated >= Some(GROUP_SIGNAL_PROTOCOL_VERSION),
            ),
            GroupClientMsg::Append { ciphertext, quiet } => {
                if quiet.is_some() && *negotiated < Some(GROUP_SIGNAL_PROTOCOL_VERSION) {
                    return protocol_10_required();
                }
                let Some(capability) = authenticated.as_ref() else {
                    return generic_error();
                };
                live::append(state, source, capability, &ciphertext, quiet == Some(true))
            }
            GroupClientMsg::Signal { ciphertext } => {
                if *negotiated < Some(GROUP_SIGNAL_PROTOCOL_VERSION) {
                    protocol_10_required()
                } else {
                    live::signal(
                        state,
                        *connection_id,
                        authenticated.as_ref(),
                        signals,
                        &ciphertext,
                    )
                }
            }
            GroupClientMsg::Fetch { after_cursor } => {
                let Some(capability) = authenticated.as_ref() else {
                    return generic_error();
                };
                match state
                    .service
                    .store
                    .lock()
                    .unwrap()
                    .fetch(capability, after_cursor)
                {
                    Ok(entries) => batch_entries(
                        entries
                            .into_iter()
                            .map(|entry| GroupEntryWire {
                                sequence: entry.sequence,
                                ciphertext: B64.encode(entry.ciphertext),
                                timestamp: entry.timestamp,
                            })
                            .collect(),
                    )
                    .unwrap_or_else(|_| generic_error()),
                    Err(_) => generic_error(),
                }
            }
            GroupClientMsg::Advance { sequence } => {
                let result = authenticated.as_ref().map_or(Err(()), |capability| {
                    state
                        .service
                        .store
                        .lock()
                        .unwrap()
                        .advance(capability, sequence)
                        .map_err(|_| ())
                });
                ok_or_error(result)
            }
            GroupClientMsg::ReplaceCapabilities {
                expected_generation,
                new_generation,
                permanent_controller_public_key,
                capabilities,
            } => {
                let result = authenticated.as_ref().map_or(Err(()), |controller| {
                    let permanent_controller_public_key =
                        decode_public_key(&permanent_controller_public_key).map_err(|_| ())?;
                    let capabilities = capabilities
                        .iter()
                        .map(decode_capability)
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(|_| ())?;
                    state
                        .service
                        .store
                        .lock()
                        .unwrap()
                        .replace_capabilities(
                            controller,
                            expected_generation,
                            new_generation,
                            permanent_controller_public_key,
                            capabilities,
                            now(),
                        )
                        .map_err(|_| ())
                });
                if result.is_ok() {
                    if let Some(capability) = authenticated.as_ref() {
                        prune_subscribers(state, capability.coordination_id);
                    }
                }
                ok_or_error(result)
            }
            GroupClientMsg::RevokeGroup {
                expected_generation,
            } => {
                let result = authenticated.as_ref().map_or(Err(()), |controller| {
                    state
                        .service
                        .store
                        .lock()
                        .unwrap()
                        .revoke_group(controller, expected_generation, now())
                        .map_err(|_| ())
                });
                if result.is_ok() {
                    if let Some(capability) = authenticated.as_ref() {
                        wake_and_push_readers(state, capability.coordination_id);
                    }
                }
                ok_or_error(result)
            }
            GroupClientMsg::RegisterPush { token } => {
                let result = authenticated.as_ref().is_some_and(|capability| {
                    state.service.store.lock().unwrap().can_read(capability)
                        && state.push.enabled()
                        && push::is_valid_token(&token)
                        && state.push.register(
                            source,
                            &push_scope(capability.coordination_id, capability.capability_id),
                            token,
                            now(),
                        )
                });
                if result {
                    GroupServerMsg::Ok
                } else {
                    generic_error()
                }
            }
            GroupClientMsg::UnregisterPush { token } => {
                if let Some(capability) = authenticated.as_ref() {
                    state.push.unregister(
                        &push_scope(capability.coordination_id, capability.capability_id),
                        &token,
                    );
                    GroupServerMsg::Ok
                } else {
                    generic_error()
                }
            }
            GroupClientMsg::CoordinatorKey => {
                let public_key = state.coordinator.store.lock().unwrap().public_key();
                GroupServerMsg::CoordinatorKey {
                    public_key: hex::encode(public_key.as_bytes()),
                }
            }
            GroupClientMsg::CoordinatorSubmit {
                claimed_base_epoch,
                candidate,
            } => {
                let Some(capability) = authenticated.as_ref() else {
                    return generic_error();
                };
                if !state.service.store.lock().unwrap().can_append(capability) {
                    return generic_error();
                }
                let result = B64.decode(candidate).map_err(|_| ()).and_then(|candidate| {
                    if candidate.is_empty() {
                        return Err(());
                    }
                    state
                        .service
                        .store
                        .lock()
                        .unwrap()
                        .mark_coordinator_activity(&capability.coordination_id);
                    let mut coordinator = state.coordinator.store.lock().unwrap();
                    if !source.admit(&[coordinator.demand(candidate.len())]) {
                        return Err(());
                    }
                    coordinator
                        .submit(
                            capability.coordination_id,
                            capability.capability_id,
                            claimed_base_epoch,
                            candidate,
                            now(),
                        )
                        .map_err(|_| ())
                });
                match result {
                    Ok(receipt) => {
                        wake_and_push_readers(state, capability.coordination_id);
                        GroupServerMsg::CoordinatorReceipt {
                            receipt: receipt.into(),
                        }
                    }
                    Err(()) => generic_error(),
                }
            }
            GroupClientMsg::CoordinatorFetch { after_sequence } => {
                let Some(capability) = authenticated.as_ref() else {
                    return generic_error();
                };
                if !state
                    .service
                    .store
                    .lock()
                    .unwrap()
                    .can_read_coordinator(capability, now())
                {
                    return generic_error();
                }
                let candidates = state
                    .coordinator
                    .store
                    .lock()
                    .unwrap()
                    .fetch(capability.coordination_id, after_sequence)
                    .into_iter()
                    .map(CandidateWire::from)
                    .collect();
                batch_candidates(candidates).unwrap_or_else(|_| generic_error())
            }
            GroupClientMsg::DepositWelcome {
                locator,
                welcome,
                readers,
            } => welcome_drop::deposit(
                state,
                source,
                authenticated.as_ref(),
                &locator,
                &welcome,
                readers,
            ),
            GroupClientMsg::FetchWelcome { locator } => {
                welcome_drop::fetch(state, welcome_fetches, &locator)
            }
            GroupClientMsg::Hello { .. } => unreachable!("hello handled by protocol gate"),
        }
    }
}
