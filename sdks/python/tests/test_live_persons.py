# SPDX-License-Identifier: MPL-2.0
# Copyright (C) 2026 Pigeon contributors.

import asyncio
import logging
import secrets
from collections.abc import Callable
from pathlib import Path

from cryptography.hazmat.primitives.asymmetric.mldsa import MLDSA65PrivateKey
from directory_server import DeviceList
from test_quickstart import MemoryStore, deliver_events, live_relay, open_messaging, wait_until

from pigeon import (
    DirectoryAccount,
    EventBody,
    GroupDeviceChange,
    HistoryOption,
    HistoryStoreHandler,
    MessagingClient,
    MessagingError,
    OwnAction,
    PersonEvent,
    PinnedDirectory,
)

log = logging.getLogger("pigeon.persons")

DIRECTORY = "Example Accounts"
NOW = 1_700_000_000_000
OWN_DEVICES_SECONDS = 180


class AccountServer:
    def __init__(self) -> None:
        self.key = MLDSA65PrivateKey.generate()
        self.lists: dict[str, DeviceList] = {}
        self.signed: dict[str, bytes] = {}

    def _publish(self, listed: DeviceList) -> None:
        if self.lists.get(listed.account) != listed:
            self.lists[listed.account] = listed
            self.signed[listed.account] = listed.sign(self.key)

    async def put_card(self, account: str, card: bytes) -> None:
        listed = self.lists.get(account, DeviceList(DIRECTORY, account))
        self._publish(listed.put(card, NOW))

    def drop(self, account: str, member_id: str) -> None:
        self._publish(self.lists[account].drop(bytes.fromhex(member_id), NOW))

    async def device_list(self, account: str) -> bytes:
        return self.signed[account]


# --8<-- [start:sign-in]
async def sign_in(client: MessagingClient, server: AccountServer, account: str) -> None:
    client.set_account(account)
    await server.put_card(account, client.card())
    client.apply_device_list(await server.device_list(account))


# --8<-- [end:sign-in]


# --8<-- [start:chat]
async def start_chat(client: MessagingClient, server: AccountServer, account: str) -> str:
    person = client.apply_device_list(await server.device_list(account))
    client.add_person(person.person_id)
    return person.person_id


async def send(client: MessagingClient, server: AccountServer, person_id: str, text: str) -> str:
    await refresh(client, server, client.lists_to_refresh(person_id))
    return client.send_text(person_id, text)


async def refresh(
    client: MessagingClient, server: AccountServer, accounts: list[DirectoryAccount]
) -> None:
    for account in accounts:
        try:
            client.apply_device_list(await server.device_list(account.account))
        except MessagingError.Outdated:
            pass
        except (MessagingError.Untrusted, MessagingError.Invalid, OSError) as error:
            log.warning("the device list was not refreshed: %s", error)


# --8<-- [end:chat]


class Device:
    def __init__(
        self,
        home: Path,
        name: str,
        account: str,
        relay: str,
        relay_ca: str,
        server: AccountServer,
        keeps_history: bool = False,
        backup: HistoryStoreHandler | None = None,
    ) -> None:
        self.account = account
        self.server = server
        self.keeps_history = keeps_history
        self.backup = backup
        passphrase = secrets.token_urlsafe(32)
        self.open = lambda: open_messaging(home / name, passphrase, name, [relay], relay_ca)
        self.store = MemoryStore()
        self.go_online()

    def go_online(self) -> None:
        client = self.open()
        public_key = self.server.key.public_key().public_bytes_raw()
        if self.keeps_history:
            client.use_history(HistoryOption.THIS_DEVICE)
        if self.backup is not None:
            client.use_backed_up_history(self.backup)
        # --8<-- [start:pin]
        client.pin_directory(PinnedDirectory(name="Example Accounts", keys=[public_key]))
        client.start()
        # --8<-- [end:pin]
        self.client = client
        self.id = client.member_id()
        self.listener = asyncio.create_task(deliver_events(client, self.store))

    async def expect(self, what: str, matches: Callable[[EventBody], bool]) -> None:
        await wait_until(what, lambda: self.store.contains(matches), OWN_DEVICES_SECONDS)

    async def update(self, *accounts: str) -> None:
        wanted = [DirectoryAccount(directory=DIRECTORY, account=name) for name in accounts]
        await refresh(self.client, self.server, wanted)

    async def close(self) -> None:
        self.client.close()
        await self.listener

    async def restart(self) -> None:
        await self.close()
        self.go_online()


def message(text: str, conversation: str) -> Callable[[EventBody], bool]:
    return lambda body: (
        isinstance(body, EventBody.MESSAGE)
        and body.text == text
        and body._from.conversation_id == conversation
    )


def own_message(text: str, conversation: str) -> Callable[[EventBody], bool]:
    def matches(body: EventBody) -> bool:
        if not isinstance(body, EventBody.PERSON):
            return False
        event = body.event
        return (
            isinstance(event, PersonEvent.OWN_DEVICE)
            and event.conversation_id == conversation
            and isinstance(event.action, OwnAction.MESSAGE)
            and event.action.text == text
        )

    return matches


def group_message(text: str, author: str, is_me: bool = False) -> Callable[[EventBody], bool]:
    return lambda body: (
        isinstance(body, EventBody.GROUP_MESSAGE)
        and body.text == text
        and body._from.author() == author
        and body._from.is_me == is_me
    )


def device_change(device: Device, change: GroupDeviceChange) -> Callable[[EventBody], bool]:
    def matches(body: EventBody) -> bool:
        if not isinstance(body, EventBody.PERSON):
            return False
        event = body.event
        return (
            isinstance(event, PersonEvent.GROUP_DEVICE_CHANGED)
            and event.device == device.id
            and event.change == change
        )

    return matches


async def wait_for_group(devices: list[Device], group: str) -> None:
    expected = {device.id for device in devices}

    def has_everyone(device: Device) -> bool:
        groups = {known.group_id: known for known in device.client.groups()}
        return (
            group in groups
            and set(groups[group].members) == expected
            and all(person.is_confirmed for person in groups[group].persons)
        )

    await wait_until(
        f"a group of {len(devices)} devices",
        lambda: all(has_everyone(device) for device in devices),
        OWN_DEVICES_SECONDS,
    )


async def scenario(home: Path, relay: str, relay_ca: str) -> None:
    server = AccountServer()
    online: list[Device] = []

    async def device(name: str, account: str) -> Device:
        opened = Device(home, name, account, relay, relay_ca, server)
        online.append(opened)
        await sign_in(opened.client, server, account)
        return opened

    try:
        ada = await device("Ada", "ada")
        phone = await device("Bob's phone", "bob")
        laptop = await device("Bob's laptop", "bob")
        await phone.update("bob")
        bob = await start_chat(ada.client, server, "bob")
        for own in (phone, laptop):
            ada_id = await start_chat(own.client, server, "ada")

        await send(ada.client, server, bob, "to both")
        for own in (phone, laptop):
            await own.expect("Ada's message", message("to both", ada_id))
        await send(phone.client, server, ada_id, "from the phone")
        await ada.expect("the phone's message", message("from the phone", bob))
        await laptop.expect("this user's copy", own_message("from the phone", ada_id))

        def reached() -> list[str]:
            contacts = ada.client.contacts()
            return [contact.member_id for contact in contacts if contact.chat_open]

        await wait_until("Ada has an open chat with Bob", lambda: phone.id in reached())
        await ada.client.create_group("Birds", [phone.id], relay)
        await wait_until("the group", lambda: len(ada.client.groups()) == 1)
        group = ada.client.groups()[0].group_id
        await wait_for_group([ada, phone, laptop], group)
        phone.client.send_group_text(group, "hello, birds")
        await ada.expect("Bob's group message", group_message("hello, birds", bob))
        await laptop.expect("the copy", group_message("hello, birds", bob, is_me=True))

        tablet = await device("Bob's tablet", "bob")
        await start_chat(tablet.client, server, "ada")
        for other in (ada, phone, laptop):
            await other.update("bob")
        await wait_for_group([ada, phone, laptop, tablet], group)
        await ada.expect("the notice", device_change(tablet, GroupDeviceChange.JOINED))
        await send(ada.client, server, bob, "to all three")
        await tablet.expect("Ada's message", message("to all three", ada_id))

        server.drop("bob", laptop.id)
        for other in (ada, phone, tablet):
            await other.update("bob")
        await wait_for_group([ada, phone, tablet], group)
        await ada.expect("the notice", device_change(laptop, GroupDeviceChange.REMOVED))
        await send(ada.client, server, bob, "without the laptop")
        ada.client.send_group_text(group, "a smaller group")
        for own in (phone, tablet):
            await own.expect("Ada's message", message("without the laptop", ada_id))
            await own.expect("Ada's group message", group_message("a smaller group", ada_id))
        assert not laptop.store.contains(message("without the laptop", ada_id))
        assert not laptop.store.contains(group_message("a smaller group", ada_id))
    finally:
        for opened in online:
            await opened.close()


def test_a_person_with_two_devices_chats_while_one_is_added_and_one_dropped(tmp_path: Path) -> None:
    relay, relay_ca = live_relay()
    asyncio.run(scenario(tmp_path, relay, relay_ca))
