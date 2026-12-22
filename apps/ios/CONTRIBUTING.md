# Contributing to the app

Read the root [CONTRIBUTING.md](../../CONTRIBUTING.md) first.

Keep UI, session orchestration, transport, storage, and reusable package code
separate.

## Checks

Run these from the repository root:

```sh
xcodebuild build -project apps/ios/Pigeon.xcodeproj -scheme Pigeon -destination 'generic/platform=iOS' CODE_SIGNING_ALLOWED=NO
swiftlint lint --strict
git ls-files -z '*.swift' | xargs -0 swift-format lint --parallel --strict
```

## App-specific expectations

- Don't weaken Keychain accessibility to make background behavior easier.
- Don't show a contact as verified until the safety-number flow has verified
  it.
- Keep the relay UI honest. Relays can't read content, but they can see
  connection metadata.
- Update the docs when the contact card, relay, storage, or session formats or
  flows change.
