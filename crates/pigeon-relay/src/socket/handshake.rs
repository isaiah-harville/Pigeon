// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! The RFC 6455 server handshake, with the same checks as axum's
//! `WebSocketUpgrade` extractor. tungstenite derives the accept key.

use axum::http::header::{
    CONNECTION, SEC_WEBSOCKET_ACCEPT, SEC_WEBSOCKET_KEY, SEC_WEBSOCKET_VERSION, UPGRADE,
};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use hyper::upgrade::OnUpgrade;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;

/// Validates an upgrade request and returns its accept key and the pending
/// upgrade, or `None` for anything that is not a WebSocket upgrade.
pub(super) fn accept(parts: &mut Parts) -> Option<(HeaderValue, OnUpgrade)> {
    if parts.method != Method::GET
        || !header_has_token(&parts.headers, CONNECTION, "upgrade")
        || !header_eq(&parts.headers, UPGRADE, "websocket")
        || !header_eq(&parts.headers, SEC_WEBSOCKET_VERSION, "13")
    {
        return None;
    }
    let key = parts.headers.get(SEC_WEBSOCKET_KEY)?;
    let accept = HeaderValue::from_str(&derive_accept_key(key.as_bytes())).ok()?;
    let on_upgrade = parts.extensions.remove::<OnUpgrade>()?;
    Some((accept, on_upgrade))
}

pub(super) fn switching_protocols(accept: HeaderValue) -> Response {
    (
        StatusCode::SWITCHING_PROTOCOLS,
        [
            (CONNECTION, HeaderValue::from_static("upgrade")),
            (UPGRADE, HeaderValue::from_static("websocket")),
            (SEC_WEBSOCKET_ACCEPT, accept),
        ],
    )
        .into_response()
}

fn header_eq(headers: &HeaderMap, name: HeaderName, value: &str) -> bool {
    headers
        .get(name)
        .is_some_and(|header| header.as_bytes().eq_ignore_ascii_case(value.as_bytes()))
}

fn header_has_token(headers: &HeaderMap, name: HeaderName, token: &str) -> bool {
    headers
        .get(name)
        .and_then(|header| header.to_str().ok())
        .is_some_and(|header| {
            header
                .split(',')
                .any(|part| part.trim().eq_ignore_ascii_case(token))
        })
}
