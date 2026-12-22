# Pigeon iOS

This directory contains the iOS SwiftUI app and Xcode project.

## Structure

- `Pigeon.xcodeproj` — Xcode project, scheme `Pigeon`.
- `Pigeon/App/` — app entry point and top-level scene setup.
- `Pigeon/Core/Identity/` — ML-DSA-65 identity, Keychain storage, the
  classical-identity upgrade, device move, and safety numbers.
- `Pigeon/Core/Contacts/` — contact model and QR contact-card wire format.
- `Pigeon/Core/Engine/` — opens the SDK's client, maps its events, and moves
  the state of versions before 2.6.0 onto it.
- `Pigeon/Core/Session/` — central session coordinator, conversations, and
  messaging.
- `Pigeon/Core/Transport/` — relay settings, relay status, and relay
  latency measurement.
- `Pigeon/Core/Storage/` — encrypted storage and vault key management.
- `Pigeon/Features/` — SwiftUI feature screens.
- `PigeonShareExtension/` — share extension that hands a shared link or text
  to the app through `Shared/SharedLinkInbox.swift`.

## Build

```sh
xcodebuild build -project apps/ios/Pigeon.xcodeproj -scheme Pigeon -destination 'generic/platform=iOS' CODE_SIGNING_ALLOWED=NO
```

The app source is available for transparency, review, and local development
under the source-available [LICENSE](LICENSE). It is not open source:
commercial use, redistribution as an app, and App Store/TestFlight publication
require permission from the Pigeon maintainers.

The app runs on `PigeonClientSDK`, in `sdks/swift/`: the Rust messaging core and
client, bridged via UniFFI. The small `PigeonFFI` package reads what versions
before 2.6.0 stored. `pigeon-core`, `pigeon-mesh`, and `pigeon-ffi` are MPL-2.0, so a
modified messaging-core file stays open. `pigeon-relay` is AGPL-3.0-only.
