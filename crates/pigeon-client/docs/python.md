# Python quickstart

In this guide, you add Pigeon to a Python server, bot, or script, open a user's
vault, record events, and send a message. The code comes from
[`test_quickstart.py`](https://github.com/isaiah-harville/Pigeon/blob/main/sdks/python/tests/test_quickstart.py),
a test that runs these steps against a real relay.

The `pigeonwire` package wraps [`pigeon-client`](index.md) through UniFFI, the
same bindings the Swift SDK uses. You import it as `pigeon`. It needs Python
3.10 or newer, on macOS with Apple silicon or on Linux (x86_64 or arm64, glibc
2.28 or newer).

## Add the package

The package has no published release yet. Build the wheel from a checkout of
the Pigeon repository. You need `rustup` and [uv](https://docs.astral.sh/uv/).

```sh
uv build --wheel --out-dir dist sdks/python
```

The wheel builds with the size-tuned `sdk` Cargo profile and is about 6 MB.
Add it to your project with `uv add ./dist/pigeonwire-*.whl`.

## Open or create the user's vault

Each user has a storage directory and a passphrase. Read the passphrase from
your secret store, such as an environment variable your service manager sets
or a secrets manager. Keep it out of your code and your logs.

```python
--8<-- "sdks/python/tests/test_quickstart.py:open"
```

`create` and `open` block while Argon2id stretches the passphrase. In an
asyncio program, call them with `asyncio.to_thread`. `open` raises
`MessagingError.WrongPassphrase` for the wrong passphrase, and
`MessagingError.Busy` when another client has the directory open. Pass
`relay_ca`, the path of a PEM file, only when your relay's certificate chains
to a private CA. The package trusts the WebPKI roots built into it, on macOS
too, and not the system's.

## Record events, then acknowledge them

Call `start()` to connect to the relays. Then read events in a task. It ends when
you close the client.

```python
--8<-- "sdks/python/tests/test_quickstart.py:events"
```

`pigeon.updates` yields each update from the relay connections.
`pigeon.drain_events` passes each pending event to `record` and acknowledges
it after `record` returns. Make `record` write to your database, keyed by
`event.id`, and skip an id that is already there. If your database fails, raise
`StoreError` from `record`, and the event comes back on the next drain. The first
update is always `EVENTS_READY`, so the first drain picks up events left from the
last run. [The event contract](events.md) lists every event.

## Swap cards and send

Give the other user `card_qr_payload()` or `card_link()`, and add the card they
give you. `True` for `mutual` means both users swapped in person, so each
contact starts verified.

```python
--8<-- "sdks/python/tests/test_quickstart.py:send"
```

Each call that changes state wakes the relay connections, so the message goes
out right away. When Bob's relay stores it, Ada's program records a
`EventBody.SENT` event with the same `message_id`. When Bob's program records
the message, Ada's records an `EventBody.DELIVERED` event.

If your service has user accounts, add contacts from your own key directory
with `add_vouched_contact` instead. See [trust levels](trust.md). If a user can have
several devices, see [Give each account several devices](directory.md), or [Link devices without
accounts](linked-devices.md).

To send a message once even if the program crashes, pass your own `id`:
`send_text(member_id, text, id=...)`. See
[Send once, even across a crash](events.md#send-once-even-across-a-crash).

## Close the client

`stop()` closes the relay connections and keeps the client open. `close()` ends
it, along with every `pigeon.updates` iterator and attachment transfer, and frees
the storage directory before it returns. Later calls raise
`MessagingError.Closed`. Close each client when you are done with it, rather
than relying on garbage collection.

## Attachments

Upload a file first, then send the message that carries it:

```python
--8<-- "sdks/python/tests/test_quickstart.py:attachment"
```

A message event lists its `attachments`, and
`await client.fetch_attachment(attachment, path)` saves one. The
[Swift guide](swift.md#send-and-receive-attachments) explains the limits and
errors. `pigeon.progress(transfer)` ends when the transfer does.

## Replies and reactions

```python
--8<-- "sdks/python/tests/test_quickstart.py:content"
```

The [event contract](events.md#replies-reactions-and-notices) says what the
other side gets.

## Reading events

Each `EventBody` case and each `ClientUpdate` case is a nested class. Test
with `isinstance`, as the quickstart does. A message's sender is `_from`,
because `from` is a Python keyword. Errors are subclasses of `MessagingError`,
such as `MessagingError.Busy`; the [Swift guide](swift.md#errors) lists them.

The Python package has the same API as the Swift SDK, with snake_case names.
On a Mac, it also keeps the storage directory out of Time Machine backups.
