# SPDX-License-Identifier: MPL-2.0
# Copyright (C) 2026 Pigeon contributors.

"""Keeps and signs the list of one account's devices, for a server whose
clients embed Pigeon. The device directory guide
(crates/pigeon-client/docs/directory.md) shows this file. `protoc` makes
`person_pb2` and `identity_pb2` from Pigeon's schema."""

from dataclasses import dataclass, replace

from cryptography.hazmat.primitives.asymmetric.mldsa import MLDSA65PrivateKey
from google.protobuf.message import DecodeError
from identity_pb2 import ContactCard
from person_pb2 import AccountName, ListedDevice, SignedDeviceList
from person_pb2 import DeviceList as DeviceListMessage

SIGNATURE_DOMAIN = b"pigeon.device-list.v1"
CARD_VERSION = 4
MAX_CARD_BYTES = 600
MEMBER_ID_BYTES = 48
MAILBOX_BYTES = 32
MAX_DEVICES = 8


@dataclass(frozen=True)
class Device:
    member_id: bytes
    card: bytes
    """What the device uploaded, byte for byte."""
    added_version: int
    """The list version that put the device on the list."""


@dataclass(frozen=True)
class DeviceList:
    """What the server stores for an account."""

    directory: str
    account: str
    version: int = 0
    issued_at_ms: int = 0
    devices: tuple[Device, ...] = ()

    def put(self, card: bytes, now_ms: int) -> "DeviceList":
        """Lists the device whose card this is, or takes its new card. The same
        card again changes nothing."""
        id = member_id(card)
        listed = next((device for device in self.devices if device.member_id == id), None)
        if listed and listed.card == card:
            return self
        version = self.version + 1
        device = Device(id, card, listed.added_version if listed else version)
        others = [other for other in self.devices if other.member_id != id]
        if len(others) == MAX_DEVICES:
            raise ValueError(f"an account has at most {MAX_DEVICES} devices")
        devices = tuple(sorted([*others, device], key=lambda device: device.member_id))
        return replace(self, version=version, issued_at_ms=now_ms, devices=devices)

    def drop(self, member_id: bytes, now_ms: int) -> "DeviceList":
        """Takes a device off the list. If it signs in again, `put` gives it a
        new `added_version`, which tells it that it was off the list."""
        devices = tuple(device for device in self.devices if device.member_id != member_id)
        if devices == self.devices:
            return self
        return replace(self, version=self.version + 1, issued_at_ms=now_ms, devices=devices)

    # --8<-- [start:sign]
    def body(self) -> bytes:
        return DeviceListMessage(
            account=AccountName(directory=self.directory, account=self.account),
            version=self.version,
            issued_at_ms=self.issued_at_ms,
            devices=[
                ListedDevice(contact_card=device.card, added_version=device.added_version)
                for device in self.devices
            ],
        ).SerializeToString()

    def sign(self, key: MLDSA65PrivateKey) -> bytes:
        """The bytes to store and to serve for this version. Sign a version
        once: clients take two encodings of one version for two lists."""
        if self.version == 0:
            raise ValueError("the account never had a device, so it has no list")
        body = self.body()
        signature = key.sign(SIGNATURE_DOMAIN + body)
        return SignedDeviceList(body=body, signature=signature).SerializeToString()

    # --8<-- [end:sign]


def member_id(card: bytes) -> bytes:
    """The id a device is listed by. One bad card makes clients refuse the whole
    list, so this refuses a card that is clearly not one."""
    if len(card) > MAX_CARD_BYTES:
        raise ValueError("not a Pigeon contact card")
    try:
        parsed = ContactCard.FromString(card)
    except DecodeError as error:
        raise ValueError("not a Pigeon contact card") from error
    if (parsed.version, len(parsed.member_id), len(parsed.mailbox_address)) != (
        CARD_VERSION,
        MEMBER_ID_BYTES,
        MAILBOX_BYTES,
    ):
        raise ValueError("not a Pigeon contact card")
    return parsed.member_id
