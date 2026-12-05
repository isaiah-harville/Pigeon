# pigeon-cli

`pigeon` is a terminal client for Pigeon. It sends and receives end-to-end-encrypted
direct messages over Pigeon relays and interoperates with the iPhone app. It uses the
same messaging core (`pigeon-core`, where each 1:1 chat is a two-member MLS group), the same
contact cards and safety numbers, and the same relay mailbox protocol.

It does direct messages only. The Bluetooth/Wi-Fi mesh and MLS group chats stay on the
phone for now.

The full setup and usage guide is [docs/terminal-client.md](../docs/terminal-client.md)
(also on the documentation site under **Terminal Client**).

## Build

Requires Rust 1.89 or newer.

```sh
cargo install --locked --path pigeon-cli   # installs `pigeon` into ~/.cargo/bin
cargo build --release -p pigeon-cli        # or build target/release/pigeon
```

Pure Rust with rustls, so it builds on macOS, Linux, and Windows without system TLS
libraries.

## Use

```sh
pigeon init --name "Ada"                 # create an identity; asks for a passphrase
pigeon card                              # your contact link, to send to someone
pigeon add 'https://pigeonwire.app/contact#card=…'   # add someone from their link
pigeon send ada "hello"                  # one message, waits for the relay receipt
pigeon                                   # interactive chat (type /help)
pigeon listen                            # print messages as they arrive
pigeon accept bob                        # accept an incoming message request
pigeon safety bob                        # compare this number in person
```

Adding someone from a link sends a **message request**: your first message goes out
with your card, and you can send more once they accept. If you both added each other
in person, use `pigeon add --mutual <link>` to skip that step.

By default you receive on the default Pigeon relay; use `--relay` on `init` (or
`pigeon relays <url>…`) to pick your own. When you change relays, `pigeon` sends
your new card to each contact inside your chat with them. A pending message
request does not get it, so share a fresh `pigeon card` there.

## Storage and security

- Everything lives in `~/.pigeon` (override with `--home` or `PIGEON_HOME`), owner-only.
- The identity seeds, the core checkpoint (MLS chat state), and message
  history are sealed with XChaCha20-Poly1305 under a key derived from your
  passphrase with Argon2id (64 MiB, 3 passes). Each file binds its purpose as
  associated data, and writes are atomic and fsynced.
- A lock file stops two `pigeon` processes from using one vault at once, which
  would fork the MLS state.
- `PIGEON_PASSPHRASE` exists for scripts and tests. Interactively, prefer the prompt
  so the passphrase stays out of your shell history and environment.
- Incoming names and messages have control characters and bidi overrides stripped
  before they reach your terminal.
- A relay message is acked only after the core has durably applied it. Outbound
  messages stay sealed in the vault until a relay confirms storage.

Not audited; see `docs/SECURITY_MODEL.md` for the overall threat model.
