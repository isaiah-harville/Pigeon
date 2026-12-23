// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

//! One online peer on a released client. Arguments: a directory for its vault,
//! its name, the relay's URL, and the CA's PEM file. It prints `card=<payload>`
//! and `member=<id>`, then follows one command per line and prints `followed` after
//! each:
//!
//! - `add <card>`: takes a contact it met in person
//! - `joined <group>`: waits until it is in the group
//! - `send <group> <text>`
//! - `expect <text>`: waits for a message in any chat

use std::io::{BufRead, stdin};
use std::path::PathBuf;

use pigeon_client::event::EventBody;
use pigeon_client::tls::{TlsRoots, client_config};
use pigeon_e2e::{Peer, group};

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let [home, name, relay, ca] = arguments.as_slice() else {
        panic!("usage: released-peer <vault directory> <name> <relay url> <CA PEM file>");
    };
    let roots = TlsRoots::with_pem_file(ca.as_ref()).expect("read the CA");
    let tls = client_config(&roots).expect("client TLS");
    let mut peer = Peer::create(PathBuf::from(home), name, vec![relay.clone()], tls);
    peer.go_online();
    println!("card={}", peer.card());
    println!("member={}", peer.member_id());
    for line in stdin().lock().lines() {
        let line = line.expect("read a command");
        let (command, rest) = line.split_once(' ').expect("a command and its argument");
        follow(&mut peer, command, rest);
        println!("followed");
    }
}

fn follow(peer: &mut Peer, command: &str, rest: &str) {
    match command {
        "add" => {
            peer.add(rest, true);
        }
        "joined" => peer.wait_until_recorded("the group", |events| {
            events.iter().any(|event| {
                matches!(&event.body, EventBody::GroupCreated { group_id, .. } if group_id == rest)
            })
        }),
        "send" => {
            let (id, text) = rest.split_once(' ').expect("a group and a text");
            group::send(peer, id, text);
        }
        "expect" => {
            peer.expect(rest, |body| {
                matches!(body, EventBody::Message { text, .. } | EventBody::GroupMessage { text, .. } if text == rest)
            });
        }
        other => panic!("no command {other}"),
    }
}
