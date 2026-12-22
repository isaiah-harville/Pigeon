# Golden relay frames

One JSON file per relay WebSocket frame, in each direction. The relay, the Rust
client, and the iOS app all test against these files, so a frame cannot change
in one of them without failing its tests until the corpus and the others change
too.

| Directory | Endpoint | Protocol |
| --- | --- | --- |
| `mailbox-v5/` | `/ws` (pairwise mailboxes and invite inboxes) | mailbox protocol 5 |
| `mailbox-v6/` | `/ws` | the frames mailbox protocol 6 adds or changes |
| `group-v9/` | `/group/ws` (group relay, coordinator, Welcome drops) | group relay protocol 9 |
| `group-v10/` | `/group/ws` | the frames group relay protocol 10 adds or changes |
| `blob-v1/` | `/blob/ws` (attachment blobs) | blob protocol 1 |

A later directory holds only what its protocol adds or changes: the `hello`
and `compatible` that choose it, quiet and live publishes and `signal` in
`mailbox-v6/`, and quiet appends and `signal` in `group-v10/`. Every other
frame is the same as in the version before.

A file is named for its direction and its `type`: `client-*.json` is sent by a
client, `server-*.json` by the relay. `client-register-admitted.json` is the
`register` frame with an admission solution, and `client-publish-quiet.json`
and `client-publish-live.json` are `publish` with each `delivery`.

The corpus is the contract and is maintained by hand. Change a file in the same
PR that changes the frame in all three implementations.

## Who checks what

| Test | Checks |
| --- | --- |
| `crates/pigeon-relay/src/{mailbox,group}/tests/corpus.rs` | every client file parses to the expected message; every server message serializes to its file; the tests name every file |
| `crates/pigeon-client/src/relay/wire_corpus_tests.rs`, `wire_corpus_live_tests.rs` | the frames the Rust client sends serialize to their files; every server file parses. The client says `hello` in protocol 6 and 10, so it sends neither older `hello` |
| `crates/pigeon-relay/src/blob/corpus_tests.rs` | every blob client file parses to the expected header; every blob server message serializes to its file |
| `crates/pigeon-client/src/attachment/wire_corpus_tests.rs` | every blob client file is what the Rust client sends; every blob server file parses |
| `apps/ios/PigeonTests/{Mailbox,Group}FrameCorpusTests.swift` | the app's encoders produce each client file; its decoders read each server file |
| `apps/ios/PigeonTests/BlobFrameCorpusTests.swift` | the app's blob encoders produce each blob client file; its parser reads each blob server file; the test names every file |

Files compare as JSON values, so key order and whitespace do not matter.
The Rust client does not use push registration, and the
app does not send group push registration; those tests say so by name.

## Fixed values

Large keys and signatures repeat one byte, so their length is visible.

| Field | Value |
| --- | --- |
| ML-DSA-65 public key | `07` repeated 1952 bytes, hex |
| ML-DSA-65 signature | `08` repeated 3309 bytes, base64 |
| challenge nonce | `09` repeated 32 bytes, base64 |
| registration challenge nonce | `0a` repeated 32 bytes, base64 |
| mailbox (`subscribe`) | `ab` repeated 32 bytes, hex |
| recipient (`publish`) | `cd` repeated 32 bytes, hex |
| coordination id | bytes `00` to `1f`, hex |
| capability id | `06` repeated 32 bytes, hex |
| Welcome locator | `2a` repeated 32 bytes, hex |
| blob locator | `3c` repeated 32 bytes, hex |
| blob size, readers | `1048592` (one full sealed chunk), `3` |
| admission solution | `05` repeated 8 bytes, base64 |
| push token | `a1` repeated 32 bytes, hex |
| ciphertext, welcome | bytes `01 02 03` (`AQID`) |
| coordinator candidate | bytes `05 06` (`BQY=`) |
| envelope id | `0123456789abcdef0123456789abcdef` |
| request id | `6f9619ff-8b86-4d01-b42d-00cf4fc964ff` |
| relay version | `1.2.3` |
| timestamps | `1700000000` |
