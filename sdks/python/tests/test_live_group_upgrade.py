# SPDX-License-Identifier: MPL-2.0
# Copyright (C) 2026 Pigeon contributors.

import asyncio
from pathlib import Path

import pytest
from test_live_linking import upgrade_line
from test_quickstart import MemoryStore, live_relay, online, wait_until

from pigeon import EventBody, GroupUpgradeStep, MessagingError


async def scenario(home: Path, relay: str, relay_ca: str) -> None:
    ada, ada_events, ada_listener = await online("ada", "Ada", home, relay, relay_ca)
    bob, bob_events, bob_listener = await online("bob", "Bob", home, relay, relay_ca)

    def has(store: MemoryStore, kind: type) -> bool:
        return store.contains(lambda body: isinstance(body, kind))

    try:
        bob_id = ada.add_contact(bob.card_qr_payload(), True).member_id
        bob.add_contact(ada.card_qr_payload(), True)
        ada.send_text(bob_id, "hi")
        await wait_until("the first message", lambda: has(bob_events, EventBody.MESSAGE))
        await ada.create_group("Birds", [bob_id], relay)
        for events in (ada_events, bob_events):
            await wait_until("the group", lambda e=events: has(e, EventBody.GROUP_CREATED))
        old = ada.groups()[0].group_id

        for client in (ada, bob):
            client.read_linked_devices()
        assert ada.group_upgrade(old).step == GroupUpgradeStep.READY
        with pytest.raises(MessagingError.Refused):
            await bob.upgrade_group(old)
        await ada.upgrade_group(old)
        assert upgrade_line(ada, old) == "Waiting for the app of Bob"
        bob.send_group_text(old, "still here")

        for client in (ada, bob):
            await wait_until("the new group", lambda c=client: len(c.groups()) == 2)
            assert upgrade_line(client, old) == "A new group took the place of this one."
            new = client.group_upgrade(old).other_group
            assert new is not None
            assert client.group_upgrade(new).other_group == old
            assert len(client.group(new).persons) == 2
            with pytest.raises(MessagingError.Refused):
                client.send_group_text(old, "too late")
    finally:
        for client in (ada, bob):
            client.close()
        await asyncio.gather(ada_listener, bob_listener)


def test_a_group_is_replaced_once_every_app_reads_linked_devices(tmp_path: Path) -> None:
    relay, relay_ca = live_relay()
    asyncio.run(scenario(tmp_path, relay, relay_ca))
