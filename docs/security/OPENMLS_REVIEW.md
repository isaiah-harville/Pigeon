# OpenMLS Dependency Review

## Decision

Pigeon uses the stable OpenMLS 0.9.0 crate family for RFC 9420 messaging:
every chat, 1:1 or group, is an MLS group
([ADR 0004](../adr/0004-one-to-one-chats-are-two-member-mls-groups.md)). The
selected cipher suite is `0x0051`, `MLS_192_MLKEM768_AES256GCM_SHA384_MLDSA65`,
from
`draft-ietf-mls-pq-ciphersuites` ([ADR 0002](../adr/0002-post-quantum-only-asymmetric-cryptography.md)).

Exact production dependencies:

| Crate | Version | Default features |
| --- | --- | --- |
| `openmls` | 0.9.0 | disabled |
| `openmls_rust_crypto` | 0.6.0 | disabled; `draft-ietf-mls-pq-ciphersuites` enabled |
| `openmls_traits` | 0.6.0 | disabled; `draft-ietf-mls-pq-ciphersuites` enabled |
| `openmls_basic_credential` (tests only) | 0.6.0 | disabled; `draft-ietf-mls-pq-ciphersuites` enabled |
| `tls_codec` | 0.5.0 | disabled; `derive`, `mls`, `serde`, and `std` enabled |
| `ml-dsa` | 0.1.1 | disabled; `alloc` enabled |

`openmls` itself does not take `draft-ietf-mls-pq-ciphersuites`. Its weak
`openmls_sqlite_storage?/...` feature edge pulls `rusqlite` 0.37 into Cargo's
lock resolution, which conflicts with the relay's `rusqlite`. On `openmls` the
feature only adds the post-quantum suites to default leaf capabilities, and
Pigeon sets leaf capabilities explicitly to `0x0051` alone. Any MLS object on
another suite is refused with `Error::UnsupportedCiphersuite`.

`ml-dsa` is the same exact version `openmls_rust_crypto` compiles in, so the
lockfile carries one copy. It has not been audited
([SECURITY_REVIEW.md](../SECURITY_REVIEW.md#audit-scope-post-quantum-release)).
The suite's code points are provisional until the draft becomes an RFC.

`openmls_rust_crypto` still compiles the classical suites, so `ed25519-dalek`,
`x25519-dalek`, `curve25519-dalek`, and `p256` stay in the lockfile. `deny.toml`
bans them as direct dependencies of any workspace crate; `cargo tree -i
ed25519-dalek` shows only `openmls_rust_crypto` and the test-only
`openmls_basic_credential` as parents.

Pigeon stores OpenMLS's values through its own compact codec,
`pigeon-core/src/storage/openmls_codec.rs`
([ADR 0003](../adr/0003-mls-members-named-by-digest-with-keys-in-the-leaf.md)).

OpenMLS and its RustCrypto provider require Rust 1.91.0. Pigeon's development
toolchain is pinned in `rust-toolchain.toml`.

## Forbidden release features

Pigeon release builds must not enable OpenMLS `content-debug`, `crypto-debug`,
`test-utils`, `extensions-draft`, `extensions-draft-test-dependencies`,
`targeted-messages-draft`, `virtual-clients-draft`, `all-ciphersuites`, or
`unchecked-conversions`. The one draft feature allowed is
`draft-ietf-mls-pq-ciphersuites` ([ADR 0002](../adr/0002-post-quantum-only-asymmetric-cryptography.md)).

## Release gates

- `cargo tree -e features` must show none of the forbidden features.
- `cargo audit` and `cargo deny check advisories licenses bans sources` must
  report no reachable unsuppressed security advisory in the selected OpenMLS,
  HPKE, signature, AEAD, or storage dependency graph.
- The MLS create, Welcome/join, application-message, reload, secret-deletion,
  recovery, capability-rotation, and persistence-failure tests must pass.
- `pigeon-core` and `pigeon-ffi` must build for `aarch64-apple-ios`,
  `aarch64-apple-ios-sim`, and `aarch64-apple-darwin`.
- OpenMLS storage mutations and deletions must participate in Pigeon's
  persistence-before-output transaction.
- The dependency and integration must receive external security review before
  Pigeon claims audit readiness. Passing these gates is not an independent
  audit.

## Upstream security baseline

The review includes the published OpenMLS advisories for improper secret-tree
persistence and improper tag validation. Pigeon does not allow an advisory
suppression to substitute for a patched dependency. Any newly reported
reachable advisory blocks the next release until a patched exact version is
available and the full MLS test matrix passes again.

The stable 0.9.0 RustCrypto graph currently includes `proc-macro-error2` 2.0.1
through `hax-lib` and libcrux SHA-3. RustSec marks that proc-macro unmaintained
but does not report a vulnerability or unsoundness. It is used at compile time,
is not a direct Pigeon dependency, and remains visible as a `cargo audit` and
`cargo deny` warning. Pigeon must remove it when the OpenMLS/HPKE graph provides
a maintained replacement; any security-impacting advisory remains a release
blocker.

## Integration verification

The initial 0.9.0 integration was verified on 2026-08-25, on the classical
suite `MLS_128_DHKEMX25519_AES128GCM_SHA256_Ed25519` that Pigeon 1.4 used, with:

- a real two-member OpenMLS create, add, Welcome/join, encrypt, and decrypt
  smoke test using the selected cipher suite;
- the complete `pigeon-core` and `pigeon-ffi` Rust test suites;
- warning-free `pigeon-core` Clippy checks;
- `pigeon-core` and `pigeon-ffi` checks for `aarch64-apple-ios`,
  `aarch64-apple-ios-sim`, and `aarch64-apple-darwin`; and
- the full `cargo deny` advisory, license, ban, and source policy.

The stateful integration additionally covers authenticated policy changes,
post-join history, post-removal secrecy, recovery without the owner online,
stale and removed recovery signers, relay-capability replacement, and
persistence failure before any recovery effect is released.

On 2026-09-23, the debug boundary test that creates 3-, 32-, and 128-member
groups completed its test body in 0.77 seconds on an Apple Silicon development
host. The test process reported a 95,764,480-byte maximum resident set and a
71,156,336-byte peak memory footprint. These numbers are a reproducible
regression baseline for the maximum roster, not an iPhone release benchmark;
physical-device profiling remains a separate release-validation step. Both
measurements predate the move to suite `0x0051` in 2.0.0, whose keys,
KeyPackages, and Welcomes are much larger. The post-quantum sizes for a
128-member group are in the
[migration plan](../design/post-quantum-migration-plan.md).

Upstream references:

- <https://github.com/openmls/openmls/security>
- <https://github.com/openmls/openmls/blob/main/CHANGELOG.md>
- <https://github.com/openmls/openmls>
