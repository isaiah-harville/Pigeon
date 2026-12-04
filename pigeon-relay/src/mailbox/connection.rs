// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use axum::extract::ws::{WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, FromRef, State};
use axum::http::HeaderMap;
use axum::response::IntoResponse;
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use rand::RngCore;

use super::protocol::{gate_protocol_message, ClientMsg, ProtocolGate, ServerMsg};
use super::store::{parse_address, PUBKEY_LEN};
use super::{is_valid_request_id, register_push, send_error, verify_ownership, Service};
use crate::app::AppState;
use crate::invite;
use crate::push::PushRegistry;
use crate::socket::{Socket, SocketLimits};

const MAX_MESSAGE_BYTES: usize = 512 * 1024;

#[derive(Clone)]
pub struct ConnectionState {
    service: Service,
    push: Arc<PushRegistry>,
    message_ids: Arc<AtomicU64>,
    invite: invite::Service,
    sockets: SocketLimits,
}

impl FromRef<AppState> for ConnectionState {
    fn from_ref(state: &AppState) -> Self {
        Self {
            service: state.mailbox.clone(),
            push: state.push.clone(),
            message_ids: state.connection_ids.clone(),
            invite: state.invite.clone(),
            sockets: state.sockets.clone(),
        }
    }
}

/// A mailbox the connection has claimed. `address` is `mailbox` decoded once,
/// when the subscribe request is validated.
struct Subscription {
    mailbox: String,
    address: [u8; PUBKEY_LEN],
    invite: bool,
}

struct PendingChallenge {
    subscription: Subscription,
    nonce: Vec<u8>,
}

pub async fn ws_handler(
    ws: WebSocketUpgrade,
    State(state): State<ConnectionState>,
    connection: Option<ConnectInfo<SocketAddr>>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let sockets = state.sockets.clone();
    sockets.upgrade(
        ws,
        connection,
        &headers,
        MAX_MESSAGE_BYTES,
        move |socket, peer_ip| handle_socket(socket, state, peer_ip),
    )
}

async fn handle_socket(socket: WebSocket, state: ConnectionState, peer_ip: IpAddr) {
    let conn_id = state.message_ids.fetch_add(1, Ordering::Relaxed);
    let (mut socket, tx) = Socket::split::<ServerMsg>(socket);

    let mut pending_challenge: Option<PendingChallenge> = None;
    let mut authenticated: Option<Subscription> = None;
    let mut negotiated = false;
    let mut selected_version = 0;

    while let Some(text) = socket.next_text(authenticated.is_some()).await {
        let Ok(cmsg) = serde_json::from_str::<ClientMsg>(&text) else {
            send_error(&tx, "malformed message", None);
            continue;
        };

        let cmsg = match gate_protocol_message(cmsg, &mut negotiated) {
            ProtocolGate::Reply(response) => {
                if let ServerMsg::Compatible {
                    protocol_version, ..
                } = &response
                {
                    selected_version = *protocol_version;
                }
                let _ = tx.try_send(response);
                continue;
            }
            ProtocolGate::Proceed(message) => message,
        };

        let is_invite_subscribe = matches!(&cmsg, ClientMsg::InviteSubscribe { .. });
        match cmsg {
            ClientMsg::Publish {
                recipient,
                ciphertext,
                request_id,
            } => {
                state.service.publish(
                    &state.message_ids,
                    &state.push,
                    &tx,
                    recipient,
                    ciphertext,
                    request_id,
                );
            }
            ClientMsg::InvitePublish {
                recipient,
                ciphertext,
                request_id,
            } => {
                if !state.sockets.admission.admit_invite(peer_ip) {
                    send_error(&tx, "invite publish rate exceeded", request_id);
                    continue;
                }
                if selected_version < 3 {
                    send_error(&tx, "protocol version 3 required", request_id);
                    continue;
                }
                if !is_valid_request_id(request_id.as_deref()) {
                    send_error(&tx, "invalid request id", None);
                    continue;
                }
                let Some(mailbox) = parse_address(&recipient) else {
                    send_error(&tx, "invalid recipient", request_id);
                    continue;
                };
                match state
                    .invite
                    .deposit(mailbox, ciphertext, crate::clock::now())
                {
                    Ok(id) => {
                        let _ = tx.try_send(ServerMsg::Published { id, request_id });
                    }
                    Err(invite::StoreError::AtCapacity) => {
                        send_error(&tx, "relay at capacity", request_id);
                    }
                    Err(invite::StoreError::InvalidCiphertext) => {
                        send_error(&tx, "invalid ciphertext", request_id);
                    }
                }
            }
            ClientMsg::Subscribe { mailbox } | ClientMsg::InviteSubscribe { mailbox } => {
                let invite = is_invite_subscribe;
                if invite && selected_version < 3 {
                    send_error(&tx, "protocol version 3 required", None);
                    continue;
                }
                let Some(address) = parse_address(&mailbox) else {
                    send_error(&tx, "invalid mailbox", None);
                    continue;
                };
                let mut nonce = vec![0u8; 32];
                rand::thread_rng().fill_bytes(&mut nonce);
                let _ = tx.try_send(ServerMsg::Challenge {
                    nonce: B64.encode(&nonce),
                });
                pending_challenge = Some(PendingChallenge {
                    subscription: Subscription {
                        mailbox,
                        address,
                        invite,
                    },
                    nonce,
                });
            }
            ClientMsg::Auth { signature } => {
                let Some(PendingChallenge {
                    subscription,
                    nonce,
                }) = pending_challenge.take()
                else {
                    send_error(&tx, "subscribe first", None);
                    continue;
                };
                if !verify_ownership(&subscription.mailbox, &nonce, &signature) {
                    send_error(&tx, "authentication failed", None);
                    continue;
                }
                if subscription.invite
                    && !state
                        .invite
                        .subscribe(subscription.address, conn_id, tx.clone())
                {
                    send_error(&tx, "invite subscriber capacity", None);
                    continue;
                }
                if let Some(previous) = &authenticated {
                    if previous.invite
                        && (!subscription.invite || previous.mailbox != subscription.mailbox)
                    {
                        state.invite.unsubscribe(previous.address, conn_id);
                    } else if subscription.invite {
                        state.service.remove_subscriber(&previous.mailbox, conn_id);
                    }
                }
                if !subscription.invite {
                    let previous_pairwise = authenticated
                        .as_ref()
                        .filter(|previous| !previous.invite)
                        .map(|previous| previous.mailbox.as_str());
                    state.service.switch_subscription(
                        previous_pairwise,
                        &subscription.mailbox,
                        conn_id,
                        tx.clone(),
                    );
                    let _ = tx.try_send(ServerMsg::Ok {
                        detail: "authenticated".into(),
                    });
                    let service = state.service.clone();
                    let backlog_mailbox = subscription.mailbox.clone();
                    let backlog_tx = tx.clone();
                    tokio::spawn(async move {
                        service.flush_queue(&backlog_mailbox, &backlog_tx).await;
                    });
                }
                authenticated = Some(subscription);
            }
            ClientMsg::Ack { id } => match &authenticated {
                Some(subscription) if subscription.invite => {
                    state.invite.ack(subscription.address, &id).unwrap();
                }
                Some(subscription) => state.service.ack(&subscription.mailbox, &id),
                None => send_error(&tx, "not authenticated", None),
            },
            ClientMsg::RegisterPush { token } => {
                register_push(
                    &state.push,
                    &tx,
                    authenticated.as_ref().map(|s| s.mailbox.as_str()),
                    authenticated.as_ref().is_some_and(|s| s.invite),
                    token,
                );
            }
            ClientMsg::UnregisterPush { token } => match &authenticated {
                Some(subscription) if subscription.invite => {
                    send_error(&tx, "invite push not supported", None);
                }
                Some(subscription) => {
                    state.push.unregister(&subscription.mailbox, &token);
                    let _ = tx.try_send(ServerMsg::Ok {
                        detail: "push unregistered".into(),
                    });
                }
                None => send_error(&tx, "not authenticated", None),
            },
            ClientMsg::Hello { .. } => unreachable!("hello handled by protocol gate"),
        }
    }

    if let Some(subscription) = authenticated {
        if subscription.invite {
            state.invite.unsubscribe(subscription.address, conn_id);
        } else {
            state
                .service
                .remove_subscriber(&subscription.mailbox, conn_id);
        }
    }
}
