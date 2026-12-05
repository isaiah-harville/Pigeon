# Pigeon iOS

The `Pigeon/` directory contains the iOS SwiftUI app and Xcode project.

## Structure

- `Pigeon.xcodeproj` — Xcode project, scheme `Pigeon`.
- `Pigeon/App/` — app entry point and top-level scene setup.
- `Pigeon/Core/Identity/` — ML-DSA-65 identity, Keychain storage, the
  classical-identity upgrade, device move, and safety numbers.
- `Pigeon/Core/Contacts/` — contact model and QR contact-card wire format.
- `Pigeon/Core/Session/` — central session coordinator, Noise handshakes,
  per-contact `SecureSession`s, conversations, and messaging.
- `Pigeon/Core/Transport/` — BLE, relay, composite transport, relay settings,
  and relay latency measurement.
- `Pigeon/Core/Mesh/` — mesh service over any `Transport`.
- `Pigeon/Core/Storage/` — encrypted storage and vault key management.
- `Pigeon/Features/` — SwiftUI feature screens.
- `PigeonShareExtension/` — share extension that hands a shared link or text
  to the app through `Shared/SharedLinkInbox.swift`.

## Build

```sh
xcodebuild build -project Pigeon/Pigeon.xcodeproj -scheme Pigeon -destination 'generic/platform=iOS' CODE_SIGNING_ALLOWED=NO
```

The app source is available for transparency, review, and local development
under the source-available [LICENSE](LICENSE). It is not open source:
commercial use, redistribution as an app, and App Store/TestFlight publication
require permission from the Pigeon maintainers.

The app links the `PigeonFFI` package — the Rust `pigeon-core` messaging core
and `pigeon-mesh` transport layer, both bridged via UniFFI and shipped as one
XCFramework. `pigeon-core`, `pigeon-mesh`, and `pigeon-ffi` are MPL-2.0, so a
modified messaging-core file stays open. `pigeon-relay` is AGPL-3.0-only.
