# Golden chat content

`app.json` holds what the iOS app puts in a chat, as the hex of its protobuf
bytes: a reply with a link preview, reactions, ephemeral chats, a screenshot
notice, and a shared relay in a 1:1 chat (`DirectApplication`), and a reply and
reactions in a group (`SendGroupMessage`, `SendGroupReaction`). Released apps
send and read these, so an entry never changes.

| Test | Checks |
| --- | --- |
| `apps/ios/PigeonFFI/Tests/PigeonFFITests/PigeonContentCorpusTests.swift` | the app's bridge writes each entry and reads it back |
| `crates/pigeon-client/src/client/tests/app_content.rs` | the client sends the same content, and hands a host the typed event for each entry |
