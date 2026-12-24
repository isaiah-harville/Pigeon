# SPDX-License-Identifier: MPL-2.0
# Copyright (C) 2026 Pigeon contributors.

import asyncio
import shutil
from datetime import datetime
from pathlib import Path
from typing import cast

import pytest
from test_live_approval import texts
from test_live_persons import AccountServer, Device, message, send, sign_in, start_chat
from test_quickstart import live_relay

from pigeon import (
    HistoryBackup,
    HistoryChanges,
    HistoryEntry,
    HistoryStoreAnswer,
    HistoryStoreCall,
    HistoryStoreHandler,
    HistoryStoreRequest,
    MessagingClient,
    MessagingError,
    RecoveryCopy,
    RecoveryPhase,
)


# --8<-- [start:store]
class BackupStore(HistoryStoreHandler):
    """Keep these three tables on your server, for each account."""

    def __init__(self, account: str) -> None:
        self.account = account
        self.entries: dict[bytes, HistoryEntry] = {}
        self.media: dict[bytes, bytes] = {}
        self.copies: dict[bytes, RecoveryCopy] = {}

    def begin(self, request: HistoryStoreRequest) -> None:
        request.answer(cast(HistoryStoreAnswer, self.serve(request.call())))

    def serve(self, call: HistoryStoreCall) -> object:
        match call:
            case HistoryStoreCall.OWNER():
                return HistoryStoreAnswer.OWNER(self.account.encode())
            case HistoryStoreCall.PUT(entries=entries):
                self.entries |= {entry.name: entry for entry in entries}
            case HistoryStoreCall.REMOVE(names=names):
                for name in names:
                    self.entries.pop(name, None)
            case HistoryStoreCall.CHANGES():
                every = list(self.entries.values())
                changes = HistoryChanges(entries=every, cursor=b"", more=False)
                return HistoryStoreAnswer.CHANGES(changes)
            case HistoryStoreCall.PUT_MEDIA(id=id, sealed=sealed):
                self.media[id] = sealed
            case HistoryStoreCall.MEDIA(id=id):
                return HistoryStoreAnswer.MEDIA(self.media.get(id))
            case HistoryStoreCall.REMOVE_MEDIA(ids=ids):
                for id in ids:
                    self.media.pop(id, None)
            case HistoryStoreCall.CLEAR():
                self.entries.clear()
                self.media.clear()
            case HistoryStoreCall.RECOVERY_COPIES():
                return HistoryStoreAnswer.RECOVERY_COPIES(list(self.copies.values()))
            case HistoryStoreCall.PUT_RECOVERY_COPY(copy=copy):
                self.copies[copy.name] = copy
            case HistoryStoreCall.REMOVE_RECOVERY_COPIES(names=names):
                for name in names:
                    self.copies.pop(name, None)
        return HistoryStoreAnswer.DONE()


# --8<-- [end:store]


# --8<-- [start:sync]
async def sync(client: MessagingClient) -> None:
    while (await client.sync_history()).more:
        pass


# --8<-- [end:sync]


# --8<-- [start:turn-on]
def new_key(client: MessagingClient) -> str:
    """Show it once, on a screen that asks the user to write it down."""
    return client.create_recovery_key()


async def confirm(client: MessagingClient, typed: str) -> str | None:
    """Returns what is wrong with what the user typed back."""
    try:
        client.confirm_recovery_key(typed)
    except MessagingError.Invalid as error:
        return str(error)
    await sync(client)
    return None


# --8<-- [end:turn-on]


# --8<-- [start:restore]
async def find(client: MessagingClient, typed: str) -> tuple[HistoryBackup | None, str]:
    try:
        backup = await client.find_history_backup(typed)
    except MessagingError.Invalid as error:
        return None, f"Check what you typed: {error}"
    except MessagingError.WrongRecoveryKey as error:
        return None, f"This key does not open your backup: {error}"
    except MessagingError.Unknown:
        return None, "There is no backup in this account."
    if backup.backed_up_at_ms is None:
        return backup, "This backup was never finished. Restore what is there?"
    day = datetime.fromtimestamp(backup.backed_up_at_ms / 1000).date()
    return backup, f"Restore your messages up to {day}?"


async def restore(client: MessagingClient, typed: str) -> None:
    """Called when the user agreed to the date."""
    await client.restore_history(typed)
    await sync(client)


# --8<-- [end:restore]


async def scenario(home: Path, relay: str, relay_ca: str) -> None:
    server = AccountServer()
    store = BackupStore("bob")
    online: list[Device] = []

    async def device(name: str, account: str, kept_in: BackupStore | None) -> Device:
        opened = Device(home, name, account, relay, relay_ca, server, backup=kept_in)
        online.append(opened)
        await sign_in(opened.client, server, account)
        return opened

    try:
        ada = await device("Ada", "ada", None)
        phone = await device("Bob's phone", "bob", store)
        bob = await start_chat(ada.client, server, "bob")
        ada_id = await start_chat(phone.client, server, "ada")
        for text in ("one", "two"):
            await send(ada.client, server, bob, text)
            await phone.expect("a message", message(text, ada_id))
        await sync(phone.client)
        assert not store.entries, "nothing leaves before the user has a key"

        shown = new_key(phone.client)
        mistake = await confirm(phone.client, shown[:-1] + ("0" if shown[-1] != "0" else "1"))
        assert mistake is not None
        assert shown not in mistake
        assert await confirm(phone.client, shown.lower().replace(" ", "-")) is None
        assert phone.client.recovery_status().phase == RecoveryPhase.ON()

        await phone.close()
        online.remove(phone)
        shutil.rmtree(home / "Bob's phone")

        tablet = await device("Bob's tablet", "bob", store)
        other = await device("Eve's phone", "eve", BackupStore("eve"))
        backup, says = await find(tablet.client, new_key(other.client))
        assert backup is None and "does not open" in says
        backup, says = await find(tablet.client, shown)
        assert backup is not None and "up to" in says
        await restore(tablet.client, shown)
        assert texts(tablet) == ["one", "two"]
        assert not tablet.client.contacts(), "it trusts nobody"

        tablet.client.turn_off_recovery()
        await sync(tablet.client)
        assert not store.entries
        assert texts(tablet) == ["one", "two"], "they stay on the device"
        with pytest.raises(MessagingError.WrongRecoveryKey):
            await tablet.client.find_history_backup(shown)
    finally:
        for opened in online:
            await opened.close()


def test_a_recovery_key_brings_old_messages_back_after_every_device_is_lost(
    tmp_path: Path,
) -> None:
    relay, relay_ca = live_relay()
    asyncio.run(scenario(tmp_path, relay, relay_ca))
