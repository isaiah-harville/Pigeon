# SPDX-License-Identifier: MPL-2.0
# Copyright (C) 2026 Pigeon contributors.

"""The Python quickstart, run against a real relay. `scripts/e2e.sh --python`
sets PIGEON_SDK_RELAY_URL and PIGEON_SDK_RELAY_CA; without them the test is
skipped. The embedding guide (crates/pigeon-client/docs/python.md) shows the marked
sections of this file."""

import asyncio
import logging
import os
import secrets
import time
from collections.abc import Callable
from pathlib import Path
from typing import Protocol

import pytest

# --8<-- [start:open]
import pigeon
from pigeon import ClientUpdate, Event, MessagingClient, MessagingConfig, MessagingError


def open_messaging(
    storage: Path, passphrase: str, name: str, relays: list[str], relay_ca: str | None
) -> MessagingClient:
    config = MessagingConfig(
        storage_dir=str(storage), passphrase=passphrase, relay_ca_file=relay_ca
    )
    if pigeon.messaging_identity_exists(str(storage)):
        return MessagingClient.open(config)
    return MessagingClient.create(config, name, relays)


# --8<-- [end:open]


# --8<-- [start:events]
log = logging.getLogger("pigeon.quickstart")


class StoreError(Exception):
    """An event could not be saved."""


class EventStore(Protocol):
    def record(self, event: Event) -> None:
        """Raises `StoreError` if the event is not saved."""


async def deliver_events(client: MessagingClient, store: EventStore) -> None:
    async for update in pigeon.updates(client):
        if isinstance(update, ClientUpdate.EVENTS_READY):
            drain(client, store)
        elif isinstance(update, ClientUpdate.STATUS):
            log.info("relay: %s", update.message)


def drain(client: MessagingClient, store: EventStore) -> None:
    try:
        pigeon.drain_events(client, store.record)
    except (
        StoreError,
        MessagingError.Closed,
        MessagingError.Core,
        MessagingError.KeysUnavailable,
        MessagingError.Storage,
    ):
        log.exception("an event stays pending until the next drain")


# --8<-- [end:events]


class MemoryStore:
    def __init__(self) -> None:
        self.events: dict[str, Event] = {}

    def record(self, event: Event) -> None:
        self.events[event.id] = event

    def contains(self, matches: Callable[[pigeon.EventBody], bool]) -> bool:
        return any(matches(event.body) for event in self.events.values())


DEADLINE_SECONDS = 30


async def wait_until(
    what: str, condition: Callable[[], bool], deadline_seconds: float = DEADLINE_SECONDS
) -> None:
    started = time.monotonic()
    while not condition():
        if time.monotonic() - started > deadline_seconds:
            pytest.fail(f"{what} did not happen within {deadline_seconds} s")
        await asyncio.sleep(0.02)


async def online(
    account: str, name: str, home: Path, relay: str, relay_ca: str
) -> tuple[MessagingClient, MemoryStore, asyncio.Task[None]]:
    client = await asyncio.to_thread(
        open_messaging, home / account, secrets.token_urlsafe(32), name, [relay], relay_ca
    )
    client.start()
    store = MemoryStore()
    return client, store, asyncio.create_task(deliver_events(client, store))


async def exchange(home: Path, relay: str, relay_ca: str) -> None:
    ada, ada_events, ada_listener = await online("ada", "Ada", home, relay, relay_ca)
    bob, bob_events, bob_listener = await online("bob", "Bob", home, relay, relay_ca)
    try:
        # --8<-- [start:send]
        bob_contact = ada.add_contact(bob.card_qr_payload(), True)
        bob.add_contact(ada.card_qr_payload(), True)
        message_id = ada.send_text(bob_contact.member_id, "hello, Bob")
        # --8<-- [end:send]

        await wait_until(
            "Bob records Ada's message",
            lambda: bob_events.contains(
                lambda body: (
                    isinstance(body, pigeon.EventBody.MESSAGE)
                    and body._from.name == "Ada"
                    and body.message_id == message_id
                    and body.text == "hello, Bob"
                )
            ),
        )
        await wait_until(
            "Ada records Bob's delivery receipt",
            lambda: ada_events.contains(
                lambda body: (
                    isinstance(body, pigeon.EventBody.DELIVERED) and body.message_id == message_id
                )
            ),
        )
        await send_a_photo(ada, bob, bob_events, home)
        await answer(ada, bob, ada_events, message_id)
    finally:
        ada.close()
        bob.close()
        await asyncio.gather(ada_listener, bob_listener)


async def send_a_photo(
    ada: MessagingClient, bob: MessagingClient, bob_events: MemoryStore, home: Path
) -> None:
    client, member_id = ada, bob.member_id()
    path = home / "beach.jpg"
    path.write_bytes(bytes(range(250)) * 1_200)
    # --8<-- [start:attachment]
    metadata = pigeon.AttachmentMetadata(media_type="image/jpeg", file_name="beach.jpg")
    transfer = pigeon.AttachmentTransfer()
    upload = asyncio.create_task(client.upload_attachment(member_id, str(path), metadata, transfer))
    async for done in pigeon.progress(transfer):
        log.info("%d of %d bytes", done.done, done.total)
    photo = await upload
    photo_id = client.send_message(member_id, "the beach", [photo])
    # --8<-- [end:attachment]
    await wait_until(
        "Bob records the photo",
        lambda: bob_events.contains(
            lambda body: (
                isinstance(body, pigeon.EventBody.MESSAGE)
                and body.message_id == photo_id
                and body.attachments == [photo]
            )
        ),
    )
    saved = home / "saved.jpg"
    await bob.fetch_attachment(photo, str(saved))
    assert saved.read_bytes() == path.read_bytes()


async def answer(
    ada: MessagingClient, bob: MessagingClient, ada_events: MemoryStore, message_id: str
) -> None:
    client, member_id = bob, ada.member_id()
    # --8<-- [start:content]
    reply_id = client.send_message(member_id, "hello, Ada", reply_quote="hello, Bob")
    client.send_reaction(member_id, message_id, "🕊️")
    # --8<-- [end:content]
    await wait_until(
        "Ada records the reply and the reaction",
        lambda: (
            ada_events.contains(
                lambda body: (
                    isinstance(body, pigeon.EventBody.MESSAGE)
                    and body.message_id == reply_id
                    and body.reply_quote == "hello, Bob"
                )
            )
            and ada_events.contains(
                lambda body: (
                    isinstance(body, pigeon.EventBody.REACTION)
                    and body.message_id == message_id
                    and body.reaction == "🕊️"
                )
            )
        ),
    )


def live_relay() -> tuple[str, str]:
    relay = os.environ.get("PIGEON_SDK_RELAY_URL")
    relay_ca = os.environ.get("PIGEON_SDK_RELAY_CA")
    if not relay or not relay_ca:
        pytest.skip(
            "set PIGEON_SDK_RELAY_URL and PIGEON_SDK_RELAY_CA; scripts/e2e.sh --python does"
        )
    return relay, relay_ca


def test_the_quickstart_delivers_a_message_and_its_receipt(tmp_path: Path) -> None:
    relay, relay_ca = live_relay()
    asyncio.run(exchange(tmp_path, relay, relay_ca))
