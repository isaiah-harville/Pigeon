# Terminal client

`pigeon` is Pigeon for the terminal. It sends and receives end-to-end encrypted
direct messages over Pigeon relays, and it talks to the iPhone app as an equal.
It uses the same messaging core (`pigeon-core`, MLS through OpenMLS), the same
contact links, the same safety numbers, and the same relay protocol as the app.

It runs on macOS, Linux, and Windows.

!!! note "What it does not do"
    The terminal client handles direct messages only. Group chats, sending reactions, sending typing,
    and push notifications stay on the phone. A reaction from a contact prints as
    a line that names who reacted and with what. A terminal identity is its own identity. It is not a second
    device for your phone's account, so your contacts see it as a separate
    contact.

## Install

You need a Rust toolchain, version 1.89 or newer
([rustup.rs](https://rustup.rs/)), and a C compiler. On macOS, that is the
Xcode Command Line Tools. On Linux, use `gcc` or `clang`. The client's TLS
library, rustls, uses [aws-lc-rs](https://github.com/aws/aws-lc-rs), which
compiles AWS-LC from C source during the build. You don't need CMake or a
system TLS library. With rustup, a build inside the clone uses the toolchain
pinned in `rust-toolchain.toml`, and rustup installs it on first use.

```sh
git clone https://github.com/isaiah-harville/Pigeon.git
cd Pigeon
cargo install --locked --path pigeon-cli
```

That installs the `pigeon` binary into `~/.cargo/bin`. To build without
installing, run `cargo build --release -p pigeon-cli`. The binary is then at
`target/release/pigeon`.

Check that it runs:

```sh
pigeon --version
```

## Create your identity

```sh
pigeon init --name "Ada"
```

`init` creates a new identity and asks twice for a passphrase of at least 8
characters. The passphrase seals everything the client stores. It cannot be
recovered, and without it the identity is gone.

By default, you receive messages on the default Pigeon relay. To receive on
your own relay instead, name it with `--relay`. Repeat `--relay` to receive on
more than one. [Host a relay](host-a-relay.md) explains how to run one.

```sh
pigeon init --name "Ada" --relay wss://relay.example.com/ws
```

## Share your contact link

```sh
pigeon card
```

`pigeon card` prints your contact link, a
`https://pigeonwire.app/contact#card=…` URL. Send it to the person you want to
talk to, over any channel. On an iPhone, opening the link adds you in Pigeon.
They can also paste it under **Contacts**, **Add Contact**, **Add someone
remotely**, and tap **Add Contact**.

The link carries only public information: your name, your member id, your
mailbox address, and the relays you receive on. The member id is a hash of your
public identity key. The link is not signed. You check it with the safety
number. `pigeon card --raw` prints the bare payload that the app encodes in its
QR code.

## Add a contact

Add someone from their contact link, a QR payload, or a base64 card:

```sh
pigeon add 'https://pigeonwire.app/contact#card=…'
```

Put the link in quotes. It contains `#` and other characters that your shell
would otherwise interpret.

To get a link from the iPhone app, open the menu, choose **Show my QR code**,
and then choose **Share Contact Link**.

Adding someone from a link starts a message request. Your first message goes
out together with your card, and you can send more after they accept. If you
exchanged links face to face and each compared the other's safety number, add
with `--mutual` to skip the request:

```sh
pigeon add --mutual 'https://pigeonwire.app/contact#card=…'
```

When someone adds you, their first message arrives as a request:

```sh
pigeon contacts          # lists requests alongside contacts
pigeon accept bob        # accepts the request from Bob
```

Wherever a command takes a contact, you can give the start of their name, such
as `bo` for Bob. You can also give at least six hex characters of their member
id. Either works as long as only one contact matches.

## Chat

Run `pigeon` with no arguments to start the interactive client:

```sh
pigeon
```

Open a conversation with `/chat <name>`. Type a line and press Return to send
it. Messages that arrive while the chat is open print as they come in.

| Command | What it does |
| --- | --- |
| `<text>` | Send to the open conversation. |
| `/chat <name>` | Open a conversation. |
| `/contacts` | List contacts and requests. |
| `/add <link> [--mutual]` | Add a contact from their link. |
| `/accept <name>` | Accept a message request. |
| `/card` | Show your contact link. |
| `/safety [name]` | Show the safety number to compare in person. |
| `/verify <name>` | Mark a contact verified after comparing. |
| `/rename <new name>` | Rename the open contact. |
| `/edit <text>` | Replace the text of your last message, within 15 minutes of sending it. |
| `/unsend` | Delete your last message for everyone, within 24 hours of sending it. |
| `/receipts [on\|off]` | Show or set read receipts with the open contact. |
| `/file <path>` | Send a file of up to 100 MiB, as it is. |
| `/save <n> [dir]` | Save received file `[n]` of the open conversation. |
| `/history` | Print the open conversation again. |
| `/status` | Show relay connections and how many items wait for a receipt. |
| `/help` | List these commands. |
| `/quit` | Leave. Queued messages are kept. |

`pigeon chat bob` opens the conversation with Bob directly.

Your own messages show `✓` when the relay has stored them, and `✓✓` when the
recipient's device has confirmed delivery. A message with no mark is still
queued in your vault. It goes out the next time a relay is reachable.

### Edits, deletes, read receipts, and typing

`/edit <text>` replaces your last message in the open conversation for 15
minutes after you sent it, as often as you like. `/unsend` deletes it for
everyone for 24 hours. Your last message is the newest one you sent in the
open conversation that is not deleted, including a file you sent, so `/edit`
right after `/file` adds a caption. The other person sees the new text marked `(edited)`,
with the earlier versions above it in `/history`, or "This message was
deleted". While the chat is open, a change from the other person prints as a
line such as `· Bob edited a message: …` or `· Bob deleted a message for
everyone`. Their device checks that the change came from you and is inside
the window by its own clock, and ignores it otherwise. Pigeon keeps at most
20 earlier versions of a message.

Read receipts are on for every conversation until you turn them off with
`/receipts off`. While the chat is open, Pigeon tells the other person which
of their messages you displayed, at most once every 2 seconds, and your sent
messages show `✓✓ read` when they read them. Turning receipts off for a
conversation works both ways: you send none and show none of theirs. The other
person is not told.

When the open contact is typing in the Pigeon app, the chat prints `Bob is
typing…`. The terminal client sends no typing indicator of its own, because
it sees a line only when you press Return. Typing is never stored, and none
of these raises a notification.

### Files

`/file <path>` sends a file of up to 100 MiB to the open conversation. It goes
as it is, under its own name, with a type taken from its extension. Pigeon
does not remove metadata inside the file, such as a photo's location. The file
is encrypted on your machine and stored on one of the contact's relays, which
never sees its contents or name. You can send files only to a contact who has
accepted your request.

Received files are listed under their message with a number:

```text
  bob: here are the photos
    [1] beach.jpg (image/jpeg, 2.4 MiB)
```

Numbers count from 1 in the order files arrived in that conversation.
`/save 1` downloads file `[1]`, checks it, and writes it to the directory you
started `pigeon` in. `/save 1 /home/ada/Downloads` writes it to another
directory. The chat does not expand `~`. Pigeon keeps only the file name,
never a path from the sender, and never replaces an existing file: a second
`beach.jpg` is saved as `beach (1).jpg`. A relay keeps
a file for 30 days by default and lets it be downloaded three times. After
that, `/save` says the file is no longer available.

### One-off commands

Use these in scripts, or to send a quick message without the interactive
client:

```sh
pigeon send bob "Running late, 10 minutes"   # waits until the relay stores it
pigeon listen                                # prints messages as they arrive
pigeon history bob                           # prints the conversation
```

`send` waits up to 30 seconds for the relay's receipt. If no relay can be
reached, the message stays sealed in your vault. It goes out the next time you
run `pigeon`, `pigeon send`, or `pigeon listen`.

## Verify a contact

A contact link proves which key you are talking to, but not who holds that key.
To be sure, compare safety numbers with the other person, in person or on a
call you trust:

```sh
pigeon safety bob
```

You both see the same 60-digit number, in groups of five. In the iPhone app,
open the chat, tap the contact's name or the **…** menu, and choose **Safety
Number**. If the numbers match, record that:

```sh
pigeon safety bob --verified
```

Verified contacts show `[verified]` in `pigeon contacts`. If the number ever
differs, don't trust the conversation until you know why.

## Relays

```sh
pigeon relays                                         # shows where you receive
pigeon relays wss://relay.example.com/ws              # replaces the list
```

When you change relays, `pigeon` sends your new card to every contact inside
your chat with them. Their client replaces your relays in its contact list and
keeps your name and verification, as if they had added your card again. The
chat shows `changed relays: ...`. A pending message request, in either
direction, does not get the update. Neither does anyone who has not added you
yet. Give them your new link from `pigeon card`.

`pigeon` still reads a relay you drop until every contact has acknowledged the
new card and the relay has nothing left for you. A message that a contact sent
there before they heard of the move still arrives. Reading stops at that point,
or after 30 days, whichever comes first. Thirty days is the relay's default
storage time.

You can always send to a contact, whatever relays you receive on. Messages go
to every relay that their card lists, so one relay going down does not hold
them.

### Relays behind a private CA

By default, `pigeon` trusts the public WebPKI roots, the same certificates a
web browser trusts. To reach a relay whose certificate comes from your own CA,
pass that CA's root certificate as a PEM file:

```sh
pigeon --relay-ca ~/my-ca.pem send bob "hi"
PIGEON_RELAY_CA_FILE=~/my-ca.pem pigeon listen
```

`pigeon` adds the CA to the public roots and never replaces them, so public
relays keep working. The CA does not change the key exchange. The relay must
still offer `X25519MLKEM768`. Trust only a CA you control, because `pigeon`
accepts any relay certificate that the CA signs.

## Where your data lives

`pigeon` stores everything in `~/.pigeon`. To use another directory, pass
`--home <dir>` or set the `PIGEON_HOME` environment variable. For example, to
keep a separate identity:

```sh
pigeon --home ~/.pigeon-work init --name "Ada (work)"
PIGEON_HOME=~/.pigeon-work pigeon
```

Only the owner can read the directory (`0700`) and its files (`0600`). It holds
the following:

- Your ML-DSA-65 identity seeds, the messaging core's checkpoint, and your
  contacts and message history. The checkpoint is the MLS state of every chat,
  in one file for each chat and an index, `checkpoint.sealed`, that names them.
  The file names are random. An older `pigeon` refuses a vault that this one
  has written.
  Each file is sealed with XChaCha20-Poly1305 under a key derived from your
  passphrase with Argon2id (64 MiB, 3 passes). Each file binds its purpose as
  associated data.
- A lock file that stops two `pigeon` processes from opening the same vault.

This layout is vault format 2. Format 1, written by `pigeon` before it moved to
post-quantum keys, held a classical Ed25519 identity. Pigeon refuses to open a
format 1 vault and never turns its keys into new ones. See
[Troubleshooting](#troubleshooting).

Writes are atomic and flushed to disk. `pigeon` acknowledges a message from the
relay only after it has applied the message durably, so a crash never loses a
received message.

### Backups

You can copy the directory while no `pigeon` process is running. The copy is as
safe as your passphrase. Restore a backup only to replace the original. Never
run a backup alongside the original. Two copies of one identity would each
advance their own MLS state, and messages would stop decrypting for one of
them. Restoring an older backup also rewinds the MLS state, so some messages
that arrived after the backup may fail to open.

## Scripting

`PIGEON_PASSPHRASE` supplies the passphrase without a prompt, for scripts and
tests. When you work interactively, use the prompt instead. An environment
variable can end up in shell history, process listings, or logs.

```sh
PIGEON_PASSPHRASE="$(secret-tool lookup pigeon vault)" pigeon send bob "Build finished"
```

Every command exits non-zero on failure and prints a `pigeon: …` error on
standard error.

## Security notes

- Connections to `wss://` relays use only the hybrid post-quantum key exchange
  `X25519MLKEM768`. `pigeon` refuses a relay whose TLS proxy does not support
  it, and never falls back to a classical key exchange. Message content does
  not depend on TLS. It is end-to-end encrypted with ML-KEM-768 and signed with
  ML-DSA-65 before it leaves your machine.
- `pigeon` removes control characters and bidirectional-override characters
  from other people's names and messages before printing them. A message cannot
  rewrite your screen or disguise its text.
- The relay sees which keys connect, when they connect, and about how much
  traffic they send. It never sees message content. See
  [Delivery and Privacy](DELIVERY_AND_PRIVACY.md) and the
  [Security Model](SECURITY_MODEL.md).
- Pigeon has not been independently audited. Don't rely on it where a failure
  would put someone at risk.

## Troubleshooting

`wrong passphrase or tampered vault`
: The passphrase is wrong, or a vault file was changed. Without the passphrase,
  there is no recovery.

`another Pigeon process is using this vault`
: Another `pigeon` process has the vault open, such as a `listen` in another
  window. Close it first. The lock is deliberate, because two processes would
  fork the MLS state.

`this vault holds a classical (pre-post-quantum) identity that Pigeon no longer opens`
: An older `pigeon` created the vault with Ed25519 keys. Create a new identity
  in a new directory with `pigeon --home ~/.pigeon-pq init --name …`. Send your
  contacts the new card, and add them again. Their old chats with you do not
  carry over.

`relay <host> does not offer post-quantum TLS (X25519MLKEM768)`
: The relay's TLS proxy cannot negotiate the post-quantum key exchange, and the
  client does not fall back. The relay operator has to enable it, as described
  in [Terminate TLS](host-a-relay.md#2-terminate-tls).

`relay <host> closed the TLS handshake; it probably does not offer post-quantum TLS`
: This most likely has the same cause. Many classical-only TLS servers hang up
  instead of refusing with an alert, so the client can only guess the reason.
  Check the relay with the `openssl s_client` command in
  [Verify it](host-a-relay.md#3-verify-it).

`relay speaks protocol …, this client 5–6; one of them needs updating`
: The relay and this client share no version of the relay mailbox protocol.
  Update whichever one is older. A relay that speaks only protocol 5 still
  works: read receipts, edits, and deletes travel as ordinary messages.

`relay speaks blob protocol …, this client 1; one of them needs updating`
: The contact's relay speaks a different version of the file protocol.
  `/file` tries each relay on the contact's card in turn and can show this when
  none could take the file. A relay older than 0.7.0 cannot store files at
  all. Ask the contact to add a relay at 0.7.0 or newer.

``no Pigeon identity here; run `pigeon init` first``
: No vault exists at the vault location. Check `--home` and `PIGEON_HOME`.

`still queued after 30s`
: None of the recipient's relays answered, so `send` exits non-zero. The
  message is safe in your vault, and `pigeon` retries it on the next run.
  `/status` shows how many items are waiting.

`invalid peer certificate: UnknownIssuer`
: The relay's certificate does not chain to a public root. If it is your own
  relay behind a private CA, pass that CA's root with `--relay-ca`. See
  [Relays behind a private CA](#relays-behind-a-private-ca).

`relay CA file …`
: `pigeon` could not read the file given to `--relay-ca` or
  `PIGEON_RELAY_CA_FILE`, or the file holds no usable certificate. Pass the
  CA's root certificate in PEM form.

`Their card advertises no verified relay, so they can't be reached from here.`
: `pigeon add` prints this when the contact's card lists no relay URL that the
  client can use, so there is nowhere to deliver to. A usable URL is a `wss://`
  or `ws://` URL with a host. Ask them for a new link.

`no contact matches` or `matches more than one contact`
: Use more of the name, or at least six hex characters of the member id from
  `pigeon contacts`.
