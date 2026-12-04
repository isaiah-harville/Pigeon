# Contributing to Pigeon

Pigeon is security-sensitive software. Contributions should be small, reviewable,
and honest about what is implemented versus what is only designed.

## Project sites

- Main site: [pigeonwire.app](https://pigeonwire.app/)
- Documentation: [docs.pigeonwire.app](https://docs.pigeonwire.app/)
- Support: [pigeonwire.app/support](https://pigeonwire.app/support/)
- Privacy policy: [pigeonwire.app/privacy-policy](https://pigeonwire.app/privacy-policy/)

## Before changing code

Read these first:

- [README.md](README.md)
- [AGENTS.md](AGENTS.md)
- [docs/SECURITY_MODEL.md](docs/SECURITY_MODEL.md)
- [docs/ROADMAP.md](docs/ROADMAP.md)

For package-specific work, also read the package README and CONTRIBUTING file.

## Local checks

`scripts/check.sh` runs `cargo fmt --all --check`, `cargo clippy --workspace
--all-targets --locked -- -D warnings`, `cargo test --workspace --locked`, and
the 500-line file-length check. On macOS, `--all` also rebuilds the
XCFramework, runs the Swift FFI tests, and builds the app for a generic iOS
device:

```sh
scripts/check.sh
scripts/check.sh --all
```

Docs and Swift style have their own commands:

```sh
uv run --group docs zensical build --strict
swiftlint lint --strict
swift-format lint --recursive --parallel Pigeon
```

## Security expectations

- Never log private keys, plaintext, message keys, root keys, chain keys, safety
  number seeds, raw Keychain values, or decrypted message bodies.
- Use CryptoKit or audited platform primitives. Do not implement cryptographic
  math in this repo.
- Keep wire formats deterministic and documented.
- Treat transport metadata as observable unless a document explicitly says it is
  protected.
- Preserve identity continuity. Identity resets and verification changes must be
  explicit and user-visible.

## Documentation expectations

Documentation is source, not decoration. Update docs and code comments in the
same PR as behavior changes when any of these change:

- transport behavior or relay semantics
- QR/contact-card wire format
- cryptographic protocol composition
- storage or Keychain behavior
- build, release, deployment, or contribution workflow

Write comments to explain the *why* of the code in front of you, not its history. Describe the current behavior plainly.

Build the docs locally with:

```sh
uv run --group docs zensical build --strict
```

Preview the site locally with:

```sh
uv run --group docs zensical serve
```

The published documentation is built with Zensical from `zensical.toml`, then
rustdoc for `pigeon-core`, `pigeon-mesh`, and `pigeon-relay` is generated under
`public/api/`, and the combined output is deployed to GitHub Pages.
`scripts/serve-docs.sh` builds the same combined site and serves it locally.

Each crate's pages live in its own `docs/` folder and reach the site through a
symlink under `docs/` (for example `docs/pigeon-core`). Zensical only follows
those symlinks for folders listed in `watch` in `zensical.toml`, and it skips
the rest without a warning, so a new crate folder needs both the symlink and the
`watch` entry.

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
