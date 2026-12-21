// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use std::net::SocketAddr;
use std::sync::atomic::AtomicU64;
use std::sync::Arc;

use axum::extract::{ConnectInfo, FromRef, Request, State};
use axum::response::IntoResponse;

use self::session::handle_socket;
use super::Service;
use crate::app::AppState;
use crate::coordinator;
use crate::limits::{MAX_GROUP_FRAME_BYTES, MAX_GROUP_PRE_AUTH_FRAME_BYTES};
use crate::push::PushRegistry;
use crate::socket::{FrameLimits, SocketLimits};
use crate::welcome;

mod authentication;
mod delivery;
mod live;
mod session;
mod welcome_drop;

#[derive(Clone)]
pub struct ConnectionState {
    service: Service,
    coordinator: coordinator::Service,
    welcome: welcome::Service,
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
            welcome: state.welcome.clone(),
            push: state.push.clone(),
            connection_ids: state.connection_ids.clone(),
            admission_difficulty: state.group_admission_difficulty,
            sockets: state.sockets.clone(),
        }
    }
}

/// A group socket accepts large items only after it authenticates as a
/// capability; before that, only what registration and the challenge need.
const GROUP_FRAMES: FrameLimits = FrameLimits {
    before_auth: MAX_GROUP_PRE_AUTH_FRAME_BYTES,
    after_auth: MAX_GROUP_FRAME_BYTES,
    // The app sends no pings on group sockets, so silence says nothing.
    idle: None,
};

pub async fn ws_handler(
    State(state): State<ConnectionState>,
    connection: Option<ConnectInfo<SocketAddr>>,
    request: Request,
) -> impl IntoResponse {
    let sockets = state.sockets.clone();
    sockets.upgrade(request, connection, GROUP_FRAMES, move |socket, source| {
        handle_socket(socket, state, source)
    })
}
