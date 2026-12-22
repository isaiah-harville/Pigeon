# Contributing to the app

Read the root contributor guide, `CONTRIBUTING.md`, first. Then read
`Pigeon/CONTRIBUTING.md` for the rules that apply only to the app.

## Checks

```sh
xcodebuild build -project Pigeon/Pigeon.xcodeproj -scheme Pigeon -destination 'generic/platform=iOS' CODE_SIGNING_ALLOWED=NO
swiftlint lint --strict
swift-format lint --recursive --parallel --strict Pigeon
```
