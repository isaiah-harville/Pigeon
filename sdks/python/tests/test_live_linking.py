# SPDX-License-Identifier: MPL-2.0
# Copyright (C) 2026 Pigeon contributors.

import asyncio
from pathlib import Path

import pytest
from test_quickstart import MemoryStore, live_relay, online, wait_until

from pigeon import (
    EventBody,
    GroupUpgradeStep,
    LinkedDevice,
    LinkStep,
    MessagingClient,
    MessagingError,
    PendingLink,
)

LINKING_SECONDS = 300


# --8<-- [start:step]
def link_prompt(client: MessagingClient) -> str | None:
    """What to show, each time you have read the events, and after your own calls."""
    link = client.pending_link()
    if link is None:
        return None
    if isinstance(link.step, LinkStep.SHOW_CODE):
        return f"Type {link.step.code} on your other device"
    if isinstance(link.step, LinkStep.ENTER_CODE):
        return "Type the code that your other device shows"
    if isinstance(link.step, LinkStep.CONFIRM):
        return f"Link the device that calls itself {link.name}?"
    if isinstance(link.step, LinkStep.FINISHING):
        return "Confirm on your other device"
    return "Connecting"


def is_linked(client: MessagingClient) -> bool:
    """Whether the link worked, once `pending_link` is empty on the new device."""
    return any(device.is_this_device for device in client.linked_devices())


# --8<-- [end:step]


# --8<-- [start:confirm]
def confirm(client: MessagingClient, link: PendingLink) -> None:
    """Called when the user agreed to the prompt and typed their passphrase."""
    if isinstance(link.step, LinkStep.CONFIRM) and link.device is not None:
        client.confirm_link(link.device)


# --8<-- [end:confirm]


# --8<-- [start:remove]
def linked_by(client: MessagingClient, device: LinkedDevice) -> list[LinkedDevice]:
    """The devices that `device` linked itself, to ask which are still the user's."""
    return [other for other in client.linked_devices() if other.linked_by == device.device]


def remove(client: MessagingClient, device: LinkedDevice, kept: list[LinkedDevice]) -> list[str]:
    """Removes a lost device, and returns what to tell the user."""
    done = client.unlink_device(device.device, [other.device for other in kept])
    names = [contact.name for contact in client.contacts() if contact.member_id in done.not_told]
    groups = [group.name for group in client.groups() if group.group_id in done.still_in_groups]
    return [
        *(f"{name} may still write to the removed device" for name in names),
        *(f"The removed device can still read {group}" for group in groups),
    ]


# --8<-- [end:remove]


# --8<-- [start:upgrade]
def upgrade_line(client: MessagingClient, group_id: str) -> str | None:
    """The line to show in a group's chat, each time you have read the events."""
    upgrade = client.group_upgrade(group_id)

    def names(member_ids: list[str]) -> str:
        known = {device.device: device.name for device in client.linked_devices()}
        known |= {contact.member_id: contact.name for contact in client.contacts()}
        unknown = "a device that is not in your contacts"
        return ", ".join(known.get(member_id, unknown) for member_id in member_ids)

    if upgrade.step == GroupUpgradeStep.STARTED:
        if upgrade.waiting_for:
            return f"Waiting for the app of {names(upgrade.waiting_for)}"
        return "A new group will take the place of this one."
    if upgrade.step == GroupUpgradeStep.UPGRADED:
        if upgrade.only_here:
            return f"A new group took the place of this one, without {names(upgrade.only_here)}"
        return "A new group took the place of this one."
    if upgrade.other_group is not None:
        return "This group took the place of an older one. Old messages are there."
    return None


# --8<-- [end:upgrade]


def got(store: MemoryStore, text: str) -> bool:
    return store.contains(lambda body: isinstance(body, EventBody.MESSAGE) and body.text == text)


def refuses_the_other_kind_of_code(old: MessagingClient, new: MessagingClient) -> None:
    with pytest.raises(MessagingError.Refused):
        old.scan_link_as_new(new.offer_link().text)
    with pytest.raises(MessagingError.Refused):
        new.scan_link(old.offer_link_as_existing().text)


async def link(old: MessagingClient, new: MessagingClient) -> None:
    old.scan_link(new.offer_link().text)

    def is_at(client: MessagingClient, step: type) -> bool:
        pending = client.pending_link()
        return pending is not None and isinstance(pending.step, step)

    await wait_until("a code", lambda: is_at(old, LinkStep.SHOW_CODE), LINKING_SECONDS)
    await wait_until("its turn", lambda: is_at(new, LinkStep.ENTER_CODE), LINKING_SECONDS)
    shown = old.pending_link()
    assert shown is not None
    assert isinstance(shown.step, LinkStep.SHOW_CODE)
    assert link_prompt(old) == f"Type {shown.step.code} on your other device"
    with pytest.raises(MessagingError.Refused):
        new.enter_link_code("1111 1111 1111")
    new.enter_link_code(shown.step.code)
    await wait_until("the prompt", lambda: is_at(old, LinkStep.CONFIRM), LINKING_SECONDS)
    asked = old.pending_link()
    assert asked is not None
    confirm(old, asked)
    await wait_until("the link", lambda: is_linked(new), LINKING_SECONDS)


async def scenario(home: Path, relay: str, relay_ca: str) -> None:
    ada, ada_events, ada_listener = await online("ada", "Ada", home, relay, relay_ca)
    phone, phone_events, phone_listener = await online("bob", "Bob", home, relay, relay_ca)
    tablet, tablet_events, tablet_listener = await online(
        "tablet", "Bob's tablet", home, relay, relay_ca
    )
    for client in (ada, phone, tablet):
        client.read_linked_devices()
    try:
        bob = ada.add_contact(phone.card_qr_payload(), True).member_id
        phone.add_contact(ada.card_qr_payload(), True)
        ada.send_text(bob, "one device")
        await wait_until("the first message", lambda: got(phone_events, "one device"))

        refuses_the_other_kind_of_code(phone, tablet)
        await link(phone, tablet)
        assert [device.name for device in phone.linked_devices()] == ["Bob", "Bob's tablet"]
        await wait_until("both devices", lambda: len(ada.contacts()) == 2, LINKING_SECONDS)
        chat = next(contact for contact in ada.contacts() if contact.member_id == bob)
        person = ada.person(chat.conversation_id)
        assert person is not None
        assert [device.member_id for device in person.devices] == [bob, tablet.member_id()]
        assert not person.is_verified
        assert person.account is None

        ada.send_text(bob, "two devices")
        for events in (phone_events, tablet_events):
            await wait_until(
                "the next message", lambda e=events: got(e, "two devices"), LINKING_SECONDS
            )

        lost = phone.linked_devices()[-1]
        assert linked_by(phone, lost) == []
        assert remove(phone, lost, []) == []

        def is_removed() -> bool:
            left = ada.person(chat.conversation_id)
            return left is not None and len(left.devices) == 1

        await wait_until("the removal", is_removed, LINKING_SECONDS)
        ada.send_text(bob, "one again")
        await wait_until("the last message", lambda: got(phone_events, "one again"))
        assert not got(tablet_events, "one again")
        assert ada_events.events
    finally:
        for client in (ada, phone, tablet):
            client.close()
        await asyncio.gather(ada_listener, phone_listener, tablet_listener)


def test_a_linked_device_gets_messages_until_it_is_removed(tmp_path: Path) -> None:
    relay, relay_ca = live_relay()
    asyncio.run(scenario(tmp_path, relay, relay_ca))
