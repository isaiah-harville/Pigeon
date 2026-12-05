# Terminal Client

`pigeon` is Pigeon for the terminal. It sends and receives end-to-end-encrypted
direct messages over Pigeon relays and talks to the iPhone app as an equal: the
same messaging core (`pigeon-core`, MLS through OpenMLS),
the same contact links, the same safety numbers, and the same relay protocol.

It runs on macOS, Linux, and Windows.

!!! note "What it does not do"
    The terminal client handles **direct messages over relays** only. Bluetooth
    and Wi-Fi mesh delivery, group chats, reactions, and push notifications stay
    on the phone. A terminal identity is its own identity: it is not a second
    device for your phone's account, so it appears to your contacts as a
    separate contact.

## Install

You need a Rust toolchain, version 1.89 or newer
([rustup.rs](https://rustup.rs/)), and a C compiler: the Xcode Command Line
Tools on macOS, `gcc` or `clang` on Linux. The client's TLS library, rustls,
uses [aws-lc-rs](https://github.com/aws/aws-lc-rs), which compiles AWS-LC from
C source during the build. CMake is not needed. No system TLS library is
required. With rustup, a build inside the clone uses the toolchain pinned in
`rust-toolchain.toml`, and rustup installs it on first use.

```sh
git clone https://github.com/isaiah-harville/Pigeon.git
cd Pigeon
cargo install --locked --path pigeon-cli
```

That installs the `pigeon` binary into `~/.cargo/bin`. To build without
installing, run `cargo build --release -p pigeon-cli`; the binary is then at
`target/release/pigeon`.

Check it works:

```sh
pigeon --version
```

## Create your identity

```sh
pigeon init --name "Ada"
```

`init` creates a fresh identity and asks for a passphrase (at least 8
characters, asked twice). The passphrase seals everything the client stores; it
cannot be recovered, and without it the identity is gone.

By default you receive messages on the default Pigeon relay. To receive on your
own relay instead (see [Host a Relay](host-a-relay.md)), name it, and repeat
`--relay` to receive on more than one:

```sh
pigeon init --name "Ada" --relay wss://relay.example.com/ws
```

## Share your contact link

```sh
pigeon card
```

This prints your contact link, a `https://pigeonwire.app/contact#card=…` URL.
Send it to the person you want to talk to, by any channel. On an iPhone, opening
the link adds you in Pigeon; they can also paste it under **Contacts → Add
Contact → Add someone remotely** and tap **Add Contact**. The link carries
only public information: your name, your member id (a hash of your public
identity key), your mailbox address, and the relays you receive on. It is not
signed; the safety number is how you check it. `pigeon card --raw` prints
the bare payload the app encodes in its QR code.

## Add a contact

From someone's contact link (or a QR payload, or a base64 card):

```sh
pigeon add 'https://pigeonwire.app/contact#card=…'
```

Quote the link: it contains `#` and other characters your shell would
otherwise interpret.

To get a link from the iPhone app, open the menu, choose **Show my QR code**,
then **Share Contact Link**.

Adding someone from a link starts a **message request**. Your first message
goes out together with your card, and you can send more once they accept. If
you exchanged links face to face and have each compared the other's safety
number, add with `--mutual` to skip the request step:

```sh
pigeon add --mutual 'https://pigeonwire.app/contact#card=…'
```

When someone adds *you*, their first message arrives as a request:

```sh
pigeon contacts          # requests are listed alongside contacts
pigeon accept bob        # accept the request from Bob
```

Wherever a command takes a contact, you can give the start of their name
(`bo` for Bob) or at least six hex characters of their member id, as long as
only one contact matches.

## Chat

Run `pigeon` with no arguments for the interactive client:

```sh
pigeon
```

Open a conversation with `/chat <name>`, then type a line and press Return to
send it. Messages that arrive while you are in the chat print as they come in.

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
| `/history` | Reprint the open conversation. |
| `/status` | Show relay connections and how many items await a receipt. |
| `/help` | List these commands. |
| `/quit` | Leave. Queued messages are kept. |

`pigeon chat bob` opens straight into the conversation with Bob.

Your own messages show `✓` once the relay has stored them and `✓✓` once the
recipient's device has confirmed delivery. A message with no mark is still
queued in your vault and goes out the next time a relay is reachable.

### One-off commands

For scripts, or a quick message without the interactive client:

```sh
pigeon send bob "Running late, 10 minutes"   # waits until the relay stores it
pigeon listen                                # print messages as they arrive
pigeon history bob                           # print the conversation
```

`send` waits up to 30 seconds for the relay's receipt. If the relay cannot be
reached, the message stays sealed in your vault and goes out the next time you
run `pigeon`, `pigeon send`, or `pigeon listen`.

## Verify a contact

A contact link proves which key you are talking to, but not who holds it. To be
sure, compare safety numbers with the other person in person or on a call you
trust:

```sh
pigeon safety bob
```

Both of you see the same 60-digit number, in groups of five. In the iPhone app,
open the chat, tap the contact's name or the **…** menu, and choose **Safety
Number**. If the numbers match, record
it:

```sh
pigeon safety bob --verified
```

Verified contacts show `[verified]` in `pigeon contacts`. If the number ever
differs, do not trust the conversation until you know why.

## Relays

```sh
pigeon relays                                         # where you receive
pigeon relays wss://relay.example.com/ws              # replace the list
```

When you change relays, `pigeon` sends your new card to every contact inside
your chat with them. Their client replaces your relays in its contact list and
keeps your name and verification, as if they had added your card again; the
chat shows `changed relays: ...`. A pending message request, in either
direction, does not get the update, and nor does anyone who has not added you
yet. Give them your new link from `pigeon card`.

A relay you drop is still read until every contact has acknowledged the new
card and the relay has nothing left for you, so a message a contact sent there
before they heard of the move still arrives. Reading it stops then, or after
30 days, the relay's default storage time, whichever comes first.

You can always send to a contact, whichever relays you receive on: messages go
to every relay *their* card lists, so one relay being down does not hold them.

### Relays behind a private CA

By default `pigeon` trusts the public WebPKI roots, the same certificates a web
browser trusts. To reach a relay whose certificate comes from your own CA, pass
that CA's root certificate as a PEM file:

```sh
pigeon --relay-ca ~/my-ca.pem send bob "hi"
PIGEON_RELAY_CA_FILE=~/my-ca.pem pigeon listen
```

The CA is added to the public roots, never in their place, so public relays
keep working. It does not change the key exchange: the relay must still offer
`X25519MLKEM768`. Trust only a CA you control, because any relay certificate it
signs will be accepted.

## Where your data lives

Everything is stored in `~/.pigeon`. Override it with `--home <dir>` or the
`PIGEON_HOME` environment variable, for example to keep separate identities:

```sh
pigeon --home ~/.pigeon-work init --name "Ada (work)"
PIGEON_HOME=~/.pigeon-work pigeon
```

The directory is created owner-only (`0700`, files `0600`). It holds:

- your ML-DSA-65 identity seeds, the messaging core's checkpoint (the MLS state of every
  chat), and your contacts and message history, each sealed
  with XChaCha20-Poly1305 under a key derived from your passphrase with Argon2id
  (64 MiB, 3 passes), with the file's purpose bound as associated data;
- a lock file that stops two `pigeon` processes from opening the same vault.

This is vault format 2. Format 1, written by `pigeon` before it moved to
post-quantum keys, held a classical Ed25519 identity. Pigeon refuses to open it
and never turns its keys into new ones; see Troubleshooting.

Writes are atomic and flushed to disk, and a message from the relay is
acknowledged only after it has been durably applied, so a crash never loses a
received message.

### Backups

You can copy the directory while no `pigeon` process is running; the copy is as
safe as your passphrase. Restore a backup only to **replace** the original,
never to run alongside it: two copies of one identity would each advance their
own MLS state, and messages would stop decrypting for one of them. Restoring an
older backup also rewinds the MLS state, so some messages that arrived after the
backup may fail to open.

## Scripting

`PIGEON_PASSPHRASE` supplies the passphrase without a prompt, for scripts and
tests. Interactively, prefer the prompt: an environment variable can end up in
shell history, process listings, or logs.

```sh
PIGEON_PASSPHRASE="$(secret-tool lookup pigeon vault)" pigeon send bob "Build finished"
```

Every command exits non-zero on failure and prints a `pigeon: …` error on
standard error.

## Security notes

- Connections to `wss://` relays use only the hybrid post-quantum key exchange
  `X25519MLKEM768`. A relay whose TLS proxy does not support it is refused; the
  client never falls back to a classical key exchange. Message content does not
  depend on TLS: it is end-to-end encrypted with ML-KEM-768 and signed with
  ML-DSA-65 before it leaves your machine.
- Names and messages from other people have control characters and
  bidirectional-override characters removed before they reach your terminal, so
  a message cannot rewrite your screen or disguise text.
- The relay sees which keys connect, when, and roughly how much traffic, but
  never message content. See [Delivery and Privacy](DELIVERY_AND_PRIVACY.md)
  and the [Security Model](SECURITY_MODEL.md).
- Pigeon has not been independently audited. Do not rely on it where a failure
  would put someone at risk.

## Troubleshooting

`wrong passphrase or tampered vault`
: The passphrase is wrong, or a vault file was changed. There is no recovery
  without the passphrase.

`another Pigeon process is using this vault`
: Another `pigeon` (perhaps a `listen` in another window) has the vault open.
  Close it first. This is deliberate: two processes would fork the MLS
  state.

`this vault holds a classical (pre-post-quantum) identity that Pigeon no longer opens`
: The vault was created by an older `pigeon` with Ed25519 keys. Create a new
  identity in a new directory (`pigeon --home ~/.pigeon-pq init --name …`),
  send your contacts the new card, and add them again. Their old chats with you
  do not carry over.

`relay <host> does not offer post-quantum TLS (X25519MLKEM768)`
: The relay's TLS proxy cannot negotiate the post-quantum key exchange, and the
  client does not fall back. The relay operator has to enable it; see
  [Host a Relay](host-a-relay.md#2-terminate-tls).

`relay <host> closed the TLS handshake; it probably does not offer post-quantum TLS`
: The same cause, most likely. Many classical-only TLS servers hang up instead
  of refusing with an alert, so the client can only infer the reason. Check the
  relay with the `openssl s_client` command in
  [Host a Relay](host-a-relay.md#3-verify-it).

`relay speaks protocol …, this client 5`
: The relay and this client speak different versions of the relay protocol.
  Update whichever is older.

``no Pigeon identity here; run `pigeon init` first``
: Nothing exists at the vault location. Check `--home` and `PIGEON_HOME`.

`still queued after 30s`
: None of the recipient's relays answered, so `send` exits non-zero. The
  message is safe in your vault and is retried on the next run; `/status`
  shows how many items are waiting.

`invalid peer certificate: UnknownIssuer`
: The relay's certificate does not chain to a public root. If it is your own
  relay behind a private CA, pass that CA's root with `--relay-ca`; see
  [Relays behind a private CA](#relays-behind-a-private-ca).

`relay CA file …`
: The file given to `--relay-ca` or `PIGEON_RELAY_CA_FILE` could not be read,
  or holds no usable certificate. Pass the CA's root certificate in PEM form.

`Their card advertises no verified relay, so they can't be reached from here.`
: `pigeon add` prints this when the contact's card lists no relay URL the
  client can use (a `wss://` or `ws://` URL with a host), so there is nowhere
  to deliver to. Ask them for a fresh link.

`no contact matches` / `matches more than one contact`
: Use more of the name, or at least six hex characters of the member id from
  `pigeon contacts`.
