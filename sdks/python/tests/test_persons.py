# SPDX-License-Identifier: MPL-2.0
# Copyright (C) 2026 Pigeon contributors.

"""People with several devices, with lists that the sample directory server
signs. No relay is needed."""

from pathlib import Path

import pytest
from cryptography.hazmat.primitives.asymmetric.mldsa import MLDSA65PrivateKey
from directory_server import DeviceList

import pigeon
from pigeon import DirectoryAccount, MemberRef, MessagingClient, MessagingConfig, MessagingError

DIRECTORY = "Example Accounts"
RELAY = "wss://relay.invalid"
NOW = 1_700_000_000_000
KEY = MLDSA65PrivateKey.generate()
BOB = DirectoryAccount(directory=DIRECTORY, account="bob")
EMPTY = DeviceList(DIRECTORY, "bob")


def pinned(*keys: MLDSA65PrivateKey) -> pigeon.PinnedDirectory:
    public_keys = [key.public_key().public_bytes_raw() for key in keys]
    return pigeon.PinnedDirectory(name=DIRECTORY, keys=public_keys)


def create(home: Path, name: str) -> MessagingClient:
    config = MessagingConfig(
        storage_dir=str(home / name), passphrase="correct horse", relay_ca_file=None
    )
    client = MessagingClient.create(config, name, [RELAY])
    client.pin_directory(pinned(KEY))
    return client


def test_a_servers_list_shows_the_person_and_their_devices(tmp_path: Path) -> None:
    ada, phone, tablet = (create(tmp_path, name) for name in ("Ada", "Phone", "Tablet"))
    listed = EMPTY.put(phone.card(), NOW).put(tablet.card(), NOW)

    bob = ada.apply_device_list(listed.sign(KEY))

    assert (bob.person_id, bob.account) == (BOB.person_id(), BOB)
    assert [(device.name, device.added_version) for device in bob.devices] == [
        ("Phone", 1),
        ("Tablet", 2),
    ]
    assert bob.list is not None
    assert (bob.list.version, bob.list.issued_at_ms) == (2, NOW)
    assert not bob.is_verified
    assert ada.person(bob.person_id) == bob


def test_a_refused_list_raises_what_the_app_must_do(tmp_path: Path) -> None:
    ada, phone, tablet = (create(tmp_path, name) for name in ("Ada", "Phone", "Tablet"))
    first = EMPTY.put(phone.card(), NOW)
    second = first.put(tablet.card(), NOW)
    ada.apply_device_list(second.sign(KEY))

    with pytest.raises(MessagingError.Outdated):
        ada.apply_device_list(first.sign(KEY))
    with pytest.raises(MessagingError.Untrusted):
        ada.apply_device_list(second.put(ada.card(), NOW).sign(MLDSA65PrivateKey.generate()))
    with pytest.raises(MessagingError.Invalid):
        ada.apply_device_list(first.put(ada.card(), NOW).sign(KEY))


def test_a_person_is_added_written_to_and_blocked_by_their_id(tmp_path: Path) -> None:
    ada, phone = (create(tmp_path, name) for name in ("Ada", "Phone"))
    ada.set_account("ada")
    assert ada.account() == DirectoryAccount(directory=DIRECTORY, account="ada")
    bob = ada.apply_device_list(EMPTY.put(phone.card(), NOW).sign(KEY)).person_id
    with pytest.raises(MessagingError.Refused):
        ada.send_text(bob, "too early")

    ada.add_person(bob)
    ada.send_text(bob, "hello")
    assert [wanted.account for wanted in ada.lists_to_refresh(bob)] == ["ada"]

    ada.block_person(bob, "Bob")
    assert [blocked.account for blocked in ada.blocked()] == [BOB]
    ada.unblock(bob)
    assert not ada.is_blocked(bob)


def test_a_device_can_be_called_not_mine(tmp_path: Path) -> None:
    phone, unknown = (create(tmp_path, name) for name in ("Phone", "Unknown"))
    phone.set_account("bob")
    first = EMPTY.put(phone.card(), NOW)
    phone.apply_device_list(first.sign(KEY))
    phone.apply_device_list(first.put(unknown.card(), NOW).sign(KEY))

    phone.reject_device(unknown.member_id())

    me = phone.person(BOB.person_id())
    assert me is not None
    assert [(device.name, device.is_rejected) for device in me.devices] == [
        ("Phone", False),
        ("Unknown", True),
    ]


def test_a_directory_key_has_the_id_a_held_group_names() -> None:
    key = KEY.public_key().public_bytes_raw()
    assert len(pigeon.directory_key_id(key)) == 64
    with pytest.raises(MessagingError.Invalid):
        pigeon.directory_key_id(key[1:])


def test_a_group_member_is_shown_as_the_person_when_known() -> None:
    assert MemberRef(member_id="device", person_id="person", is_me=False).author() == "person"
    assert MemberRef(member_id="device", person_id=None, is_me=False).author() == "device"
