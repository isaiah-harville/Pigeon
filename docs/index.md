# Pigeon

Pigeon is an end-to-end encrypted mesh messaging framework for federated
servers. Devices exchange the same ciphertext over a local Bluetooth mesh and
same-network Wi-Fi, or over federated zero-knowledge relays for peers outside
local range. Relays are on by default and can be turned off.

The project is pre-release and not independently audited.

## Where to start

- [How Pigeon works](HOW_IT_WORKS.md) to learn how keys, trust, chats, groups,
  attachments, edits, link previews, and transports keep messages private.
- [Security model](SECURITY_MODEL.md) for the threat model and audit blockers.
- [Compared with Signal and Telegram](compared-with-signal-and-telegram.md) for
  where Pigeon makes a different choice and where they are still ahead.
- [Terminal client](terminal-client.md) to install and use `pigeon`, the
  command-line client for any machine.
- [Host a relay](host-a-relay.md) to run your own zero-knowledge relay.
- [Embed Pigeon in your app](pigeon-client/index.md) to add Pigeon messaging
  to a Rust or Swift app.
- [API reference](api-reference.md) for the generated `pigeon-client`,
  `pigeon-core`, `pigeon-mesh`, and `pigeon-relay` API docs.
