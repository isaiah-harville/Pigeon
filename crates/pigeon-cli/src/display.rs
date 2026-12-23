// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! How contacts, history, and relay events print in the terminal.

use pigeon_client::attachment::Attachment;
use pigeon_client::client::Client;
use pigeon_client::directory::{Contact, Relationship, TrustLevel};
use pigeon_client::event::{ContactRef, EventBody};

use crate::files::{human_size, safe_file_name};
use crate::history::{Delivery, History, HistoryEntry};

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

/// The last `last` entries of a conversation, with received attachments
/// numbered as `/save` takes them.
pub fn format_history(contact: &Contact, history: &History, last: usize) -> Vec<String> {
    let entries = history.numbered(&contact.member_id).collect::<Vec<_>>();
    entries[entries.len().saturating_sub(last)..]
        .iter()
        .map(|(first, entry)| format_entry(&contact.name, entry, *first))
        .collect()
}

fn format_entry(name: &str, entry: &HistoryEntry, first: usize) -> String {
    let who = if entry.mine { "you" } else { name };
    if entry.system {
        return format!("  · {} {}", who, entry.text);
    }
    if entry.deleted {
        return format!("  {who}: This message was deleted");
    }
    let status = match entry.delivery {
        Some(Delivery::Read) => " ✓✓ read",
        Some(Delivery::Delivered) => " ✓✓",
        Some(Delivery::Sent) => " ✓",
        None => "",
    };
    let text = if entry.text.is_empty() {
        String::new()
    } else {
        format!(" {}", entry.text)
    };
    let edited = if entry.edits.is_empty() {
        ""
    } else {
        " (edited)"
    };
    let mut line = String::new();
    for earlier in &entry.edits {
        line.push_str(&format!("    earlier: {earlier}\n"));
    }
    line.push_str(&format!("  {who}:{text}{edited}{status}"));
    for (offset, attachment) in entry.attachments.iter().enumerate() {
        let number = (!entry.mine).then_some(first + offset);
        line.push('\n');
        line.push_str(&format_attachment(attachment, number));
    }
    line
}

/// `    [3] photo.jpg (image/jpeg, 2.0 MiB)` for a received attachment,
/// `    sent photo.jpg (...)` for one this user sent.
pub fn format_attachment(attachment: &Attachment, number: Option<usize>) -> String {
    let label = match number {
        Some(number) => format!("[{number}]"),
        None => "sent".into(),
    };
    format!(
        "    {label} {} ({}, {})",
        safe_file_name(attachment.file_name()),
        attachment.media_type(),
        human_size(attachment.size())
    )
}

/// Who did it and what, as one line after their name, or `None` for an event
/// that has its own form.
pub fn notice(body: &EventBody) -> Option<(&ContactRef, String)> {
    Some(match body {
        EventBody::Reaction { from, reaction, .. } => (
            from,
            reaction.as_ref().map_or_else(
                || "removed a reaction".into(),
                |emoji| format!("reacted {emoji}"),
            ),
        ),
        EventBody::ScreenshotNotice { from, .. } => (from, "took a screenshot".into()),
        EventBody::EphemeralChanged { by, enabled } => (
            by,
            if *enabled {
                "turned on the ephemeral chat; this client still keeps its history".into()
            } else {
                "turned off the ephemeral chat".into()
            },
        ),
        EventBody::RelayRecommendation {
            from, relay_urls, ..
        } => (from, format!("shared a relay: {}", relay_urls.join(", "))),
        EventBody::ContactRelaysChanged {
            contact,
            relay_urls,
        } => (
            contact,
            format!("changed relays: {}", relay_urls.join(", ")),
        ),
        _ => return None,
    })
}

/// Prints an event that was new to history. A relay storing a message
/// prints nothing; history shows it as a check mark.
pub fn print_event(body: &EventBody, history: &History) {
    if let Some((contact, text)) = notice(body) {
        println!("  · {} {text}", contact.name);
        return;
    }
    match body {
        EventBody::Message {
            from,
            message_id,
            request: false,
            ..
        } => {
            let line = history
                .numbered(&from.member_id)
                .find(|(_, entry)| entry.id == *message_id && !entry.mine)
                .map(|(first, entry)| format_entry(&from.name, entry, first));
            if let Some(line) = line {
                println!("{line}");
            }
        }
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
        EventBody::MessageEdited { from, text, .. } => {
            println!("  · {} edited a message: {text}", from.name)
        }
        EventBody::MessageDeleted { from, .. } => {
            println!("  · {} deleted a message for everyone", from.name)
        }
        EventBody::Read { by, .. } => println!("  · read by {}", by.name),
        // The terminal client has no group chats. The chat shows typing. The
        // others are notices.
        EventBody::Sent { .. }
        | EventBody::Reaction { .. }
        | EventBody::ScreenshotNotice { .. }
        | EventBody::EphemeralChanged { .. }
        | EventBody::RelayRecommendation { .. }
        | EventBody::ContactRelaysChanged { .. }
        | EventBody::Typing { .. }
        | EventBody::GroupMessageEdited { .. }
        | EventBody::GroupMessageDeleted { .. }
        | EventBody::GroupRead { .. }
        | EventBody::GroupTyping { .. }
        | EventBody::GroupCreated { .. }
        | EventBody::GroupMessage { .. }
        | EventBody::GroupDelivered { .. }
        | EventBody::GroupReaction { .. }
        | EventBody::GroupChanged { .. }
        | EventBody::GroupInviteeNotAdded { .. }
        | EventBody::GroupSecurityWarning { .. }
        | EventBody::Person(_) => {}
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{ada, attachment, history};

    fn contact() -> Contact {
        Contact {
            member_id: ada().member_id,
            name: "Ada".into(),
            relays: Vec::new(),
            relationship: Relationship::Contact,
            trust: TrustLevel::Unverified,
            preferred_relay: None,
            account: None,
        }
    }

    #[test]
    fn a_received_attachment_prints_its_number_name_type_and_size() {
        let line = format_attachment(
            &attachment("photo.jpg", "image/jpeg", 2 * 1024 * 1024),
            Some(3),
        );
        assert_eq!(line, "    [3] photo.jpg (image/jpeg, 2.0 MiB)");
    }

    #[test]
    fn a_sent_attachment_has_no_number_to_save() {
        let line = format_attachment(&attachment("a.txt", "text/plain", 5), None);
        assert_eq!(line, "    sent a.txt (text/plain, 5 B)");
    }

    #[test]
    fn a_short_history_keeps_numbers_counted_from_the_start() {
        let dir = tempfile::tempdir().unwrap();
        let mut history = history(dir.path());
        let member = ada().member_id;
        for (id, name) in [("m1", "first.txt"), ("m2", "second.txt")] {
            history
                .record(
                    &member,
                    HistoryEntry::message(id.into(), false, "here".into())
                        .with_attachments(vec![attachment(name, "text/plain", 1)]),
                )
                .unwrap();
        }

        let lines = format_history(&contact(), &history, 1);

        assert_eq!(lines, ["  Ada: here\n    [2] second.txt (text/plain, 1 B)"]);
    }
}
