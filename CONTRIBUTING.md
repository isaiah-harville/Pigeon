# Contributing to Pigeon

Pigeon is security-sensitive software. Contributions should be small, reviewable,
and honest about what is implemented versus what is only designed.

## Before changing code

Read these first:

- [README.md](README.md)
- [AGENTS.md](AGENTS.md)
- [docs/SECURITY_MODEL.md](docs/SECURITY_MODEL.md)
- [docs/ROADMAP.md](docs/ROADMAP.md)

For package-specific work, also read the package README, and its CONTRIBUTING
file where one exists (`pigeon-relay/CONTRIBUTING.md`).

## Local checks

`scripts/check.sh` runs `cargo fmt --all --check`, `cargo clippy --workspace
--all-targets --locked -- -D warnings`, `cargo test --workspace --locked`,
clippy and tests for `pigeon-ffi` with its `sdk` feature, two ignored
`pigeon-core` group-size tests, the 500-line file-length check,
`scripts/check-swift-classical-crypto.sh`, and `cargo deny check advisories
bans licenses sources`. The ban list in `deny.toml` stops a workspace crate
from depending directly on a classical asymmetric crate. Install cargo-deny
with `cargo install --locked cargo-deny`. On macOS, `--all` also rebuilds both
XCFrameworks (the app's and the messaging SDK's), runs the Swift tests of
`Pigeon/PigeonFFI` and `Pigeon/PigeonClientSDK`, and builds the app for a
generic iOS device:

```sh
scripts/check.sh
scripts/check.sh --all
```

`scripts/e2e.sh` runs the end-to-end suite: two or more `pigeon-client`
peers against a real `pigeon-relay` behind a real `X25519MLKEM768` TLS proxy.
It needs cargo and [uv](https://docs.astral.sh/uv/) (the proxy runs on uv's managed
Python, which bundles OpenSSL 3.5 or newer) and no Xcode. Pull requests run it
only when they change the harness; the relay image and SDK package workflows
run it before they publish. Run it yourself when you change the client, the
relay's mailbox, or relay TLS. On macOS, `scripts/e2e.sh --swift` runs the
`PigeonClientSDK` Swift tests against the same relay and proxy:

```sh
scripts/e2e.sh
```

Docs and Swift style have their own commands:

```sh
uv run --group docs zensical build --strict
uv run python .github/scripts/check-docs-nav.py
swiftlint lint --strict
git ls-files -z '*.swift' | xargs -0 swift-format lint --parallel --strict
```

## Security expectations

Follow the security invariants and the "Do Not Do" list in
[AGENTS.md](AGENTS.md#security-invariants). They apply to human and
agent-written changes alike.

## Documentation expectations

Documentation is source, not decoration. Update docs and code comments in the
same PR as behavior changes when any of these change:

- transport behavior or relay semantics
- QR/contact-card wire format
- cryptographic protocol composition
- storage or Keychain behavior
- build, release, deployment, or contribution workflow

Write comments to explain the *why* of the code in front of you, not its history. Describe the current behavior plainly.

Preview the site locally with:

```sh
uv run --group docs zensical serve
```

The published documentation is built with Zensical from `zensical.toml`, then
rustdoc for `pigeon-core`, `pigeon-mesh`, `pigeon-relay`, and `pigeon-client` is
generated under `public/api/`, and the combined output is deployed to GitHub
Pages. `scripts/serve-docs.sh` builds the site with rustdoc for `pigeon-core`,
`pigeon-mesh`, and `pigeon-relay` and serves it locally.

Each crate's pages live in its own `docs/` folder and reach the site through a
symlink under `docs/` (for example `docs/pigeon-core`). Zensical only follows
those symlinks for folders listed in `watch` in `zensical.toml`, so a new crate
folder needs both the symlink and the `watch` entry.
`.github/scripts/check-docs-nav.py` fails the docs workflow when a nav page was
not built.

## LLM and agent-assisted work

LLMs and coding agents are welcome here. They are useful for exploration,
mechanical edits, test scaffolding, and first drafts.

They are not a substitute for ownership. A ticket or pull request should not be
100% vibe-coded: the human submitter is responsible for reading the diff,
understanding security implications, running relevant checks, and correcting
stale comments or docs. For crypto, identity, transport, storage, or relay work,
include a short note in the PR explaining the invariant being preserved and what
you verified manually.

Do not paste secrets, private keys, user data, unreleased credentials, or
security-sensitive logs into an external LLM service.

## Pull request shape

Prefer PRs that do one thing:

- a bug fix with a focused test
- a small feature with docs updated
- a documentation-only clarification
- a mechanical cleanup that avoids behavior changes

Call out remaining limitations explicitly. Pigeon values clear caveats over
overconfident prose.

## License of contributions

A contribution is licensed under the license of the path it changes, as
[LICENSING.md](LICENSING.md) lists. A patch to `pigeon-core/`, `pigeon-mesh/`,
`pigeon-ffi/`, `pigeon-client/`, `proto/`, `formal/`, or
`Pigeon/PigeonClientSDK/` is MPL-2.0. A patch to `pigeon-relay/`,
`pigeon-cli/`, or `pigeon-e2e/` is AGPL-3.0-only. A patch to the rest of
`Pigeon/` falls under the Pigeon Source Available License. By opening a pull request,
you confirm you have the right to license your change under those terms.
