// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! `pigeon`: an end-to-end-encrypted Pigeon client for any terminal.
//!
//! It shares `pigeon-core` (1:1 chats as two-member MLS groups) and the relay mailbox protocol
//! with the iOS app, so a terminal and a phone can message each other. It does
//! direct messages; MLS groups stay on the phone for now.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use clap::{Parser, Subcommand};
use zeroize::Zeroizing;

use pigeon_cli::chat::interactive;
use pigeon_cli::connect::{flush_outbox, start_hub, start_session};
use pigeon_cli::display::{format_history, print_contacts, print_event, print_status, short};
use pigeon_cli::history::{History, HistoryEntry};
use pigeon_cli::Result;
use pigeon_client::card;
use pigeon_client::client::{validate_relays, Client};
use pigeon_client::relay::Update;
use pigeon_client::tls::{self, TlsRoots};
use pigeon_client::vault::{KdfCost, Vault};

const DEFAULT_RELAY: &str = "wss://relay.pigeonwire.app/ws";

#[derive(Parser)]
#[command(
    name = "pigeon",
    version,
    about = "End-to-end-encrypted Pigeon messaging in your terminal"
)]
struct Cli {
    /// Where the sealed vault lives.
    #[arg(long, global = true, env = "PIGEON_HOME")]
    home: Option<PathBuf>,
    /// A PEM file of extra root certificates to trust for relay TLS, for a
    /// relay behind a private CA. They are added to the public WebPKI roots.
    #[arg(
        long,
        global = true,
        env = "PIGEON_RELAY_CA_FILE",
        value_name = "PEM_FILE"
    )]
    relay_ca: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Create a new identity (asks for a passphrase that seals it).
    Init {
        /// The display name contacts see on your card.
        #[arg(long)]
        name: String,
        /// Relay(s) you receive on. Repeat for more than one.
        #[arg(long = "relay", default_value = DEFAULT_RELAY)]
        relays: Vec<String>,
    },
    /// Print your contact link (paste it into the app's Add Contact screen).
    Card {
        /// Print the raw base64 QR payload instead of a link.
        #[arg(long)]
        raw: bool,
    },
    /// Add a contact from their link, QR payload, or base64 card.
    Add {
        card: String,
        /// You both added each other in person; skip the message-request step.
        #[arg(long)]
        mutual: bool,
    },
    /// List contacts and pending requests.
    Contacts,
    /// Accept an incoming message request.
    Accept { contact: String },
    /// Show the safety number to compare with a contact in person.
    Safety {
        contact: String,
        /// Record that you compared it and it matched.
        #[arg(long)]
        verified: bool,
    },
    /// Send one message and wait until the relay has stored it.
    Send {
        contact: String,
        message: Vec<String>,
    },
    /// Print conversation history with a contact.
    History { contact: String },
    /// Receive messages and print them as they arrive.
    Listen,
    /// Interactive chat (the default when no command is given).
    Chat { contact: Option<String> },
    /// Show or replace the relays you receive on.
    Relays { urls: Vec<String> },
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();
    if let Err(error) = run(cli).await {
        eprintln!("pigeon: {error}");
        std::process::exit(1);
    }
}

async fn run(cli: Cli) -> Result<()> {
    let home = cli.home.unwrap_or_else(default_home);
    let command = cli.command.unwrap_or(Command::Chat { contact: None });
    let roots = match &cli.relay_ca {
        Some(path) => TlsRoots::with_pem_file(path)?,
        None => TlsRoots::WebPki,
    };
    let tls = tls::client_config(&roots)?;
    // `PIGEON_PASSPHRASE` exists for scripts and tests; interactive use prompts
    // without echo so the passphrase never lands in shell history.
    let env_passphrase = std::env::var("PIGEON_PASSPHRASE").ok().map(Zeroizing::new);

    if let Command::Init { name, relays } = command {
        validate_relays(&relays)?;
        let passphrase = new_passphrase(env_passphrase)?;
        eprintln!("Sealing your identity (this takes a moment)…");
        let vault = Vault::create(&home, &passphrase, KdfCost::default())?;
        let client = Client::create(Arc::new(vault), &name, relays)?;
        println!(
            "Created identity for {} in {}",
            client.name(),
            home.display()
        );
        println!("\nShare this link so others can add you:\n");
        println!("{}", card::share_link(&client.card()?));
        return Ok(());
    }

    let passphrase = existing_passphrase(env_passphrase)?;
    let vault = Arc::new(Vault::open(&home, &passphrase)?);
    drop(passphrase);
    let client = Arc::new(Mutex::new(Client::open(vault.clone())?));
    let mut history = History::open(vault)?;
    // Events the last run applied but never recorded land in history first.
    history.drain(&client, |_, _| {})?;

    match command {
        Command::Init { .. } => unreachable!(),
        Command::Card { raw } => {
            let card = client.lock().unwrap().card()?;
            println!(
                "{}",
                if raw {
                    card::qr_payload(&card)
                } else {
                    card::share_link(&card)
                }
            );
        }
        Command::Add { card, mutual } => {
            let contact = client.lock().unwrap().add_contact(&card, mutual)?;
            println!("Added {} ({}).", contact.name, short(&contact.member_id));
            if contact.relays.is_empty() {
                println!(
                    "Their card advertises no verified relay, so they can't be reached from here."
                );
            } else if !mutual {
                println!(
                    "Your first message goes out as a request; they can reply once they accept."
                );
            }
            println!(
                "Compare safety numbers in person with `pigeon safety {}`.",
                contact.name
            );
        }
        Command::Contacts => print_contacts(&client.lock().unwrap()),
        Command::Accept { contact } => {
            let hub = start_hub(&client, &tls, false);
            let contact = client.lock().unwrap().resolve(&contact)?;
            let id = client.lock().unwrap().accept_request(&contact)?;
            history.record(
                &contact.member_id,
                HistoryEntry::system(id, true, "accepted the message request".into()),
            )?;
            println!("Accepted {}.", contact.name);
            flush_outbox(&hub).await?;
            history.drain(&client, |_, _| {})?;
        }
        Command::Safety { contact, verified } => {
            let mut guard = client.lock().unwrap();
            let contact = guard.resolve(&contact)?;
            println!(
                "Safety number with {}:\n\n  {}\n",
                contact.name,
                guard.safety_number(&contact)?
            );
            println!(
                "It must match the number on {}'s screen exactly.",
                contact.name
            );
            if verified {
                guard.mark_verified(&contact.member_id)?;
                println!("Marked {} as verified.", contact.name);
            }
        }
        Command::Send { contact, message } => {
            let hub = start_hub(&client, &tls, false);
            let contact = client.lock().unwrap().resolve(&contact)?;
            let text = message.join(" ");
            let id = client.lock().unwrap().send_text(&contact, &text)?;
            history.record(
                &contact.member_id,
                HistoryEntry::message(id, true, text.trim().to_owned()),
            )?;
            hub.kick();
            flush_outbox(&hub).await?;
            history.drain(&client, |_, _| {})?;
        }
        Command::History { contact } => {
            let contact = client.lock().unwrap().resolve(&contact)?;
            for line in format_history(&contact, &history, usize::MAX) {
                println!("{line}");
            }
        }
        Command::Listen => {
            let (hub, updates) = start_session(&client, &tls);
            hub.start(true);
            while let Some(update) = updates.next().await {
                match update {
                    Update::EventsReady => history.drain(&client, print_event)?,
                    Update::Status(status) => print_status(&status),
                    Update::ConnectionsChanged => {}
                }
            }
        }
        Command::Chat { contact } => interactive(client, history, &tls, contact).await?,
        Command::Relays { urls } => {
            let mut guard = client.lock().unwrap();
            if urls.is_empty() {
                for url in guard.relays() {
                    println!("{url}");
                }
            } else {
                guard.set_relays(urls)?;
                println!("Relays updated. Share your new card: `pigeon card`.");
            }
        }
    }
    Ok(())
}

fn default_home() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map_or_else(
            || PathBuf::from(".pigeon"),
            |home| PathBuf::from(home).join(".pigeon"),
        )
}

fn existing_passphrase(from_env: Option<Zeroizing<String>>) -> Result<Zeroizing<String>> {
    if let Some(value) = from_env {
        return Ok(value);
    }
    Ok(Zeroizing::new(rpassword::prompt_password("Passphrase: ")?))
}

fn new_passphrase(from_env: Option<Zeroizing<String>>) -> Result<Zeroizing<String>> {
    if let Some(value) = from_env {
        return Ok(value);
    }
    let first = Zeroizing::new(rpassword::prompt_password("Choose a passphrase: ")?);
    if first.chars().count() < 8 {
        return Err("use a passphrase of at least 8 characters".into());
    }
    let second = Zeroizing::new(rpassword::prompt_password("Repeat it: ")?);
    if first != second {
        return Err("passphrases did not match".into());
    }
    Ok(first)
}
