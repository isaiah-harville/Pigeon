// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! How contacts, history, and relay events print in the terminal.

use pigeon_client::client::Client;
use pigeon_client::directory::{Contact, Relationship};
use pigeon_client::event::EventBody;

use crate::history::{Delivery, HistoryEntry};

pub fn print_contacts(client: &Client) {
    let contacts = client.contacts();
    if contacts.is_empty() {
        println!("No contacts yet. Share `pigeon card`, or add someone with `pigeon add <link>`.");
        return;
    }
    for contact in contacts {
        println!(
            "  {:<24} {} {}",
            contact.name,
            short(&contact.member_id),
            badge(contact)
        );
    }
}

pub fn badge(contact: &Contact) -> &'static str {
    match (contact.relationship, contact.verified) {
        (Relationship::IncomingRequest, _) => "[request]",
        (Relationship::OutgoingRequest, _) => "[awaiting acceptance]",
        (Relationship::Contact, true) => "[verified]",
        (Relationship::Contact, false) => "[not verified]",
    }
}

pub fn format_entry(contact: &Contact, entry: &HistoryEntry) -> String {
    let who = if entry.mine {
        "you"
    } else {
        contact.name.as_str()
    };
    if entry.system {
        return format!("  · {} {}", who, entry.text);
    }
    let status = match entry.delivery {
        Some(Delivery::Delivered) => " ✓✓",
        Some(Delivery::Sent) => " ✓",
        None => "",
    };
    format!("  {who}: {}{status}", entry.text)
}

/// Prints an event that was new to history. A relay storing a message
/// prints nothing; history shows it as a check mark.
pub fn print_event(body: &EventBody) {
    match body {
        EventBody::Message {
            from,
            text,
            request: false,
            ..
        } => println!("  {}: {text}", from.name),
        EventBody::Message {
            from,
            text,
            request: true,
            ..
        } => println!(
            "  [request] {}: {text}\n  /accept {} to reply.",
            from.name, from.name
        ),
        EventBody::Delivered { to, .. } => println!("  · delivered to {}", to.name),
        EventBody::Accepted { by, .. } => println!("  · {} accepted your request", by.name),
        EventBody::Activity { from, text, .. } => println!("  · {} {text}", from.name),
        EventBody::Sent { .. } | EventBody::GroupMessage { .. } => {}
    }
}

pub fn print_status(status: &str) {
    println!("  · {status}");
}

pub fn short(identity: &str) -> String {
    identity.chars().take(8).collect()
}
