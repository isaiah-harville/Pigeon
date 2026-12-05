// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! How contacts, history, and relay events print in the terminal.

use pigeon_client::client::Client;
use pigeon_client::directory::{Contact, Relationship, TrustLevel};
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

pub fn badge(contact: &Contact) -> String {
    match (contact.relationship, &contact.trust) {
        (Relationship::IncomingRequest, _) => "[request]".into(),
        (Relationship::OutgoingRequest, _) => "[awaiting acceptance]".into(),
        (Relationship::Contact, TrustLevel::VerifiedInPerson) => "[verified]".into(),
        (Relationship::Contact, TrustLevel::DirectoryVouched { directory, .. }) => {
            format!("[vouched by {directory}]")
        }
        (Relationship::Contact, TrustLevel::Unverified) => "[not verified]".into(),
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
        // The terminal client has no group chats.
        EventBody::Sent { .. }
        | EventBody::GroupCreated { .. }
        | EventBody::GroupMessage { .. }
        | EventBody::GroupActivity { .. }
        | EventBody::GroupChanged { .. }
        | EventBody::GroupInviteeNotAdded { .. }
        | EventBody::GroupSecurityWarning { .. } => {}
        EventBody::DirectoryKeyChanged {
            directory,
            account,
            previous,
            current,
        } => println!(
            "  ! {directory} now gives {account} a different key: {} ({}) is a new contact, \
             and {} ({}) is unchanged. Compare safety numbers before trusting the new one.",
            current.name,
            short(&current.member_id),
            previous.name,
            short(&previous.member_id)
        ),
    }
}

pub fn print_status(status: &str) {
    println!("  · {status}");
}

pub fn short(identity: &str) -> String {
    identity.chars().take(8).collect()
}
