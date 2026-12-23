# Pigeon app

These pages follow the app's README, `apps/ios/README.md`. The site publishes
only selected Markdown. It does not publish the Xcode project, build products,
user state, or app assets.

## Key areas

The app's source is under `apps/ios/Pigeon/`.

| Path | Contents |
| --- | --- |
| `Core/Identity/` | The ML-DSA-65 identity keys in the Keychain, safety numbers, startup, and moving an identity to a new phone. |
| `Core/Contacts/` | Contacts, version 4 contact cards, and display names. |
| `Core/Engine/` | Opens the SDK's client, maps its events, drains mail in the background, and moves the state of versions before 2.6.0 onto the SDK. |
| `Core/Session/` | `SessionManager`, which sends the user's commands to the SDK, records its events in history, and handles message requests and relay changes. |
| `Core/Groups/` | Group invite links. |
| `Core/Transport/` | Relay settings, relay status, and relay ping times. The SDK owns the connections. |
| `Core/Notifications/` | Local notifications, and APNs registration for content-free push wake-ups. |
| `Core/Storage/` | The vault, the encrypted store, and the checkpoint store the import reads. |
| `Core/Diagnostics/` | The closed set of events, with no identifiers, that the in-app diagnostic buffer accepts. |
| `Features/` | SwiftUI screens. |
