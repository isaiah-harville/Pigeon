// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::Message;

use super::super::wire::{parse, ClientFrame, ServerFrame};
use super::{capability, registration};

fn server(value: Value) -> Result<Option<ServerFrame>, String> {
    parse(&Message::Text(value.to_string()))
}

#[test]
fn a_registration_without_admission_work_has_no_solution_field() {
    let Message::Text(text) =
        ClientFrame::register(&registration(1, vec![capability(1, 1)]), None).to_message()
    else {
        unreachable!()
    };
    let sent: Value = serde_json::from_str(&text).unwrap();
    assert!(sent.get("admission_solution").is_none());
    assert_eq!(sent["type"], "register");
}

#[test]
fn malformed_frames_and_frames_this_client_does_not_use_are_refused() {
    let entry = |ciphertext: &str| json!({"sequence": 1, "timestamp": 1, "ciphertext": ciphertext});
    for frame in [
        json!({"type": "challenge", "nonce": B64.encode([0u8; 31])}),
        json!({"type": "registration_challenge", "nonce": B64.encode([0u8; 32]), "difficulty": 33}),
        json!({"type": "registration_challenge", "nonce": B64.encode([0u8; 32]), "difficulty": -1}),
        json!({"type": "appended"}),
        json!({"type": "appended", "sequence": true}),
        json!({"type": "entries", "entries": [entry("not base64!")]}),
        json!({"type": "entries", "entries": vec![entry("AQID"); 513]}),
        json!({"type": "compatible"}),
        json!({"type": "coordinator_key", "public_key": "07"}),
        json!({"type": "welcome_drop", "locator": "2a", "welcome": "AQID"}),
        json!({"type": "something_new"}),
        json!(["not", "an", "object"]),
    ] {
        assert!(server(frame.clone()).is_err(), "accepted {frame}");
    }
    assert_eq!(parse(&Message::Ping(Vec::new())), Ok(None));
}

#[test]
fn a_full_page_of_entries_parses() {
    let entries = vec![json!({"sequence": 1, "timestamp": 1, "ciphertext": "AQID"}); 512];
    let Ok(Some(ServerFrame::Entries { entries })) =
        server(json!({"type": "entries", "entries": entries}))
    else {
        panic!("512 entries did not parse");
    };
    assert_eq!(entries.len(), 512);
}

#[test]
fn relay_error_text_cannot_drive_a_terminal() {
    assert_eq!(
        server(json!({"type": "error", "message": "bad\u{1b}[2J\u{202E}request"})),
        Ok(Some(ServerFrame::Error {
            message: "bad[2Jrequest".into()
        }))
    );
}
