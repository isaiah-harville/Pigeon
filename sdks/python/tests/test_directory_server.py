# SPDX-License-Identifier: MPL-2.0
# Copyright (C) 2026 Pigeon contributors.

"""The sample directory server against the golden lists, which the Rust client's
own tests accept."""

import json
from pathlib import Path

import pytest
from cryptography.hazmat.primitives.asymmetric.mldsa import MLDSA65PrivateKey
from directory_server import SIGNATURE_DOMAIN, Device, DeviceList, member_id
from person_pb2 import SignedDeviceList

GOLDEN = Path(__file__).parents[3] / "proto/directory/device-list-v1"
KEYS = json.loads((GOLDEN / "keys.json").read_text())
ACCEPTED = {
    path.stem: case
    for path in sorted(GOLDEN.glob("accepted-*.json"))
    if "body" in (case := json.loads(path.read_text()))
}
CARDS = [
    bytes.fromhex(device["contact_card"])
    for device in ACCEPTED["accepted-eight-devices"]["devices"]
]
NOW = 1_700_000_000_000
EMPTY = DeviceList("Example Accounts", "ada")


@pytest.mark.parametrize("case", ACCEPTED.values(), ids=ACCEPTED.keys())
def test_a_golden_list_is_encoded_byte_for_byte_and_signed(case: dict) -> None:
    cards = [bytes.fromhex(device["contact_card"]) for device in case["devices"]]
    devices = tuple(
        Device(member_id(card), card, device["added_version"])
        for card, device in zip(cards, case["devices"], strict=True)
    )
    assert [device.member_id.hex() for device in devices] == [
        device["member_id"] for device in case["devices"]
    ]
    listed = DeviceList(
        KEYS["directory"], case["account"], case["version"], case["issued_at_ms"], devices
    )
    assert listed.body().hex() == case["body"]

    keys = KEYS[case["signed_by"]]
    key = MLDSA65PrivateKey.from_seed_bytes(bytes.fromhex(keys["seed"]))
    assert key.public_key().public_bytes_raw().hex() == keys["public_key"]
    signed = SignedDeviceList.FromString(listed.sign(key))
    assert signed.body.hex() == case["body"]
    key.public_key().verify(signed.signature, SIGNATURE_DOMAIN + signed.body)


def test_a_device_listed_again_gets_the_version_that_lists_it_again() -> None:
    listed = EMPTY.put(CARDS[1], NOW).put(CARDS[0], NOW)
    phone, tablet = listed.devices
    assert (phone.card, phone.added_version, tablet.added_version) == (CARDS[0], 2, 1)

    dropped = listed.drop(phone.member_id, NOW)
    assert (dropped.version, dropped.devices) == (3, (tablet,))

    again = dropped.put(CARDS[0], NOW)
    assert (again.version, again.devices[0].added_version) == (4, 4)


def test_a_new_card_raises_the_version_and_keeps_when_the_device_was_added() -> None:
    listed = EMPTY.put(CARDS[0], NOW)
    assert listed.put(CARDS[0], NOW + 1) is listed
    # An unknown field stands in for any change to the card.
    changed = CARDS[0] + b"\xa0\x06\x01"
    renewed = listed.put(changed, NOW)
    assert renewed.version == 2
    assert [(device.card, device.added_version) for device in renewed.devices] == [(changed, 1)]


def test_dropping_a_device_that_is_not_listed_changes_nothing() -> None:
    listed = EMPTY.put(CARDS[0], NOW)
    assert listed.drop(b"someone else", NOW) is listed


def test_what_clients_would_refuse_is_refused() -> None:
    with pytest.raises(ValueError, match="never had a device"):
        EMPTY.sign(MLDSA65PrivateKey.generate())
    for bad in [b"", b"not a card", CARDS[0][:-1], bytes(601)]:
        with pytest.raises(ValueError, match="contact card"):
            EMPTY.put(bad, NOW)
    full = EMPTY
    for card in CARDS:
        full = full.put(card, NOW)
    first = member_id(CARDS[0])
    ninth = CARDS[0].replace(first, bytes([first[0] ^ 0xFF]) + first[1:])
    with pytest.raises(ValueError, match="at most 8"):
        full.put(ninth, NOW)
