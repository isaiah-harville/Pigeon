# 0007. The SDK path is MPL-2.0

- Status: Accepted
- Date: 2026-12-04

## Context

Every Rust crate in Pigeon was `AGPL-3.0-only`. ADR 0006 made `pigeon-client`
a library that other apps and services embed as a messaging backend. Under the
AGPL, an app that links `pigeon-client` is one combined work, and its users,
including users who reach it over a network, are owed the source of all of
it. Closed apps cannot accept that, so they could not embed Pigeon at all. The
maintainer's own closed apps are among them, and so is any third party that
wants private messaging without building its own protocol. ADR 0006 left the
crate's license open. This record settles it.

The SDK path is the code an embedding app links: `pigeon-core`, `pigeon-mesh`,
`pigeon-ffi`, `pigeon-client`, and the protobuf schema and relay frame corpus
under `proto/`. The relay, the terminal client, and the `pigeon-e2e` test
harness are programs, not libraries. Nobody embeds them.

A relicense needs every copyright holder's consent. All commits in those paths
are the maintainer's. AI co-author trailers on some commits carry no copyright
claim. No outside contributor has a patch in those paths.

## Decision

`pigeon-core`, `pigeon-mesh`, `pigeon-ffi`, `pigeon-client`, `proto/`, and the
`formal/` models of the protocol are `MPL-2.0` from this commit forward.
`pigeon-relay`, `pigeon-cli`, and the test-only `pigeon-e2e` harness stay
`AGPL-3.0-only`. The iOS app keeps its
source-available terms in `Pigeon/LICENSE`.

## Alternatives considered

- **Keep AGPL.** Closed apps cannot embed the SDK, which defeats the purpose
  of `pigeon-client`.
- **Dual license, AGPL plus a commercial license.** Each embedder must
  negotiate a contract before writing a line of code. The maintainer would run
  a licensing business and would need a contributor license agreement from
  every outside contributor to keep selling it. The goal is adoption, not
  license revenue.
- **Apache-2.0.** An embedder could change Pigeon's protocol or crypto code
  and ship the change closed. MPL-2.0 allows the same embedding but keeps
  changes to Pigeon's own files open.

## Consequences

- A closed app can link the SDK crates and ship. MPL-2.0 copyleft is per file:
  a modified Pigeon file stays MPL-2.0 and its source must be offered with the
  app, while the app's own files keep any license.
- The relay and the terminal client stay AGPL, so a modified relay offered as
  a network service must still publish its source (AGPL §13). `pigeon-cli`
  links `pigeon-client`. That combination is allowed: MPL-2.0 §3.3 permits a
  Larger Work under the GNU licenses, and MPL-2.0 is a GPL-compatible license.
- Releases and commits before this one remain `AGPL-3.0-only`. Anyone who took
  a copy under those terms keeps them.
- Every source file in the SDK path that carries an SPDX header says
  `MPL-2.0`. Each SDK directory, `proto/`, and `formal/` has the MPL-2.0 text
  as its `LICENSE`.
- An outside contribution to an MPL-2.0 path is accepted under MPL-2.0
  ("inbound equals outbound"). `CONTRIBUTING.md` states this. A future
  relicense of these paths would again need every contributor's consent.
- `deny.toml` keeps `AGPL-3.0-only` on its allow list for the relay and the
  terminal client, and already allows `MPL-2.0`.
