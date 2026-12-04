// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! The interactive chat loop.

use std::io::{IsTerminal, Write};
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncBufReadExt, BufReader};

use pigeon_client::card;
use pigeon_client::engine::{Contact, Engine, Relationship};
use pigeon_client::relay::{self, Hub};
use pigeon_client::tls::ClientConfig;

use crate::connect::{flush_outbox, start_session};
use crate::display::{badge, format_entry, print_contacts, print_event};
use crate::Result;

pub async fn interactive(
    engine: Arc<Mutex<Engine>>,
    tls: &Arc<ClientConfig>,
    initial: Option<String>,
) -> Result<()> {
    let (hub, mut events) = start_session(&engine, tls);
    hub.start(true);
    let mut current: Option<Contact> = match initial {
        Some(query) => Some(engine.lock().unwrap().resolve(&query)?),
        None => None,
    };
    println!(
        "Pigeon — signed in as {}. Type /help for commands.",
        engine.lock().unwrap().name()
    );
    if let Some(contact) = &current {
        open_chat(&engine, contact);
    }
    prompt(&current);

    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    loop {
        tokio::select! {
            event = events.recv() => {
                let Some(event) = event else { break };
                clear_prompt();
                print_event(&event);
                prompt(&current);
            }
            line = lines.next_line() => {
                let Some(line) = line? else { break };
                match handle_line(&engine, &hub, &mut current, line.trim()) {
                    Ok(true) => break,
                    Ok(false) => {}
                    Err(error) => println!("  ! {error}"),
                }
                prompt(&current);
            }
        }
    }
    let pending = hub.pending_count();
    if pending > 0 {
        println!("Delivering {pending} queued item(s) before exit…");
        flush_outbox(&hub).await?;
    }
    Ok(())
}

/// Returns `true` to quit.
fn handle_line(
    engine: &Arc<Mutex<Engine>>,
    hub: &Hub,
    current: &mut Option<Contact>,
    line: &str,
) -> Result<bool> {
    if line.is_empty() {
        return Ok(false);
    }
    let Some(command) = line.strip_prefix('/') else {
        let Some(contact) = current.as_ref() else {
            println!("  Pick a conversation first: /chat <name>  (see /contacts)");
            return Ok(false);
        };
        engine.lock().unwrap().send_text(contact, line)?;
        hub.kick();
        return Ok(false);
    };
    let (name, rest) = command.split_once(' ').unwrap_or((command, ""));
    let rest = rest.trim();
    match name {
        "q" | "quit" | "exit" => return Ok(true),
        "h" | "help" => print_help(),
        "card" => println!("{}", card::share_link(&engine.lock().unwrap().card()?)),
        "contacts" | "c" => print_contacts(&engine.lock().unwrap()),
        "chat" | "open" => {
            let contact = engine.lock().unwrap().resolve(rest)?;
            open_chat(engine, &contact);
            *current = Some(contact);
        }
        "add" => {
            let (input, mutual) = match rest.strip_suffix("--mutual") {
                Some(input) => (input.trim(), true),
                None => (rest, false),
            };
            let contact = engine.lock().unwrap().add_contact(input, mutual)?;
            println!(
                "  Added {}. /chat {} to message them.",
                contact.name, contact.name
            );
        }
        "accept" => {
            let contact = engine.lock().unwrap().resolve(rest)?;
            engine.lock().unwrap().accept(&contact)?;
            hub.kick();
            println!("  Accepted {}.", contact.name);
            if current
                .as_ref()
                .is_some_and(|c| c.member_id == contact.member_id)
            {
                *current = Some(engine.lock().unwrap().resolve(&contact.member_id)?);
            }
        }
        "safety" => {
            let guard = engine.lock().unwrap();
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
            let mut guard = engine.lock().unwrap();
            let contact = guard.resolve(rest)?;
            guard.mark_verified(&contact.member_id)?;
            println!("  Marked {} as verified.", contact.name);
        }
        "rename" => {
            let contact = current.clone().ok_or("open a chat first")?;
            engine.lock().unwrap().rename(&contact.member_id, rest)?;
            *current = Some(engine.lock().unwrap().resolve(&contact.member_id)?);
        }
        "history" => {
            if let Some(contact) = current.as_ref() {
                open_chat(engine, contact);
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
        other => println!("  Unknown command /{other}. Type /help."),
    }
    Ok(false)
}

fn open_chat(engine: &Arc<Mutex<Engine>>, contact: &Contact) {
    let guard = engine.lock().unwrap();
    let current = guard
        .resolve(&contact.member_id)
        .unwrap_or_else(|_| contact.clone());
    println!("── {} {}", current.name, badge(&current));
    let history = guard.history(&current.member_id);
    for entry in &history[history.len().saturating_sub(20)..] {
        println!("{}", format_entry(&current, entry));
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
