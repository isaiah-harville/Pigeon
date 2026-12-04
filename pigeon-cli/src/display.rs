// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! How contacts, history, and relay events print in the terminal.

use pigeon_client::engine::{Contact, Delivery, Engine, HistoryEntry, Notice, Relationship};
use pigeon_client::relay::Event;

pub fn print_contacts(engine: &Engine) {
    let contacts = engine.contacts();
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

pub fn print_event(event: &Event) {
    match event {
        Event::Notice(Notice::Message { from, text }) => println!("  {from}: {text}"),
        Event::Notice(Notice::Request { from, text }) => {
            println!("  [request] {from}: {text}\n  /accept {from} to reply.")
        }
        Event::Notice(Notice::Delivered { to }) => println!("  · delivered to {to}"),
        Event::Notice(Notice::Accepted { by }) => println!("  · {by} accepted your request"),
        Event::Notice(Notice::System { from, text }) => println!("  · {from} {text}"),
        Event::Status(status) => println!("  · {status}"),
    }
}

pub fn short(identity: &str) -> String {
    identity.chars().take(8).collect()
}
