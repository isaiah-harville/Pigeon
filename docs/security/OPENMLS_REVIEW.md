# OpenMLS dependency review

## Decision

Pigeon uses the stable OpenMLS 0.9.0 crate family for RFC 9420 messaging.
Every chat, 1:1 or group, is an MLS group
([ADR 0004](../adr/0004-one-to-one-chats-are-two-member-mls-groups.md)). The
cipher suite is `0x0051`, `MLS_192_MLKEM768_AES256GCM_SHA384_MLDSA65`, from
`draft-ietf-mls-pq-ciphersuites`
([ADR 0002](../adr/0002-post-quantum-only-asymmetric-cryptography.md)).

Pigeon pins these exact production dependencies. Default features are off for
every crate in the table.

| Crate | Version | Features enabled |
| --- | --- | --- |
| `openmls` | 0.9.0 | none |
| `openmls_rust_crypto` | 0.6.0 | `draft-ietf-mls-pq-ciphersuites` |
| `openmls_traits` | 0.6.0 | `draft-ietf-mls-pq-ciphersuites` |
| `openmls_basic_credential` (tests only) | 0.6.0 | `draft-ietf-mls-pq-ciphersuites` |
| `tls_codec` | 0.5.0 | `derive`, `mls`, `serde`, and `std` |
| `ml-dsa` | 0.1.1 | `alloc` |

`openmls` itself doesn't take `draft-ietf-mls-pq-ciphersuites`. Its weak
`openmls_sqlite_storage?/...` feature edge pulls `rusqlite` 0.37 into Cargo's
lock resolution, which conflicts with the relay's `rusqlite`. On `openmls`, the
feature only adds the post-quantum suites to the default leaf capabilities.
Pigeon sets leaf capabilities explicitly to `0x0051` alone. Any MLS object on
another suite is refused with `Error::UnsupportedCiphersuite`.

`ml-dsa` is the exact version that `openmls_rust_crypto` compiles in, so the
lockfile carries one copy. It hasn't been audited
([SECURITY_REVIEW.md](../SECURITY_REVIEW.md#audit-scope-post-quantum-release)).
The suite's code points are provisional until the draft becomes an RFC.

`openmls_rust_crypto` still compiles the classical suites, so `ed25519-dalek`,
`x25519-dalek`, `curve25519-dalek`, and `p256` stay in the lockfile. `deny.toml`
bans them as direct dependencies of any workspace crate.
`cargo tree -i ed25519-dalek` shows only `openmls_rust_crypto` and the
test-only `openmls_basic_credential` as parents.

Pigeon stores OpenMLS's values through its own compact codec,
`crates/pigeon-core/src/storage/openmls_codec.rs`
([ADR 0003](../adr/0003-mls-members-named-by-digest-with-keys-in-the-leaf.md)).

OpenMLS and its RustCrypto provider need Rust 1.91.0. `rust-toolchain.toml`
pins Pigeon's development toolchain.

## Forbidden release features

Pigeon release builds must not turn on these OpenMLS features:

- `content-debug`
- `crypto-debug`
- `test-utils`
- `extensions-draft`
- `extensions-draft-test-dependencies`
- `targeted-messages-draft`
- `virtual-clients-draft`
- `all-ciphersuites`
- `unchecked-conversions`

The one draft feature allowed is `draft-ietf-mls-pq-ciphersuites`
([ADR 0002](../adr/0002-post-quantum-only-asymmetric-cryptography.md)).

## Release gates

- `cargo tree -e features` must show none of the forbidden features.
- `cargo audit` and `cargo deny check advisories licenses bans sources` must
  report no reachable, unsuppressed security advisory in the OpenMLS, HPKE,
  signature, AEAD, or storage dependency graph.
- The MLS create, Welcome and join, application message, reload, secret
  deletion, recovery, capability rotation, and persistence failure tests must
  pass.
- `pigeon-core` and `pigeon-ffi` must build for `aarch64-apple-ios`,
  `aarch64-apple-ios-sim`, and `aarch64-apple-darwin`.
- OpenMLS storage writes and deletions must take part in Pigeon's transaction,
  which persists state before it releases any output.
- The dependency and the integration must get an external security review
  before Pigeon claims audit readiness. Passing these gates isn't an
  independent audit.

## Upstream security baseline

The review includes the published OpenMLS advisories for improper secret-tree
persistence and improper tag validation. Pigeon never accepts an advisory
suppression in place of a patched dependency. Any new reachable advisory
blocks the next release until a patched exact version is available and the
full MLS test matrix passes again.

The stable 0.9.0 RustCrypto graph includes `proc-macro-error2` 2.0.1, through
`hax-lib` and libcrux SHA-3. RustSec marks that proc-macro crate unmaintained,
but reports no vulnerability or unsoundness. It runs only at compile time and
isn't a direct Pigeon dependency. It still shows as a `cargo audit` and
`cargo deny` warning. Pigeon must remove it once the OpenMLS and HPKE graph has
a maintained replacement. Any advisory that affects security still blocks a
release.

## Integration verification

The first 0.9.0 integration was verified on 2026-08-25, on the classical suite
`MLS_128_DHKEMX25519_AES128GCM_SHA256_Ed25519` that Pigeon 1.4 used. The checks
were:

- a real two-member OpenMLS smoke test on that suite that creates a group,
  adds a member, joins from the Welcome, encrypts, and decrypts
- the complete `pigeon-core` and `pigeon-ffi` Rust test suites
- `pigeon-core` Clippy checks with no warnings
- `pigeon-core` and `pigeon-ffi` checks for `aarch64-apple-ios`,
  `aarch64-apple-ios-sim`, and `aarch64-apple-darwin`
- the full `cargo deny` advisory, license, ban, and source policy

The stateful integration also covers these cases:

- authenticated policy changes
- history after a join
- secrecy after a removal
- recovery without the owner online
- stale and removed recovery signers
- relay capability replacement
- a persistence failure before any recovery effect is released

On 2026-09-23, the debug boundary test that creates 3-, 32-, and 128-member
groups finished its test body in 0.77 seconds on an Apple Silicon development
machine. The test process reported a maximum resident set of 95,764,480 bytes
and a peak memory footprint of 71,156,336 bytes. These numbers are a
reproducible regression baseline for the largest roster, not an iPhone release
benchmark. Profiling on a physical device is a separate release check. Both
measurements are from before the move to suite `0x0051` in 2.0.0, whose keys,
KeyPackages, and Welcomes are much larger. The
[migration plan](../design/post-quantum-migration-plan.md) has the
post-quantum sizes for a 128-member group.

## Upstream references

- <https://github.com/openmls/openmls/security>
- <https://github.com/openmls/openmls/blob/main/CHANGELOG.md>
- <https://github.com/openmls/openmls>
