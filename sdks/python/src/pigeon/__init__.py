# SPDX-License-Identifier: MPL-2.0
# Copyright (C) 2026 Pigeon contributors.

"""Pigeon's end-to-end encrypted messaging client.

Everything in `pigeon.ffi`, the bindings UniFFI generates from `pigeon-ffi`,
is re-exported here, with two helpers for the event contract: `updates` and
`drain_events`.
"""

from collections.abc import AsyncIterator, Callable
from typing import Protocol

from pigeon.ffi import *  # noqa: F403
from pigeon.ffi import ClientUpdate, Event, MessagingClient


class EventSource(Protocol):
    def next_event(self) -> Event | None: ...

    def ack(self, id: str) -> None: ...


async def updates(client: MessagingClient) -> AsyncIterator[ClientUpdate]:
    """Updates from the relay connections, for as long as the caller iterates."""
    while True:
        yield await client.next_update()


def drain_events(client: EventSource, record: Callable[[Event], None]) -> None:
    """Hands every pending event to `record` and acknowledges it once `record`
    returns. If `record` raises, that event stays pending and comes back, with
    the same id, on the next drain."""
    while (event := client.next_event()) is not None:
        record(event)
        client.ack(event.id)
