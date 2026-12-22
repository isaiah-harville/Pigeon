// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Prints the newest messages of every chat from the history the client keeps.
//! `docs/history.md` shows the parts of it. Run it on a vault directory with
//! `cargo run -p pigeon-client --features history --example history -- <dir>`,
//! with the vault's passphrase in `PIGEON_PASSPHRASE`.

use std::error::Error;
use std::path::Path;
use std::sync::Arc;

use pigeon_client::client::Client;
use pigeon_client::history::{HistoryBody, HistoryMessage, HistoryOption};
use pigeon_client::vault::Vault;

fn main() -> Result<(), Box<dyn Error>> {
    let dir = std::env::args().nth(1).ok_or("name a vault directory")?;
    let passphrase = std::env::var("PIGEON_PASSPHRASE")?;
    // --8<-- [start:open]
    let vault = Vault::open(Path::new(&dir), &passphrase)?;
    let mut client = Client::open(Arc::new(vault))?;
    client.use_history(HistoryOption::Local)?;
    // --8<-- [end:open]
    show_chats(&client)
}

// --8<-- [start:chats]
fn show_chats(client: &Client) -> Result<(), Box<dyn Error>> {
    let history = client.history().ok_or("history is off")?;
    for chat in history.conversations()? {
        let latest = history.messages(&chat, None, 50)?; // oldest first
        let older = match latest.first() {
            Some(first) => history.messages(&chat, Some(first.position()), 50)?,
            None => Vec::new(),
        };
        for message in older.iter().chain(&latest) {
            println!("{}", line(message));
        }
    }
    Ok(())
}
// --8<-- [end:chats]

fn line(message: &HistoryMessage) -> String {
    let who = if message.mine { "me" } else { "them" };
    match &message.body {
        HistoryBody::Text { text, .. } => format!("{who}: {text}"),
        HistoryBody::Deleted => format!("{who}: (deleted)"),
        HistoryBody::Screenshot => format!("{who}: (took a screenshot)"),
        HistoryBody::RelaysShared(urls) => format!("{who}: relays {}", urls.join(", ")),
    }
}
