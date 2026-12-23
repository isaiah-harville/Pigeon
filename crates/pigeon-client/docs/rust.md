# Rust quickstart

In this guide, you run two Pigeon users, Ada and Bob, in one program. They swap
contact cards, Ada sends Bob a message through a relay, and Ada sees Bob's
delivery receipt. The code is
[`crates/pigeon-client/examples/quickstart.rs`](https://github.com/isaiah-harville/Pigeon/blob/main/crates/pigeon-client/examples/quickstart.rs).
The repository's check command compiles it, and the steps below were run
against a real relay.

You need Rust and the `wss://` URL of a Pigeon relay. The repository builds
and tests with Rust 1.100.0, the version in its `rust-toolchain.toml`. Older
compilers are not tested. To run your own relay, see
[Host a relay](../host-a-relay.md).

## Add the dependency

`pigeon-client` is not on crates.io yet. Depend on it from Git, pinned to a
commit:

```toml
[dependencies]
pigeon-client = { git = "https://github.com/isaiah-harville/Pigeon", rev = "<commit>" }
tokio = { version = "1", features = ["macros", "rt"] }
```

Replace `<commit>` with the commit you tested against.

## Run the example

From a checkout of the Pigeon repository:

```sh
PIGEON_RELAY_URL=wss://relay.example/ws cargo run -p pigeon-client --example quickstart
```

If the relay's certificate chains to a private CA, also set `PIGEON_RELAY_CA`
to the CA's root certificate in PEM form.

You should see Bob record Ada's message, then Ada record the delivery receipt:

```text
Bob got "hello, Bob" from Ada
...
Ada saw it delivered
```

Each `recorded` line before them is one event that a user recorded and then
acknowledged. Some are `Sent` events for key material, which an app can
acknowledge without showing anything.

## Open or create the user's vault

Each user has a vault directory and a passphrase. The first run creates an
identity in an empty directory. Later runs open it.

```rust
--8<-- "crates/pigeon-client/examples/quickstart.rs:imports"

--8<-- "crates/pigeon-client/examples/quickstart.rs:open"
```

`KdfCost::default()` stretches the passphrase with Argon2id (64 MiB, 3
passes). `Client::open` fails with `ClientError::Vault(VaultError::Unseal)`
when the passphrase is wrong, and `Vault::open` fails with `VaultError::Busy`
when another client has the directory open. If the program stops while it is
creating an identity, `Vault::exists` returns `false`, and creating again
replaces what was left. It never replaces an identity that was finished.

## Connect to the relays

A `Hub` connects to the user's relays, each group's relay, and each invite
inbox. It runs on the current tokio runtime and shares the `Client` with your
app through a mutex. The hub reports to every listener of the `Updates` you
give it.

A connection shows a relay the user's IP address, so the hub connects to a
contact's relay only to send them something. It disconnects once the relay has
stored it, or two minutes after the last typing signal.

```rust
--8<-- "crates/pigeon-client/examples/quickstart.rs:online"
```

`tls::client_config` builds the TLS settings that every relay connection uses.
It trusts the WebPKI roots, plus the roots in a PEM file if you pass
`TlsRoots::with_pem_file`. On Apple platforms, turn on the `system-trust` feature
and pass `TlsRoots::System` to have the system check certificates instead. It then
also trusts the roots that the user installed.

When a relay answers but its certificate is refused, the reason in
`RelayState::Offline` and `LinkError::Failed` starts with
`tls::CERTIFICATE_REFUSED`.

## Record events, then acknowledge them

The client returns the oldest event that your app has not acknowledged. Record
it in your own store, then call `ack` with its id. Wait on the hub's updates
when there is no event.

```rust
--8<-- "crates/pigeon-client/examples/quickstart.rs:events"
```

A real app writes `record` to its database. Never acknowledge an event before
it is stored. See [the event contract](events.md) for why, and for every event
type.

## Swap cards and send

```rust
--8<-- "crates/pigeon-client/examples/quickstart.rs:main"
```

`add_contact` with `mutual` set to `true` means that both users swapped cards
in person, so each contact starts verified. With `false`, the first message is
a message request that the other user must accept. Call `hub.kick()` after a
change, so that the hub delivers it without waiting for its next sweep.

## Send and fetch attachments

`Attachments::new(client, tls)` uploads and fetches photos, videos, and files
of up to 100 MiB over each relay's `/blob/ws`. Upload first, then send the
message that carries the attachment. In this fragment, `client` is the
`Arc<Mutex<Client>>` and `tls` the `Arc<ClientConfig>` that you gave the hub,
and `bob` is a `Contact` whose chat is open:

```rust
use pigeon_client::attachment::{AttachmentMetadata, Attachments};
use pigeon_client::client::Draft;

let attachments = Attachments::new(client.clone(), tls.clone());
let metadata = AttachmentMetadata {
    media_type: "image/jpeg".into(),
    file_name: Some("beach.jpg".into()),
    ..AttachmentMetadata::default()
};
let photo = attachments
    .upload_to_contact(&bob, &mut std::fs::File::open("beach.jpg")?, &metadata)
    .await?;
let draft = Draft::from("the beach").attaching(vec![photo]);
client.lock().unwrap().send_message(&bob, &draft, None, None)?;
hub.kick();
```

`upload_to_contact` returns `AttachmentError::NoRelay` until the chat with the
contact has opened, and `send_message` refuses attachments on a message
request. The upload goes to the first relay on the contact's card that stores
every chunk.

`upload_to_group` and `send_group_message` do the same for a group. A received
`Message` or `GroupMessage` lists its attachments; `Attachments::fetch` writes
one's plaintext to a sink, and `Attachments::fetch_to_file` to a file that
appears only when it is complete. With `fetch`, keep what the sink holds only
when it returns `Ok`. Each fetch uses one of the relay's three reads per reader.
A 1:1 attachment counts as 15 readers, enough for every device of both people, or
as one on a relay older than 0.10.1. `AttachmentError::Missing`
means the relay no longer has it: it expired, after 30 days by default, or its
fetches are used up. Show it as no longer available. `fetch` connects only to
the user's own relays and their groups' relays, current ones and ones left in
the last 60 days. An attachment on any other relay fails with
`AttachmentError::UnknownRelay`, because fetching it would show that server the
user's network address. To fetch later, keep the
pointer with `Attachment::to_bytes` and restore it with `from_bytes`.

## Watch the connections

`Hub::relay_states` and `Hub::group_relay_states` say how each connection is
doing. Read them again on `Update::ConnectionsChanged`. `relay::probe` checks a
relay without naming the user. `Attachments::reporting` takes a function that
hears how much of a transfer is done, and dropping a transfer's future cancels
it.

`Client::export_state` and `Client::import_state` move a client to another
device. The old one refuses every change from then on. The
[Swift guide](swift.md#move-to-another-device) lists the steps.

## Stop

`hub.stop().await` closes every relay connection and returns once no task holds
the client. Anything still queued goes out with the next hub: a stopped hub does
not start again, so make a new one with the same `Updates`. To free the vault
directory, stop the hub, then drop the `Client`, every clone of its `Arc`, and
any `Attachments` made from it.

## Next steps

- [The event contract](events.md) lists every event and says how to
  deduplicate.
- [Trust levels](trust.md) says what to show next to each contact.
- The [API reference](../api-reference.md) covers groups, invite links,
  requests, blocking, and relay changes.
