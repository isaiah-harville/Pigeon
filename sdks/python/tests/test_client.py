# SPDX-License-Identifier: MPL-2.0
# Copyright (C) 2026 Pigeon contributors.

from pathlib import Path

import pytest

import pigeon
from pigeon import (
    Event,
    EventBody,
    MessagingClient,
    MessagingConfig,
    MessagingError,
    TrustLevel,
    messaging_identity_exists,
)

RELAY = "wss://relay.invalid"


def config(storage: Path, passphrase: str = "correct horse") -> MessagingConfig:
    return MessagingConfig(storage_dir=str(storage), passphrase=passphrase, relay_ca_file=None)


def test_a_created_identity_reopens_with_its_passphrase(tmp_path: Path) -> None:
    storage = tmp_path / "ada"
    assert not messaging_identity_exists(str(storage))
    created = MessagingClient.create(config(storage), "Ada", [RELAY])
    member_id = created.member_id()
    del created

    assert messaging_identity_exists(str(storage))
    reopened = MessagingClient.open(config(storage))
    assert reopened.member_id() == member_id
    assert reopened.name() == "Ada"
    assert reopened.relays() == [RELAY]


def test_opening_fails_with_a_specific_error(tmp_path: Path) -> None:
    storage = tmp_path / "ada"
    with pytest.raises(MessagingError.NotInitialized):
        MessagingClient.open(config(storage))
    held = MessagingClient.create(config(storage), "Ada", [RELAY])

    with pytest.raises(MessagingError.Busy):
        MessagingClient.open(config(storage))
    del held
    with pytest.raises(MessagingError.WrongPassphrase):
        MessagingClient.open(config(storage, passphrase="wrong"))
    with pytest.raises(MessagingError.AlreadyExists):
        MessagingClient.create(config(storage), "Ada", [RELAY])


def test_contacts_swapped_in_person_start_verified(tmp_path: Path) -> None:
    ada = MessagingClient.create(config(tmp_path / "ada"), "Ada", [RELAY])
    bob = MessagingClient.create(config(tmp_path / "bob"), "Bob", [RELAY])

    contact = ada.add_contact(bob.card_qr_payload(), True)

    assert contact.member_id == bob.member_id()
    assert contact.name == "Bob"
    assert isinstance(contact.trust, TrustLevel.VERIFIED_IN_PERSON)
    assert ada.send_text(contact.member_id, "queued until the client starts")
    assert ada.next_event() is None


def sent(id: str) -> Event:
    body = EventBody.SENT(message_id=id)
    # UniFFI's enum variant classes do not subclass the enum they belong to.
    return Event(id=id, body=body)  # ty: ignore[invalid-argument-type]


class Pending:
    def __init__(self, *ids: str) -> None:
        self.events = [sent(id) for id in ids]
        self.acked: list[str] = []

    def next_event(self) -> Event | None:
        return self.events[0] if self.events else None

    def ack(self, id: str) -> None:
        self.acked.append(id)
        self.events = [event for event in self.events if event.id != id]


def test_drain_events_acknowledges_each_event_after_recording_it() -> None:
    source = Pending("a", "b")
    recorded: list[str] = []

    pigeon.drain_events(source, lambda event: recorded.append(event.id))

    assert recorded == ["a", "b"]
    assert source.acked == ["a", "b"]


def test_an_event_that_fails_to_record_stays_pending() -> None:
    source = Pending("a", "b")

    def record(event: Event) -> None:
        if event.id == "b":
            raise OSError("disk full")

    with pytest.raises(OSError):
        pigeon.drain_events(source, record)

    assert source.acked == ["a"]
    assert source.next_event() == source.events[0]
    assert source.events[0].id == "b"
