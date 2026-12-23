# Contributing to Pigeon

Pigeon is security-sensitive software. Keep each contribution small and
reviewable, and say plainly what is built and what is only designed.

## Before changing code

Read these first:

- [README.md](README.md)
- [AGENTS.md](AGENTS.md)
- [docs/SECURITY_MODEL.md](docs/SECURITY_MODEL.md)
- [docs/ROADMAP.md](docs/ROADMAP.md)

For work in one package, also read its README. `pigeon-relay` also has a
[CONTRIBUTING.md](crates/pigeon-relay/CONTRIBUTING.md).

## Local checks

Run the check command before you open a pull request:

```sh
scripts/check.sh
scripts/check.sh --all
```

`scripts/check.sh` runs these checks:

- `xfmt --check .`, which is every linter, format check, and static check in one
  command. It lints every language, limits files to 500 lines, and runs the
  checks in `xfmt.toml`: Clippy, cargo-deny, `go vet`, SwiftLint, swift-format,
  `ty`, and the repository's own rules.
- the Rust tests, also with the `history` and `system-trust` features, and two
  ignored `pigeon-core` group-size tests
- the tests of the Go directory sample

The ban list in `deny.toml` stops a workspace crate from depending directly on
a classical asymmetric crate.

`xfmt --check .` needs these tools, and names any that is missing:

- xfmt: `cargo install xfmt --locked`
- cargo-deny: `cargo install --locked cargo-deny`
- Go 1.27 or newer, and [uv](https://docs.astral.sh/uv/)
- SwiftLint: `brew install swiftlint`
- swift-format, which comes with Xcode

Without a Mac, set `SWIFTLINT` and `SWIFT_FORMAT` to the Docker commands in
`.github/workflows/swift.yml`.

`xfmt --check --only clippy .` runs one check by its name in `xfmt.toml`. The
first run compiles the workspace and the Python package, which takes minutes.
In CI, the `xfmt` job runs every check except those that need a toolchain.
Each of these runs in the workflow of its language, so a new one needs a
`--skip` in `xfmt.yml` and an `--only` there.

`xfmt .` formats every language but Swift. For Swift, run
`scripts/check-swift-format.sh --fix` and `swiftlint fix`, as the pre-commit
hooks do.

On macOS, `--all` also rebuilds the XCFramework that the app and the messaging
SDK share. It runs the Swift tests of `apps/ios/PigeonFFI` and
`sdks/swift`, and it builds the app for a generic iOS device.

## End-to-end suite

`scripts/e2e.sh` runs two or more `pigeon-client` peers against a real
`pigeon-relay` behind a real `X25519MLKEM768` TLS proxy:

```sh
scripts/e2e.sh
```

It needs cargo and [uv](https://docs.astral.sh/uv/), and no Xcode. The proxy
runs on uv's managed Python, which bundles OpenSSL 3.5 or newer. On macOS,
`scripts/e2e.sh --swift` runs the `PigeonClientSDK` Swift tests against the
same relay and proxy.

Pull requests run the suite only when they change `pigeon-e2e` or its scripts.
The relay image and SDK package workflows run it before they publish. Run it
yourself when you change `pigeon-client`, the relay's mailbox, or relay TLS.

## Docs site

The docs site has its own commands:

```sh
uv run --group docs zensical build --strict
uv run python .github/scripts/check-docs-nav.py
```

## Security expectations

Follow the security invariants and the "Do Not Do" list in
[AGENTS.md](AGENTS.md#security-invariants). They apply to changes written by
people and by agents.

## Documentation expectations

Docs are source code. Update docs and doc comments in the same pull request
as the behavior when any of these change:

- transport behavior or relay semantics
- the QR code or contact card wire format
- how the cryptographic protocols fit together
- storage or Keychain behavior
- the build, release, deployment, or contribution workflow

A doc comment describes current behavior, not history. xfmt refuses other
comments, except license headers and those a tool reads.

Preview the docs site locally:

```sh
uv run --group docs zensical serve
```

The docs workflow builds the site with Zensical from `zensical.toml`. It then
generates rustdoc for `pigeon-core`, `pigeon-mesh`, `pigeon-relay`, and
`pigeon-client` under `public/api/` and deploys the result to GitHub Pages.
`scripts/serve-docs.sh` builds the site with rustdoc for `pigeon-core`,
`pigeon-mesh`, and `pigeon-relay`, and serves it locally.

Each crate keeps its pages in its own `docs/` folder. A symlink under `docs/`
brings them into the site, for example `docs/pigeon-core`. Zensical follows
only the symlinks whose folders are listed in `watch` in `zensical.toml`, so a
new crate folder needs both the symlink and the `watch` entry.
`.github/scripts/check-docs-nav.py` fails the docs workflow when a nav page was
not built.

## LLM and agent-assisted work

LLMs and coding agents are welcome here. Use them for exploration, mechanical
edits, test scaffolding, and first drafts.

You still own the change. Don't open a ticket or pull request that you have
not read yourself. You are responsible for reading the diff, understanding its
security effects, running the relevant checks, and fixing stale docs. For
crypto, identity, transport, storage, or relay work, add a short note to the
pull request. Name the invariant you preserved and what you verified by hand.

Don't paste secrets, private keys, user data, unreleased credentials, or
security-sensitive logs into an external LLM service.

## Pull request shape

Prefer pull requests that do one thing:

- a bug fix with a focused test
- a small feature with its docs updated
- a documentation-only clarification
- a mechanical cleanup that changes no behavior

State remaining limits plainly. A clear caveat is better than a confident
claim.

## License of contributions

A contribution takes the license of the path it changes, as
[LICENSING.md](LICENSING.md) lists:

- A patch to `crates/pigeon-core/`, `crates/pigeon-mesh/`,
  `crates/pigeon-ffi/`, `crates/pigeon-client/`, `proto/`, `formal/`, or
  `sdks/` is MPL-2.0.
- A patch to `crates/pigeon-relay/`, `crates/pigeon-cli/`, or `crates/pigeon-e2e/` is
  AGPL-3.0-only.
- A patch to `apps/ios/` falls under the Pigeon Source Available
  License.

When you open a pull request, you confirm that you have the right to license
your change under those terms.
