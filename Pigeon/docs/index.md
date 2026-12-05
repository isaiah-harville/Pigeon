# Pigeon App

The app docs here mirror the package README at `Pigeon/README.md`, but only
curated Markdown is published to GitHub Pages. The site does not publish the
Xcode project, build artifacts, user state, or app assets.

## Key areas

- `Core/Identity/` — the ML-DSA-65 identity keys in the Keychain, safety
  numbers, startup, and moving an identity to a new phone.
- `Core/Contacts/` — contacts, v4 contact cards, and display names.
- `Core/Session/` — `SessionManager`: 1:1 chats and groups over `pigeon-core`,
  delivery, message requests, relay moves, the locked inbox, and the mailbox
  spool drain.
- `Core/Groups/` — group invite links.
- `Core/Transport/` — the 1:1 relay mailbox, group relay, and invite inbox
  connections, nearby links over Bluetooth and local Wi-Fi, the composite
  transport, relay settings, dropped relays, push registration, and relay ping
  measurement.
- `Core/Mesh/` — `MeshService`, the CoreBluetooth driver that feeds
  `pigeon-mesh` through the FFI.
- `Core/Notifications/` — local notifications and APNs registration for
  content-free push wake-ups.
- `Core/Storage/` — the vault, the encrypted store, and the core checkpoint
  store.
- `Core/Diagnostics/` — the closed set of identifier-free events the in-app
  diagnostic buffer accepts.
- `Features/` — SwiftUI screens.
