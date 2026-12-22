// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::{ConnectInfo, FromRef, Request, State};
use axum::response::IntoResponse;
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use rand::RngCore;

use super::protocol::{
    gate_protocol_message, ClientMsg, Delivery, ProtocolGate, ServerMsg, DELIVERY_PROTOCOL_VERSION,
};
use super::store::{parse_address, ADDRESS_BYTES};
use super::{
    error, is_valid_request_id, register_push, unregister_push, verify_ownership, Publication,
    Service,
};
use crate::app::AppState;
use crate::invite;
use crate::limits::MAX_MAILBOX_FRAME_BYTES;
use crate::push::PushRegistry;
use crate::signal::SignalBudget;
use crate::socket::outbound::Outbox;
use crate::socket::{FrameLimits, Socket, SocketLimits, Upgraded};
use crate::source::Source;

/// Publishing is anonymous, so a mailbox socket needs the same limit before
/// and after it authenticates.
fn mailbox_frames(idle: Duration) -> FrameLimits {
    FrameLimits {
        before_auth: MAX_MAILBOX_FRAME_BYTES,
        after_auth: MAX_MAILBOX_FRAME_BYTES,
        idle: Some(idle),
    }
}

#[derive(Clone)]
pub struct ConnectionState {
    service: Service,
    push: Arc<PushRegistry>,
    connection_ids: Arc<AtomicU64>,
    invite: invite::Service,
    sockets: SocketLimits,
    idle: Duration,
}

impl FromRef<AppState> for ConnectionState {
    fn from_ref(state: &AppState) -> Self {
        Self {
            service: state.mailbox.clone(),
            push: state.push.clone(),
            connection_ids: state.connection_ids.clone(),
            invite: state.invite.clone(),
            sockets: state.sockets.clone(),
            idle: state.mailbox_idle,
        }
    }
}

/// A mailbox the connection has claimed. `address` is `mailbox` decoded once,
/// when the subscribe request is validated.
struct Subscription {
    mailbox: String,
    address: [u8; ADDRESS_BYTES],
    invite: bool,
}

struct PendingChallenge {
    subscription: Subscription,
    nonce: [u8; 32],
}

pub async fn ws_handler(
    State(state): State<ConnectionState>,
    connection: Option<ConnectInfo<SocketAddr>>,
    request: Request,
) -> impl IntoResponse {
    let sockets = state.sockets.clone();
    sockets.upgrade(
        request,
        connection,
        mailbox_frames(state.idle),
        move |socket, source| handle_socket(socket, state, source),
    )
}

/// One connection's protocol state.
struct Session {
    state: ConnectionState,
    source: Source,
    conn_id: u64,
    outbox: Outbox,
    negotiated: Option<u32>,
    signals: SignalBudget,
    pending_challenge: Option<PendingChallenge>,
    authenticated: Option<Subscription>,
}

async fn handle_socket(socket: Upgraded, state: ConnectionState, source: Source) {
    let conn_id = state.connection_ids.fetch_add(1, Ordering::Relaxed);
    let (mut socket, outbox) = Socket::split(socket);
    let mut session = Session {
        state,
        source,
        conn_id,
        outbox,
        negotiated: None,
        signals: SignalBudget::default(),
        pending_challenge: None,
        authenticated: None,
    };
    while let Some(text) = socket.next_text(session.authenticated.is_some()).await {
        let reply = match serde_json::from_str::<ClientMsg>(&text) {
            Err(_) => Some(error("malformed message", None)),
            Ok(message) => match gate_protocol_message(message, &mut session.negotiated) {
                ProtocolGate::Reply(reply) => Some(reply),
                ProtocolGate::Proceed(message) => session.handle(message).await,
            },
        };
        if let Some(reply) = reply {
            if session.outbox.send(&reply).await.is_err() {
                break;
            }
        }
    }
    session.leave_mailbox();
}

impl Session {
    async fn handle(&mut self, message: ClientMsg) -> Option<ServerMsg> {
        match message {
            ClientMsg::Publish {
                recipient,
                ciphertext,
                request_id,
                delivery,
            } => Some(self.publish(Publication {
                recipient,
                ciphertext,
                request_id,
                delivery,
            })),
            ClientMsg::InvitePublish {
                recipient,
                ciphertext,
                request_id,
            } => Some(self.publish_invite(&recipient, ciphertext, request_id)),
            ClientMsg::Subscribe { mailbox } => Some(self.challenge(mailbox, false)),
            ClientMsg::InviteSubscribe { mailbox } => Some(self.challenge(mailbox, true)),
            ClientMsg::Auth {
                public_key,
                signature,
            } => self.authenticate(&public_key, &signature).await,
            ClientMsg::Ack { id } => match &self.authenticated {
                Some(subscription) if subscription.invite => {
                    self.state.invite.ack(subscription.address, &id);
                    None
                }
                Some(subscription) => {
                    self.state.service.ack(&subscription.mailbox, &id);
                    None
                }
                None => Some(error("not authenticated", None)),
            },
            ClientMsg::RegisterPush { token } => Some(register_push(
                &self.state.push,
                &self.source,
                self.authenticated.as_ref().map(|s| s.mailbox.as_str()),
                self.authenticated.as_ref().is_some_and(|s| s.invite),
                token,
            )),
            ClientMsg::UnregisterPush { token } => Some(unregister_push(
                &self.state.push,
                self.authenticated.as_ref().map(|s| s.mailbox.as_str()),
                self.authenticated.as_ref().is_some_and(|s| s.invite),
                &token,
            )),
            ClientMsg::Hello { .. } => unreachable!("hello handled by protocol gate"),
        }
    }

    fn publish(&mut self, publication: Publication) -> ServerMsg {
        if !is_valid_request_id(publication.request_id.as_deref()) {
            return error("invalid request id", None);
        }
        if publication.delivery.is_some() && self.negotiated < Some(DELIVERY_PROTOCOL_VERSION) {
            return error(
                "delivery requires mailbox protocol 6",
                publication.request_id,
            );
        }
        if publication.delivery == Some(Delivery::Live) && !self.signals.admit(Instant::now()) {
            return error("live publish rate exceeded", publication.request_id);
        }
        self.state
            .service
            .publish(&self.source, &self.state.push, publication)
    }

    fn publish_invite(
        &self,
        recipient: &str,
        ciphertext: String,
        request_id: Option<String>,
    ) -> ServerMsg {
        if !self.source.admit_invite() {
            return error("invite publish rate exceeded", request_id);
        }
        if !is_valid_request_id(request_id.as_deref()) {
            return error("invalid request id", None);
        }
        let Some(mailbox) = parse_address(recipient) else {
            return error("invalid recipient", request_id);
        };
        match self
            .state
            .invite
            .deposit(&self.source, mailbox, ciphertext, crate::clock::now())
        {
            Ok(id) => ServerMsg::Published { id, request_id },
            Err(invite::StoreError::AtCapacity) => error("relay at capacity", request_id),
            Err(invite::StoreError::InvalidCiphertext) => error("invalid ciphertext", request_id),
        }
    }

    fn challenge(&mut self, mailbox: String, invite: bool) -> ServerMsg {
        let Some(address) = parse_address(&mailbox) else {
            return error("invalid mailbox", None);
        };
        // Uppercase hex names the same mailbox.
        let mailbox = hex::encode(address);
        let mut nonce = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut nonce);
        self.pending_challenge = Some(PendingChallenge {
            subscription: Subscription {
                mailbox,
                address,
                invite,
            },
            nonce,
        });
        ServerMsg::Challenge {
            nonce: B64.encode(nonce),
        }
    }

    /// Checks the answer to the pending challenge, then sends `ok` followed by
    /// the mailbox's mail.
    async fn authenticate(&mut self, public_key: &str, signature: &str) -> Option<ServerMsg> {
        let Some(PendingChallenge {
            subscription,
            nonce,
        }) = self.pending_challenge.take()
        else {
            return Some(error("subscribe first", None));
        };
        if !verify_ownership(&subscription.address, public_key, &nonce, signature) {
            return Some(error("authentication failed", None));
        }
        self.leave_mailbox();
        let outbox = self.outbox.clone();
        let authenticated = ServerMsg::Ok {
            detail: "authenticated".into(),
        };
        if subscription.invite {
            let invite = self.state.invite.clone();
            let address = subscription.address;
            let new_mail = invite.subscribe(address, self.conn_id, outbox.clone());
            self.outbox.send(&authenticated).await.ok()?;
            tokio::spawn(async move { invite.deliver(address, outbox, new_mail).await });
        } else {
            let service = self.state.service.clone();
            let mailbox = subscription.mailbox.clone();
            let signals = self.negotiated >= Some(DELIVERY_PROTOCOL_VERSION);
            let new_mail = service.subscribe(&mailbox, self.conn_id, outbox.clone(), signals);
            self.outbox.send(&authenticated).await.ok()?;
            tokio::spawn(async move { service.deliver(&mailbox, outbox, new_mail).await });
        }
        self.authenticated = Some(subscription);
        None
    }

    fn leave_mailbox(&mut self) {
        match self.authenticated.take() {
            Some(left) if left.invite => self.state.invite.unsubscribe(left.address, self.conn_id),
            Some(left) => self
                .state
                .service
                .remove_subscriber(&left.mailbox, self.conn_id),
            None => {}
        }
    }
}
