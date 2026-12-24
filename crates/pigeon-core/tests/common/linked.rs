//! People whose devices vouch for each other, with no directory.

use pigeon_core::{
    ClientCommand, ContactCard, Error, LinkNotesFrom, MemberId, PersonId, Signature,
    wire_proto as proto,
};
use proto::app_event::Body;

use super::chat::*;
use super::devices::{Devices, application, message};
use super::directory::device;
use super::{TestIdentity, checkpoint};

pub fn linkable(seed: u8) -> Client {
    let mut client = client(seed);
    client.read_linked_devices();
    client
}

pub fn alone(seeds: &[u8]) -> Devices {
    let mut devices = Devices::of(&[]);
    for seed in seeds {
        devices.enter(*seed, linkable(*seed));
    }
    devices
}

pub fn card_of(seed: u8) -> ContactCard {
    device(seed, 1).card
}

/// What a client whose first device is `seed` calls its person.
pub fn linked_account(seed: u8) -> proto::AccountName {
    let bytes = member(seed);
    proto::AccountName {
        directory: "linked-devices.pigeon".into(),
        account: bytes
            .as_bytes()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect(),
    }
}

/// The person whose first device is `seed`.
pub fn person_of(seed: u8) -> PersonId {
    let name = linked_account(seed);
    pigeon_core::AccountName::new(&name.directory, &name.account)
        .unwrap()
        .person_id()
}

impl Devices {
    pub fn register(&mut self, seed: u8, other: u8) {
        self.run(seed, |id| {
            ClientCommand::register_pairwise_contact_with_relationship(
                id,
                card_of(other).encode(),
                RELAY,
                proto::PairwiseRelationship::Contact,
            )
        })
        .unwrap();
    }

    pub fn befriend(&mut self, one: u8, other: u8) {
        self.register(one, other);
        self.register(other, one);
        self.settle();
    }

    /// The new device agrees to join the person of `first`, and `old` gets its
    /// signature.
    pub fn consent(&mut self, old: u8, new: u8, first: u8) -> Result<Signature, Error> {
        self.register(old, new);
        self.settle_between(old, new);
        self.run(new, |id| {
            ClientCommand::consent_to_link(id, "consent", member(old), member(first))
        })?;
        self.client(old)
            .read_link_notes(LinkNotesFrom::Device(member(new)));
        self.settle_between(old, new);
        self.client(old).read_link_notes(LinkNotesFrom::Nobody);
        let signature = self.events(old).into_iter().find_map(|event| match event {
            Body::LinkNoteReceived(received) => match received.note?.body? {
                proto::link_note::Body::Consent(signature) => Some(signature),
                _ => None,
            },
            _ => None,
        });
        Signature::from_bytes(&signature.expect("a consent"))
    }

    pub fn approve(&mut self, old: u8, new: u8, consent: &Signature) -> Result<(), Error> {
        self.run(old, |id| {
            ClientCommand::link_device(id, &card_of(new), consent, &card_of(old))
        })
        .map(|_| ())
    }

    /// Links `new` through `old`, of the person whose first device is `first`.
    pub fn link(&mut self, old: u8, new: u8, first: u8) {
        let consent = self.consent(old, new, first).unwrap();
        self.approve(old, new, &consent).unwrap();
        self.settle();
    }

    /// The relay loses all that `from` has to deliver to `to`.
    pub fn lose(&mut self, from: u8, to: u8) {
        for (at, item) in self.undelivered(from) {
            if at == to {
                self.run(from, |id| {
                    ClientCommand::acknowledge_effects(id, vec![item.item_id], vec![])
                })
                .unwrap();
            }
        }
    }

    pub fn unlink(&mut self, by: u8, gone: u8, keep: &[u8]) -> Result<(), Error> {
        let keep: Vec<_> = keep.iter().map(|seed| member(*seed)).collect();
        self.run(by, |id| {
            ClientCommand::unlink_device(id, member(gone), &keep)
        })
        .map(|_| ())
    }

    pub fn write(&mut self, from: u8, to: PersonId, text: &str) -> Result<(), Error> {
        let card = match to {
            PersonId::Account(_) => card_of(from).encode(),
            PersonId::Device(_) => vec![],
        };
        self.run(from, |step| {
            ClientCommand::send_to_person(step, to, application(text, message(text)), vec![], card)
        })
        .map(|_| ())
    }

    /// Whom `seed` holds as the devices of the person of `first`.
    pub fn devices_of(&mut self, seed: u8, first: u8) -> Vec<MemberId> {
        let person = self.client(seed).person(&person_of(first)).unwrap();
        let mut devices = person.map_or_else(Vec::new, |person| person.effective_devices());
        devices.sort();
        devices
    }

    pub fn only_texts(&mut self, seed: u8) -> Vec<String> {
        self.texts(seed).into_iter().map(|(_, text)| text).collect()
    }

    pub fn relaunch_linked(&mut self, seed: u8) {
        self.relaunch_as(seed, TestIdentity::new(seed));
    }

    pub fn relaunch_locked(&mut self, seed: u8) {
        let mut identity = TestIdentity::new(seed);
        identity.is_locked = true;
        self.relaunch_as(seed, identity);
    }

    fn relaunch_as(&mut self, seed: u8, identity: TestIdentity) {
        let state = checkpoint(self.client(seed));
        let mut client = launched_as(state, identity);
        client.read_linked_devices();
        self.enter(seed, client);
    }
}

pub fn members(seeds: &[u8]) -> Vec<MemberId> {
    let mut members: Vec<_> = seeds.iter().map(|seed| member(*seed)).collect();
    members.sort();
    members
}
