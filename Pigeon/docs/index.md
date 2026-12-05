# Pigeon app

These pages follow the app's README, `Pigeon/README.md`. The site publishes
only selected Markdown. It does not publish the Xcode project, build products,
user state, or app assets.

## Key areas

The app's source is under `Pigeon/Pigeon/`.

| Path | Contents |
| --- | --- |
| `Core/Identity/` | The ML-DSA-65 identity keys in the Keychain, safety numbers, startup, and moving an identity to a new phone. |
| `Core/Contacts/` | Contacts, version 4 contact cards, and display names. |
| `Core/Session/` | `SessionManager`, which runs 1:1 chats and groups over `pigeon-core`. It also handles delivery, message requests, relay moves, the locked inbox, and the drain of the mailbox spool. |
| `Core/Groups/` | Group invite links. |
| `Core/Transport/` | Connections to 1:1 relay mailboxes, group relays, and invite inboxes. Nearby links over Bluetooth and local Wi-Fi, the composite transport, relay settings, dropped relays, push registration, and relay ping times. |
| `Core/Mesh/` | `MeshService`, the CoreBluetooth driver that feeds `pigeon-mesh` through the FFI. |
| `Core/Notifications/` | Local notifications, and APNs registration for content-free push wake-ups. |
| `Core/Storage/` | The vault, the encrypted store, and the core checkpoint store. |
| `Core/Diagnostics/` | The closed set of events, with no identifiers, that the in-app diagnostic buffer accepts. |
| `Features/` | SwiftUI screens. |
