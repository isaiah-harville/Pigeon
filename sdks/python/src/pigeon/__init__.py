# SPDX-License-Identifier: MPL-2.0
# Copyright (C) 2026 Pigeon contributors.

"""Pigeon's end-to-end encrypted messaging client.

Everything in `pigeon.ffi`, the bindings UniFFI generates from `pigeon-ffi`,
is re-exported here, with two helpers for the event contract, `updates` and
`drain_events`, and `progress` for an attachment transfer.
"""

from collections.abc import AsyncGenerator, Callable
from typing import Protocol

from pigeon.ffi import *  # noqa: F403
from pigeon.ffi import (
    AttachmentTransfer,
    ClientUpdate,
    Event,
    MessagingClient,
    TransferProgress,
    UpdateListener,
)


class EventSource(Protocol):
    def next_event(self) -> Event | None: ...

    def ack(self, id: str) -> None: ...


def updates(client: MessagingClient) -> AsyncGenerator[ClientUpdate]:
    """Updates from the relay connections, from this call on, starting with
    `EVENTS_READY` for events already pending. Each iterator gets every update.
    It ends when the client is closed, and it does not keep the client alive."""
    return _updates(client.listen())


async def _updates(listener: UpdateListener) -> AsyncGenerator[ClientUpdate]:
    try:
        while (update := await listener.next_update()) is not None:
            yield update
    finally:
        listener.cancel()


def drain_events(client: EventSource, record: Callable[[Event], None]) -> None:
    """Hands every pending event to `record` and acknowledges it once `record`
    returns. If `record` raises, that event stays pending and comes back, with
    the same id, on the next drain."""
    while (event := client.next_event()) is not None:
        record(event)
        client.ack(event.id)


async def progress(transfer: AttachmentTransfer) -> AsyncGenerator[TransferProgress]:
    """How much of an upload or a fetch is done, until it ends. A slow reader
    gets the newest count only. Read it from one task."""
    while (done := await transfer.next_progress()) is not None:
        yield done
