# pigeon-cli

`pigeon` is a terminal client for Pigeon. It sends and receives end-to-end
encrypted direct messages over Pigeon relays, and it works with the iPhone app.
It uses the same messaging core as the app (`pigeon-core`, where each 1:1 chat
is a two-member MLS group), the same contact cards and safety numbers, and the
same relay mailbox protocol.

It handles direct messages only. The Bluetooth and Wi-Fi mesh and MLS group
chats stay on the phone.

The full setup and usage guide is
[docs/terminal-client.md](../docs/terminal-client.md). The documentation site
has it under **Terminal client**.

## Build

You need Rust 1.89 or newer and a C compiler.

```sh
cargo install --locked --path pigeon-cli   # installs `pigeon` into ~/.cargo/bin
cargo build --release -p pigeon-cli        # or builds target/release/pigeon
```

TLS comes from rustls with aws-lc-rs, which compiles AWS-LC from C source
during the build. The client builds on macOS, Linux, and Windows without a
system TLS library.

## Use

```sh
pigeon init --name "Ada"                 # creates an identity and asks for a passphrase
pigeon card                              # prints your contact link to send to someone
pigeon add 'https://pigeonwire.app/contact#card=…'   # adds someone from their link
pigeon send ada "hello"                  # sends one message and waits for the relay receipt
pigeon                                   # starts the interactive chat (type /help)
pigeon listen                            # prints messages as they arrive
pigeon accept bob                        # accepts an incoming message request
pigeon safety bob                        # shows the number to compare in person
```

Adding someone from a link sends a message request. Your first message goes out
with your card, and you can send more after they accept. If you both added each
other in person, use `pigeon add --mutual <link>` to skip the request.

By default, you receive on the default Pigeon relay. To pick your own, use
`--relay` on `init`, or run `pigeon relays <url>…`. When you change relays,
`pigeon` sends your new card to each contact inside your chat with them. A
pending message request does not get it, so share a new `pigeon card` there.

## Storage and security

- Everything lives in `~/.pigeon`, readable only by its owner. Use `--home` or
  `PIGEON_HOME` to choose another directory.
- The identity seeds, the core checkpoint, and the message history are sealed
  with XChaCha20-Poly1305 under a key derived from your passphrase with
  Argon2id (64 MiB, 3 passes). The checkpoint is the MLS state of every chat.
  Each file binds its purpose as associated data. Writes are atomic and
  fsynced.
- A lock file stops two `pigeon` processes from using one vault at once, which
  would fork the MLS state.
- `PIGEON_PASSPHRASE` is for scripts and tests. When you work interactively,
  use the prompt, so the passphrase stays out of your shell history and
  environment.
- `pigeon` strips control characters and bidirectional overrides from incoming
  names and messages before printing them.
- `pigeon` acks a relay message only after the core has applied it durably.
  Outbound messages stay sealed in the vault until a relay confirms that it
  stored them.

`pigeon` is not audited. See `docs/SECURITY_MODEL.md` for the threat model.
