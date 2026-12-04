# Pigeon Licensing

Pigeon is a multi-license repository. There is no single repository-wide
license grant.

| Path | License | Intent |
| --- | --- | --- |
| `Pigeon/` | [Pigeon Source Available License](Pigeon/LICENSE) | Source-available iOS app code for transparency, review, local development, and security research. Not open source; commercial use, app redistribution, and App Store/TestFlight publication require permission. |
| `pigeon-core/` | [GNU AGPL-3.0-only](pigeon-core/LICENSE) | Reusable Rust messaging core (MLS through OpenMLS, post-quantum suite `0x0051`). Open source and copyleft so modified versions offered to users stay source-available. |
| `pigeon-ffi/` | GNU AGPL-3.0-only (`license` field in `pigeon-ffi/Cargo.toml`) | UniFFI bridge for `pigeon-core` and `pigeon-mesh`; same copyleft terms as the crates it wraps. |
| `pigeon-mesh/` | [GNU AGPL-3.0-only](pigeon-mesh/LICENSE) | Reusable Rust mesh/transport crate (framing, fragmentation, flood routing, envelope). Open source and copyleft so modified versions offered to users stay source-available. |
| `pigeon-client/` | GNU AGPL-3.0-only (`license` field in `pigeon-client/Cargo.toml`) | Headless client library (vault, messaging engine, relay delivery) linking `pigeon-core` and `pigeon-mesh`; same copyleft terms as the crates it builds on. A planned relicense to MPL-2.0 lands in its own PR (`docs/design/client-harness-sdk-plan.md`). |
| `pigeon-cli/` | GNU AGPL-3.0-only (`license` field in `pigeon-cli/Cargo.toml`) | Terminal client built on `pigeon-client`; same copyleft terms as the crates it builds on. |
| `pigeon-e2e/` | GNU AGPL-3.0-only (`license` field in `pigeon-e2e/Cargo.toml`) | Test-only end-to-end harness, never published; same copyleft terms as the crates it drives. |
| `pigeon-relay/` | [GNU AGPL-3.0-only](pigeon-relay/LICENSE) | Reusable relay server. Open source and copyleft, including AGPL network source availability for modified network services. |

Files outside those directories are covered by the nearest applicable license
notice when one exists. If a file has no applicable license notice, no additional
reuse permission is granted beyond what copyright law and the hosting platform's
terms require.

This summary is informational. The license files linked above are the
authoritative terms for their respective paths.
