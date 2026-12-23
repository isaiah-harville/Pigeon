# Embed Pigeon in your app

`pigeon-client` is Pigeon's messaging engine without a user interface. Your app
gets end-to-end encrypted 1:1 chats, groups, invite links, message requests,
blocking, relay changes, photos and files, edits and deletes, read receipts,
and typing indicators. Users keep their identities, and nothing on the
relays can read their messages. The `pigeon` terminal client and the end-to-end
test harness run on the same code.

Pick the entry point that matches your app:

| Your app | Use | Guide |
| --- | --- | --- |
| Rust, such as a service, a desktop app, or a CLI | The `pigeon-client` crate | [Rust quickstart](rust.md) |
| Swift, on iOS 26 or macOS 26 with Apple silicon | The `PigeonClientSDK` Swift package | [Swift quickstart](swift.md) |
| Python 3.10 or newer, such as a server, a bot, or a script | The `pigeonwire` package, imported as `pigeon` | [Python quickstart](python.md) |

Each guide sends a message between two users through a relay. Read the
[event contract](events.md) and [trust levels](trust.md) before you build
screens on top of the client.

Pigeon is pre-release and has not had an independent security audit. Read the
[security model](../SECURITY_MODEL.md) before you ship it to users.

## What the client does, and what your app does

The client owns everything between the messaging core and your app:

- The identity, the encrypted sessions, and the contact list, sealed in a vault
  directory with a passphrase, or with a key your app holds.
- Delivery. The client deposits outgoing items, sends receipts, retries, and
  acknowledges what it received, on the user's relays, each group's relay, and
  invite inboxes.
- The event stream. Each incoming message, receipt, and group change becomes
  an event that your app records and then acknowledges.

Your app owns:

- **Message history,** unless you [turn it on in the client](history.md). Record
  each event in your own store before you acknowledge it ([ADR 0006](../adr/0006-a-headless-client-crate-owns-delivery-hosts-own-history.md)).
- **The vault passphrase.** Ask the user for it, or keep a random one in the
  platform keychain. An iOS app can instead keep the vault key and the identity
  keys in its own Keychain items ([Hold the keys yourself](swift.md#hold-the-keys-yourself)).
- **The storage directory.** One client opens a directory at a time. A second
  open of the same directory fails with `Busy`.
- **Relay URLs.** Run your own relay ([Host a relay](../host-a-relay.md)) or use
  one you trust to stay up. A relay sees ciphertext and mailbox addresses only.
- **Contact exchange.** Show the user's card as a QR code or a link, or vouch
  for contacts from your own account system ([trust levels](trust.md)), and for [people with several devices](directory.md).
- **All user interface,** including the trust level on every contact.

## What it speaks

| Interface | Version |
| --- | --- |
| Relay mailbox protocol (`/ws`), also used for invite inboxes | 5 to 6 |
| Group relay protocol (`/group/ws`) | 9 to 10 |
| Blob protocol (`/blob/ws`), for attachments | 1 |
| Message wire format (`pigeon-core`) | 2 |
| Contact card format (`pigeon-core`) | 4 |
| TLS to relays | `X25519MLKEM768` key exchange only, so TLS 1.3 |

The client and each relay pick the highest version they both speak. Relay
0.8.0 speaks all of them. With a relay that speaks only mailbox protocol 5 or
group relay protocol 9, the client stores read receipts, edits, and deletes as
ordinary entries, which raise a push, and drops typing. A relay older than
0.7.0 has no `/blob/ws`, so attachments can't be uploaded to it. A relay whose TLS front end does not offer
`X25519MLKEM768` fails the handshake, and the client names the missing group in
its status line.

## License

`pigeon-client`, `pigeon-core`, `pigeon-mesh`, `pigeon-ffi`, the Swift
package, and the Python package are [MPL-2.0](https://www.mozilla.org/MPL/2.0/)
([ADR 0007](../adr/0007-the-sdk-path-is-mpl-2-0.md)). A closed-source app can
embed them. If you change a Pigeon source file, that file stays MPL-2.0, and you
must offer its source to the people you ship the app to. Your own files keep
their own license.

The SDK also links third-party crates, such as tokio, rustls, and aws-lc-rs,
under their own permissive licenses. Include their notices in your app.

## Versions

`pigeon-client` and `PigeonClientSDK` use semantic versions below 1.0. A minor
version bump marks a breaking API change, and a patch bump marks a compatible
one. [Releases and versions](../RELEASING.md#embedding-sdk) has the full policy.
