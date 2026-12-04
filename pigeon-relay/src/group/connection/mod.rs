// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use std::net::SocketAddr;
use std::sync::atomic::AtomicU64;
use std::sync::Arc;

use axum::extract::ws::WebSocketUpgrade;
use axum::extract::{ConnectInfo, FromRef, State};
use axum::http::HeaderMap;
use axum::response::IntoResponse;

use self::session::handle_socket;
use super::protocol::MAX_GROUP_FRAME_BYTES;
use super::Service;
use crate::app::AppState;
use crate::coordinator;
use crate::push::PushRegistry;
use crate::socket::SocketLimits;

mod delivery;
mod session;

#[derive(Clone)]
pub struct ConnectionState {
    service: Service,
    coordinator: coordinator::Service,
    push: Arc<PushRegistry>,
    connection_ids: Arc<AtomicU64>,
    admission_difficulty: u8,
    sockets: SocketLimits,
}

impl FromRef<AppState> for ConnectionState {
    fn from_ref(state: &AppState) -> Self {
        Self {
            service: state.group.clone(),
            coordinator: state.coordinator.clone(),
            push: state.push.clone(),
            connection_ids: state.connection_ids.clone(),
            admission_difficulty: state.group_admission_difficulty,
            sockets: state.sockets.clone(),
        }
    }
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
        MAX_GROUP_FRAME_BYTES,
        move |socket, _| handle_socket(socket, state),
    )
}
