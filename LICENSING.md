# Pigeon Licensing

Pigeon is a multi-license repository. There is no single repository-wide
license grant.

| Path | License | Intent |
| --- | --- | --- |
| `Pigeon/` | [Pigeon Source Available License](Pigeon/LICENSE) | Source-available iOS app code for transparency, review, local development, and security research. Not open source; commercial use, app redistribution, and App Store/TestFlight publication require permission. |
| `Pigeon/PigeonClientSDK/` | [MPL-2.0](Pigeon/PigeonClientSDK/LICENSE) | Swift package that embeds the messaging SDK in other apps; part of the SDK path, so it overrides the `Pigeon/` license above. |
| `pigeon-core/` | [MPL-2.0](pigeon-core/LICENSE) | Reusable Rust messaging core (MLS through OpenMLS, post-quantum suite `0x0051`). File-level copyleft: closed apps can embed it, and modified Pigeon files stay MPL-2.0. |
| `pigeon-ffi/` | [MPL-2.0](pigeon-ffi/LICENSE) | UniFFI bridge for `pigeon-core` and `pigeon-mesh`, and for `pigeon-client` with its `sdk` feature; same terms as the crates it wraps. |
| `pigeon-mesh/` | [MPL-2.0](pigeon-mesh/LICENSE) | Reusable Rust mesh/transport crate (framing, fragmentation, flood routing, envelope). Same terms as `pigeon-core`. |
| `pigeon-client/` | [MPL-2.0](pigeon-client/LICENSE) | Headless client library (vault, messaging engine, relay delivery) that other apps embed. Same terms as `pigeon-core`. |
| `proto/` | [MPL-2.0](proto/LICENSE) | Protobuf wire schema and the golden relay frame corpus (`proto/relay/`) shared by the SDK crates, the relay, and the app. |
| `formal/` | [MPL-2.0](formal/LICENSE) | ProVerif models of the protocol; same terms as the protocol code they model. |
| `pigeon-cli/` | GNU AGPL-3.0-only (`license` field in `pigeon-cli/Cargo.toml`) | Terminal client built on `pigeon-client`. It links MPL-2.0 crates, which MPL-2.0 §3.3 permits in a larger work under the GNU licenses. |
| `pigeon-e2e/` | GNU AGPL-3.0-only (`license` field in `pigeon-e2e/Cargo.toml`) | Test-only end-to-end harness, never published. It is not part of the SDK path. |
| `pigeon-relay/` | [GNU AGPL-3.0-only](pigeon-relay/LICENSE) | Reusable relay server. Open source and copyleft, including AGPL network source availability for modified network services. |

Files outside those directories are covered by the nearest applicable license
notice when one exists. If a file has no applicable license notice, no additional
reuse permission is granted beyond what copyright law and the hosting platform's
terms require.

The SDK path (`pigeon-core`, `pigeon-mesh`, `pigeon-ffi`, `pigeon-client`,
`proto/`, and `formal/`) moved from AGPL-3.0-only to MPL-2.0 in
[ADR 0007](docs/adr/0007-the-sdk-path-is-mpl-2-0.md). Earlier commits and
releases of those paths remain available under AGPL-3.0-only.

This summary is informational. The license files linked above are the
authoritative terms for their respective paths.
