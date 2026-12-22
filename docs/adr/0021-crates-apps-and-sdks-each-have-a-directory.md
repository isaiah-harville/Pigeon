# 0021. Crates, apps, and SDKs each have a directory

- Status: Accepted
- Date: 2026-12-22

## Context

The Rust crates sat at the repository root beside `Pigeon/`, which held the
iOS app and also the Swift SDK that other apps embed. The Python SDK was in
`sdks/python/`. A web SDK and a root `Package.swift` come next (issue #263),
and nothing said where they go.

## Decision

- `crates/` holds every Rust crate, under its package name.
- `apps/ios/` holds the Xcode project, its targets and tests, and `PigeonFFI`,
  the Swift package only the app links.
- `sdks/<language>/` holds each package that other apps embed. The package's
  manifest is at the top of that directory: `sdks/swift/Package.swift`,
  `sdks/python/pyproject.toml`.
- `proto/`, `formal/`, `docs/`, `scripts/`, and `site/` stay at the root.
- `docs/pigeon-app` and `docs/pigeon-<crate>` stay as links to each
  component's own `docs/`, so no page on docs.pigeonwire.app changes its URL.

Crate, package, module, scheme, target, and bundle names do not change.

`.github/scripts/repository-layout.sed` maps the old paths to these.
`check-version-bumps.sh` applies it to the older commit it compares with, so a
moved file is not a change, and a moved file with a real edit is.

## Consequences

- `git log` needs `--follow` to show a file's history from before the move.
- GitHub links to old paths on `main` stop working. Links to a tag or a commit
  still work.
- Released changelog entries, older ADRs, and finished plans name the old paths.
- The map can go once every component has published a version from this layout.
