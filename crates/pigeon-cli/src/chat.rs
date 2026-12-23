// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! The interactive chat loop.

use std::collections::HashMap;
use std::io::{IsTerminal, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::{AsyncBufReadExt, BufReader};

use pigeon_client::attachment::Attachments;
use pigeon_client::card;
use pigeon_client::change::{MessageChange, TYPING_SHOWN_MS};
use pigeon_client::client::Client;
use pigeon_client::client::now_ms;
use pigeon_client::directory::{Contact, Relationship};
use pigeon_client::event::EventBody;
use pigeon_client::relay::{self, Hub, Update};
use pigeon_client::tls::ClientConfig;

use crate::connect::{flush_outbox, start_session};
use crate::display::{
    badge, format_attachment, format_history, print_contacts, print_event, print_status,
};
use crate::files::{save_attachment, send_file};
use crate::history::{History, HistoryEntry};

/// How often the chat sends the open conversation's read receipt, at most.
const READ_RECEIPT_INTERVAL: Duration = Duration::from_secs(2);
use crate::Result;

/// The chat session's state: the client the hub shares, and the history only
/// this loop writes.
struct Session {
    client: Arc<Mutex<Client>>,
    history: History,
    hub: Hub,
    attachments: Attachments,
    /// Contacts shown as typing, and until when.
    typing: HashMap<String, Instant>,
}

pub async fn interactive(
    client: Arc<Mutex<Client>>,
    history: History,
    tls: &Arc<ClientConfig>,
    initial: Option<String>,
) -> Result<()> {
    let (hub, updates) = start_session(&client, tls);
    hub.start(true);
    let mut session = Session {
        attachments: Attachments::new(client.clone(), tls.clone()),
        client,
        history,
        hub,
        typing: HashMap::new(),
    };
    let mut current: Option<Contact> = match initial {
        Some(query) => Some(session.client.lock().unwrap().resolve(&query)?),
        None => None,
    };
    println!(
        "Pigeon — signed in as {}. Type /help for commands.",
        session.client.lock().unwrap().name()
    );
    if let Some(contact) = &current {
        open_chat(&session, contact);
    }
    prompt(&current);

    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut receipts = tokio::time::interval(READ_RECEIPT_INTERVAL);
    loop {
        tokio::select! {
            _ = receipts.tick() => {
                session.typing.retain(|_, until| *until > Instant::now());
                if let Err(error) = send_read_receipt(&mut session, &current) {
                    clear_prompt();
                    println!("  ! could not send a read receipt: {error}");
                    prompt(&current);
                }
            }
            update = updates.next() => {
                let Some(update) = update else { break };
                if update == Update::ConnectionsChanged {
                    continue;
                }
                clear_prompt();
                match update {
                    Update::EventsReady => {
                        let Session { client, history, typing, .. } = &mut session;
                        let open = current.as_ref().map(|contact| contact.member_id.as_str());
                        let shown = history.drain(client, |body, history| match body {
                            EventBody::Typing { from, typing: is_typing } => {
                                show_typing(typing, open, &from.member_id, &from.name, *is_typing)
                            }
                            body => print_event(body, history),
                        });
                        if let Err(error) = shown {
                            println!("  ! could not record a received event: {error}");
                        }
                    }
                    Update::Status(status) => print_status(&status),
                    Update::ConnectionsChanged => {}
                }
                prompt(&current);
            }
            line = lines.next_line() => {
                let Some(line) = line? else { break };
                match handle_line(&mut session, &mut current, line.trim()).await {
                    Ok(true) => break,
                    Ok(false) => {}
                    Err(error) => println!("  ! {error}"),
                }
                prompt(&current);
            }
        }
    }
    let pending = session.hub.pending_count();
    if pending > 0 {
        println!("Delivering {pending} queued item(s) before exit…");
        flush_outbox(&session.hub).await?;
    }
    session.history.drain(&session.client, |_, _| {})
}

/// Returns `true` to quit.
async fn handle_line(
    session: &mut Session,
    current: &mut Option<Contact>,
    line: &str,
) -> Result<bool> {
    let Session {
        client,
        history,
        hub,
        attachments,
        ..
    } = session;
    if line.is_empty() {
        return Ok(false);
    }
    let Some(command) = line.strip_prefix('/') else {
        let Some(contact) = current.as_ref() else {
            println!("  Pick a conversation first: /chat <name>  (see /contacts)");
            return Ok(false);
        };
        let id = client.lock().unwrap().send_text(contact, line)?;
        history.record(
            &contact.member_id,
            HistoryEntry::message(id, true, line.to_owned()),
        )?;
        hub.kick();
        return Ok(false);
    };
    let (name, rest) = command.split_once(' ').unwrap_or((command, ""));
    let rest = rest.trim();
    match name {
        "q" | "quit" | "exit" => return Ok(true),
        "h" | "help" => print_help(),
        "card" => println!("{}", card::share_link(&client.lock().unwrap().card()?)),
        "contacts" | "c" => print_contacts(&client.lock().unwrap()),
        "chat" | "open" => {
            let contact = client.lock().unwrap().resolve(rest)?;
            open_chat(session, &contact);
            *current = Some(contact);
        }
        "add" => {
            let (input, mutual) = match rest.strip_suffix("--mutual") {
                Some(input) => (input.trim(), true),
                None => (rest, false),
            };
            let contact = client.lock().unwrap().add_contact(input, mutual)?;
            println!(
                "  Added {}. /chat {} to message them.",
                contact.name, contact.name
            );
        }
        "accept" => {
            let contact = client.lock().unwrap().resolve(rest)?;
            let id = client.lock().unwrap().accept_request(&contact)?;
            history.record(
                &contact.member_id,
                HistoryEntry::system(id, true, "accepted the message request".into()),
            )?;
            hub.kick();
            println!("  Accepted {}.", contact.name);
            if current
                .as_ref()
                .is_some_and(|c| c.member_id == contact.member_id)
            {
                *current = Some(client.lock().unwrap().resolve(&contact.member_id)?);
            }
        }
        "safety" => {
            let guard = client.lock().unwrap();
            let contact = match rest {
                "" => current.clone().ok_or("usage: /safety <name>")?,
                query => guard.resolve(query)?,
            };
            println!(
                "  Safety number with {}: {}",
                contact.name,
                guard.safety_number(&contact)?
            );
            println!("  If it matches their screen, run /verify {}", contact.name);
        }
        "verify" => {
            let mut guard = client.lock().unwrap();
            let contact = guard.resolve(rest)?;
            guard.mark_verified(&contact.member_id)?;
            println!("  Marked {} as verified.", contact.name);
        }
        "rename" => {
            let contact = current.clone().ok_or("open a chat first")?;
            client.lock().unwrap().rename(&contact.member_id, rest)?;
            *current = Some(client.lock().unwrap().resolve(&contact.member_id)?);
        }
        "history" => {
            if let Some(contact) = current.as_ref() {
                open_chat(session, contact);
            }
        }
        "status" => {
            let online = hub.online_relays();
            if online.is_empty() {
                println!("  Not connected to any of your relays yet.");
            } else {
                for url in online {
                    println!("  receiving on {}", relay::host(&url));
                }
            }
            println!(
                "  {} item(s) waiting for a relay receipt",
                hub.pending_count()
            );
        }
        "file" => {
            let open = current.as_ref().ok_or("open a chat first")?;
            if rest.is_empty() {
                return Err("usage: /file <path>".into());
            }
            let contact = client.lock().unwrap().resolve(&open.member_id)?;
            if contact.relationship != Relationship::Contact {
                return Err("files can be sent once you are both contacts".into());
            }
            let (id, attachment) =
                send_file(attachments, client, &contact, Path::new(rest)).await?;
            println!("{}", format_attachment(&attachment, None));
            println!(
                "  Sent as is: metadata inside the file, such as location or author, was not removed."
            );
            history.record(
                &contact.member_id,
                HistoryEntry::message(id, true, String::new()).with_attachments(vec![attachment]),
            )?;
            hub.kick();
        }
        "edit" => {
            let contact = current.clone().ok_or("open a chat first")?;
            if rest.is_empty() {
                return Err("usage: /edit <new text>".into());
            }
            let id = own_message_to_change(
                client,
                history,
                &contact,
                MessageChange::Edit { empty_text: false },
            )?;
            client
                .lock()
                .unwrap()
                .edit_text(&contact, &id, rest, None)?;
            history.change_own(&contact.member_id, &id, Some(rest))?;
            hub.kick();
            println!("  Edited your last message.");
        }
        "unsend" => {
            let contact = current.clone().ok_or("open a chat first")?;
            let id = own_message_to_change(client, history, &contact, MessageChange::Delete)?;
            client.lock().unwrap().delete_for_everyone(&contact, &id)?;
            history.change_own(&contact.member_id, &id, None)?;
            hub.kick();
            println!("  Deleted your last message for everyone.");
        }
        "receipts" => {
            let contact = current.clone().ok_or("open a chat first")?;
            let on = match rest {
                "on" => true,
                "off" => false,
                "" => {
                    let state = if history.receipts_on(&contact.member_id) {
                        "on"
                    } else {
                        "off"
                    };
                    println!("  Read receipts are {state} with {}.", contact.name);
                    return Ok(false);
                }
                _ => return Err("usage: /receipts [on|off]".into()),
            };
            history.set_receipts(&contact.member_id, on)?;
            println!(
                "  Read receipts {} with {}: you {} send them or see theirs.",
                if on { "on" } else { "off" },
                contact.name,
                if on { "both" } else { "neither" }
            );
        }
        "save" => {
            let contact = current.clone().ok_or("open a chat first")?;
            let (number, dir) = rest.split_once(' ').unwrap_or((rest, "."));
            let number = number
                .parse::<usize>()
                .map_err(|_| "usage: /save <n> [dir], with n from the [n] under a message")?;
            let attachment = history
                .received_attachment(&contact.member_id, number)
                .ok_or_else(|| format!("{} sent no attachment [{number}]", contact.name))?
                .clone();
            let path = save_attachment(attachments, &attachment, Path::new(dir.trim())).await?;
            println!("  Saved {}", path.display());
        }
        other => println!("  Unknown command /{other}. Type /help."),
    }
    Ok(false)
}

fn open_chat(session: &Session, contact: &Contact) {
    let current = session
        .client
        .lock()
        .unwrap()
        .resolve(&contact.member_id)
        .unwrap_or_else(|_| contact.clone());
    println!("── {} {}", current.name, badge(&current));
    for line in format_history(&current, &session.history, 20) {
        println!("{line}");
    }
    match current.relationship {
        Relationship::IncomingRequest => {
            println!("  Message request. /accept {} to reply.", current.name)
        }
        Relationship::OutgoingRequest => {
            println!("  Waiting for {} to accept your request.", current.name)
        }
        Relationship::Contact => {}
    }
}

fn print_help() {
    println!(
        "  <text>              send to the open conversation
  /chat <name>        open a conversation
  /contacts           list contacts and requests
  /add <link> [--mutual]  add a contact from their link
  /accept <name>      accept a message request
  /card               show your contact link
  /safety [name]      show the safety number to compare in person
  /verify <name>      mark a contact verified after comparing
  /rename <new name>  rename the open contact
  /file <path>        send a file as is (up to 100 MiB; metadata is not removed)
  /save <n> [dir]     save received attachment [n] of this chat into dir
                      (default: the current directory); [n] counts from 1
                      in the order attachments arrived
  /edit <text>        replace your last message (for 15 minutes)
  /unsend             delete your last message for everyone (for 24 hours)
  /receipts [on|off]  read receipts with the open contact, both ways
  /history            reprint the open conversation
  /status             relay connection status
  /quit               leave (queued messages are kept)"
    );
}

fn prompt(current: &Option<Contact>) {
    if !std::io::stdin().is_terminal() {
        return;
    }
    match current {
        Some(contact) => print!("{}> ", contact.name),
        None => print!("> "),
    }
    let _ = std::io::stdout().flush();
}

fn clear_prompt() {
    if std::io::stdout().is_terminal() {
        print!("\r\x1b[2K");
    }
}

/// The id of this user's last message in the chat, if they may still make
/// `change` to it.
fn own_message_to_change(
    client: &Mutex<Client>,
    history: &History,
    contact: &Contact,
    change: MessageChange,
) -> Result<String> {
    let me = hex::encode(client.lock().unwrap().member_id().as_bytes());
    let entry = history
        .last_own(&contact.member_id)
        .ok_or("you have sent no message in this chat")?;
    History::may_change(entry, &me, change, now_ms())?;
    Ok(entry.id.clone())
}

/// Prints "is typing" once when the open chat's contact starts typing. It
/// is never recorded.
fn show_typing(
    shown: &mut HashMap<String, Instant>,
    open: Option<&str>,
    member_id: &str,
    name: &str,
    typing: bool,
) {
    if !typing {
        shown.remove(member_id);
        return;
    }
    let until = Instant::now() + Duration::from_millis(TYPING_SHOWN_MS as u64);
    let new = shown.insert(member_id.to_owned(), until).is_none();
    if new && open == Some(member_id) {
        println!("  · {name} is typing…");
    }
}

/// Marks the open chat's new messages seen and, when read receipts are on
/// with that contact, tells them in one receipt.
fn send_read_receipt(session: &mut Session, current: &Option<Contact>) -> Result<()> {
    let Some(contact) = current else {
        return Ok(());
    };
    let unseen = session.history.take_unseen(&contact.member_id)?;
    if unseen.is_empty() || !session.history.receipts_on(&contact.member_id) {
        return Ok(());
    }
    let contact = session.client.lock().unwrap().resolve(&contact.member_id)?;
    if contact.relationship != Relationship::Contact {
        return Ok(());
    }
    session
        .client
        .lock()
        .unwrap()
        .mark_read(&contact, &unseen)?;
    session.hub.kick();
    Ok(())
}
