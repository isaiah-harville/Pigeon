# SPDX-License-Identifier: MPL-2.0
# Copyright (C) 2026 Pigeon contributors.

import asyncio
from pathlib import Path

import pytest
from test_live_persons import (
    OWN_DEVICES_SECONDS,
    AccountServer,
    Device,
    message,
    send,
    sign_in,
    start_chat,
)
from test_quickstart import live_relay, wait_until

from pigeon import (
    ApprovalStatus,
    DeviceApproval,
    EventBody,
    HistoryBody,
    HistoryDirection,
    MessagingClient,
    MessagingError,
    PersonEvent,
)

OLD = ["one", "two", "three"]


# --8<-- [start:ask]
def ask_for_old_messages(client: MessagingClient) -> None:
    client.ask_for_old_messages("Bob's tablet", "Tablet")


def codes_to_show(client: MessagingClient) -> list[str]:
    """What the new device shows after `HISTORY_CODE_READY`."""
    return [
        f"On {code.name}, approve this device if it shows {code.code}"
        for code in client.history_codes()
        if code.code is not None
    ]


# --8<-- [end:ask]


# --8<-- [start:approve]
async def approve(
    client: MessagingClient, server: AccountServer, account: str, prompt: DeviceApproval
) -> None:
    """Called when the user approves a prompt that showed `prompt.code`."""
    if prompt.code is None:
        return
    try:
        client.approve_history(prompt.device, prompt.code)
    except MessagingError.DeviceListTooOld:
        client.apply_device_list(await server.device_list(account))
        client.approve_history(prompt.device, prompt.code)


# --8<-- [end:approve]


def was_told(device: Device, kind: type) -> bool:
    return device.store.contains(
        lambda body: isinstance(body, EventBody.PERSON) and isinstance(body.event, kind)
    )


def texts(device: Device) -> list[str]:
    client = device.client
    return [
        message.body.text
        for chat in client.history_conversations()
        for message in client.history_messages(chat, None, 50)
        if isinstance(message.body, HistoryBody.TEXT)
    ]


async def scenario(home: Path, relay: str, relay_ca: str) -> None:
    server = AccountServer()
    online: list[Device] = []

    async def device(name: str, account: str) -> Device:
        opened = Device(home, name, account, relay, relay_ca, server, keeps_history=True)
        online.append(opened)
        await sign_in(opened.client, server, account)
        return opened

    try:
        ada = await device("Ada", "ada")
        phone = await device("Bob's phone", "bob")
        bob = await start_chat(ada.client, server, "bob")
        ada_id = await start_chat(phone.client, server, "ada")
        for text in OLD:
            await send(ada.client, server, bob, text)
            await phone.expect("an old message", message(text, ada_id))

        tablet = await device("Bob's tablet", "bob")
        ghost = await device("Someone else's device", "bob")
        laptop = await device("Bob's laptop", "bob")
        added = [tablet, ghost, laptop]
        for other in [ada, phone, *added]:
            await other.update("bob")
        for new in added:
            await start_chat(new.client, server, "ada")
            ask_for_old_messages(new.client)

        def prompts() -> dict[str, DeviceApproval]:
            return {prompt.device: prompt for prompt in phone.client.pending_approvals()}

        def all_show_codes() -> bool:
            shown = [prompt.code for prompt in prompts().values()]
            return len(shown) == len(added) and all(shown)

        await wait_until("three prompts", all_show_codes, OWN_DEVICES_SECONDS)
        await wait_until(
            "a code on each new device",
            lambda: all(was_told(new, PersonEvent.HISTORY_CODE_READY) for new in added),
            OWN_DEVICES_SECONDS,
        )
        assert was_told(phone, PersonEvent.HISTORY_APPROVAL_WANTED)
        wanted, fake = prompts()[tablet.id], prompts()[ghost.id]
        assert (wanted.name, wanted.model) == (fake.name, fake.model)
        code = wanted.code
        assert code is not None
        assert any(line.endswith(code) for line in codes_to_show(tablet.client))
        assert not any(line.endswith(code) for line in codes_to_show(ghost.client))
        with pytest.raises(MessagingError.Refused):
            phone.client.approve_history(ghost.id, code)
        phone.client.decline_history(laptop.id)
        await approve(phone.client, server, "bob", wanted)

        assert [sync.is_finished for sync in phone.client.history_transfers()] == [False]
        for restarted in (phone, tablet):
            await restarted.restart()

        def has_all() -> bool:
            return any(
                sync.direction == HistoryDirection.RECEIVING
                and sync.is_finished
                and sync.messages == len(OLD)
                for sync in tablet.client.history_transfers()
            )

        await wait_until("the old messages", has_all, OWN_DEVICES_SECONDS)
        await send(ada.client, server, bob, "a later one")
        for new in added:
            await new.expect("the new message", message("a later one", ada_id))
        assert texts(tablet) == [*OLD, "a later one"]
        assert texts(ghost) == ["a later one"]
        assert texts(laptop) == ["a later one"]
        assert {device: prompt.status for device, prompt in prompts().items()} == {
            ghost.id: ApprovalStatus.WAITING,
            laptop.id: ApprovalStatus.NOT_NOW,
        }
    finally:
        for opened in online:
            await opened.close()


def test_only_the_approved_device_gets_old_messages_though_both_restart(tmp_path: Path) -> None:
    relay, relay_ca = live_relay()
    asyncio.run(scenario(tmp_path, relay, relay_ca))
