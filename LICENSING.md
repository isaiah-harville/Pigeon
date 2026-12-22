# Pigeon licensing

Each path in this repository has its own license. No single license covers
the whole repository.

| Path | License | Intent |
| --- | --- | --- |
| `apps/ios/` | [Pigeon Source Available License](apps/ios/LICENSE) | Source-available iOS app code for transparency, review, local development, and security research. It is not open source. Commercial use, redistribution as an app, and App Store or TestFlight publication need permission. |
| `sdks/swift/` | [MPL-2.0](sdks/swift/LICENSE) | Swift package that embeds the messaging SDK in other apps. Same terms as `pigeon-core`. |
| `crates/pigeon-core/` | [MPL-2.0](crates/pigeon-core/LICENSE) | Reusable Rust messaging core, MLS through OpenMLS on the post-quantum suite `0x0051`. The copyleft is per file. A closed app can embed it, and a modified Pigeon file stays MPL-2.0. |
| `crates/pigeon-ffi/` | [MPL-2.0](crates/pigeon-ffi/LICENSE) | UniFFI bridge for `pigeon-core` and `pigeon-mesh`, and for `pigeon-client` with its `sdk` feature. Same terms as the crates it wraps. |
| `crates/pigeon-mesh/` | [MPL-2.0](crates/pigeon-mesh/LICENSE) | Reusable Rust crate for the packet and session envelope around relay items. Same terms as `pigeon-core`. |
| `crates/pigeon-client/` | [MPL-2.0](crates/pigeon-client/LICENSE) | Headless client library with the vault, messaging engine, and relay delivery, for other apps to embed. Same terms as `pigeon-core`. |
| `sdks/python/` | [MPL-2.0](sdks/python/LICENSE) | Python package that embeds the messaging SDK in servers, bots, and scripts. Same terms as `pigeon-core`. |
| `proto/` | [MPL-2.0](proto/LICENSE) | Protobuf wire schema and the golden relay frame corpus (`proto/relay/`) shared by the SDK crates, the relay, and the app. |
| `formal/` | [MPL-2.0](formal/LICENSE) | ProVerif models of the protocol. Same terms as the protocol code they model. |
| `crates/pigeon-cli/` | GNU AGPL-3.0-only (`license` field in `crates/pigeon-cli/Cargo.toml`) | Terminal client built on `pigeon-client`. It links MPL-2.0 crates, which MPL-2.0 §3.3 permits in a larger work under the GNU licenses. |
| `crates/pigeon-e2e/` | GNU AGPL-3.0-only (`license` field in `crates/pigeon-e2e/Cargo.toml`) | Test-only end-to-end harness, never published. It is not part of the SDK path. |
| `crates/pigeon-relay/` | [GNU AGPL-3.0-only](crates/pigeon-relay/LICENSE) | Reusable relay server. Open source and copyleft. A modified relay offered as a network service must publish its source. |

A file outside those directories is covered by the nearest license notice that
applies to it. A file with no such notice grants no reuse permission beyond
what copyright law and the hosting platform's terms require.

The SDK path (`pigeon-core`, `pigeon-mesh`, `pigeon-ffi`, `pigeon-client`,
`proto/`, and `formal/`) moved from AGPL-3.0-only to MPL-2.0 in
[ADR 0007](docs/adr/0007-the-sdk-path-is-mpl-2-0.md). Earlier commits and
releases of those paths remain available under AGPL-3.0-only.

This page is a summary. The license file for each path holds the binding
terms.
