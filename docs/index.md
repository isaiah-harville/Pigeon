# Pigeon

Pigeon is an end-to-end encrypted mesh messaging framework for federated servers.
Devices exchange the same ciphertext over a local Bluetooth mesh and
same-network Wi-Fi, or over federated zero-knowledge relays for peers outside
local range. Relays are on by default and can be turned off.

The project is pre-release and not independently audited.

## Where to start

- [How It Works](HOW_IT_WORKS.md) for a detailed explanation of Pigeon's privacy-first design.
- [Security Model](SECURITY_MODEL.md) for the threat model and audit blockers.
- [Terminal Client](terminal-client.md) to install and use `pigeon`, the
  command-line client for any machine.
- [Host a Relay](host-a-relay.md) to run your own zero-knowledge relay.
- [Embed Pigeon in your app](pigeon-client/index.md) to add Pigeon messaging
  to a Rust or Swift app.
- [API Reference](api-reference.md) for generated pigeon-client, pigeon-core,
  pigeon-mesh, and pigeon-relay API docs.
