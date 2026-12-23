# Attachments: photos, videos, and files

Issue #261. Decision record:
[ADR 0011](../adr/0011-attachments-are-encrypted-blobs-on-the-recipients-relay.md).
This is the specification the relay, `pigeon-core`, `pigeon-client`, the app,
and the terminal client implement. Link previews (#262) reuse it: a preview
image is an attachment.

## Data shapes

| Shape | Lives in | What it is |
| --- | --- | --- |
| Attachment key | `AttachmentPointer.key` | 32 random bytes, one per attachment, never reused |
| Chunk | sender memory only | 1 MiB of plaintext (`CHUNK_BYTES` = 1,048,576); the last one padded |
| Blob | relay | one sealed chunk: `CHUNK_BYTES + 16` bytes at most (`MAX_BLOB_BYTES`) |
| Locator | pointer and relay | `SHA-256("pigeon/attachment-blob/v1" \|\| blob)`, 32 bytes |
| `AttachmentPointer` | inside MLS | where the blobs are and how to open them |
| Scope | relay | who pays for a blob: a mailbox address or a group coordination id |

## Encryption (`pigeon-core`, `attachment` module)

For an attachment of `size` bytes:

- `count = max(1, ceil(size / CHUNK_BYTES))`. At most `MAX_ATTACHMENT_CHUNKS`
  = 100, so at most 100 MiB.
- Chunks `0..count-1` are exactly `CHUNK_BYTES`. The last chunk holds the
  remaining `r` bytes, zero-padded to `min(CHUNK_BYTES, max(1024,
  next_power_of_two(r)))`. The relay sees only full chunks and one
  power-of-two tail.
- Chunk `i` is sealed with AES-256-GCM under the attachment key:
  - nonce: four zero bytes, then `i` as a big-endian `u64`;
  - associated data: `"pigeon/attachment-chunk/v1" || u32be(i) || u32be(count)`.
  A fresh key per attachment makes counter nonces safe. Binding `count`
  stops truncation and reordering.
- Each sealed chunk is a blob whose locator is its domain-separated SHA-256.
  The locators commit the ciphertext, and the key and locators sit in the
  MLS-authenticated pointer, so every reader of a message decrypts the same
  bytes even though AES-GCM is not key-committing.

Opening checks, in order: the pointer is valid (below); each fetched blob
hashes to its locator; each chunk decrypts; every chunk but the last is
exactly `CHUNK_BYTES`; the last has exactly the padded length that `size`
implies; and the padding is all zero. The plaintext is the first `size`
bytes. Any failure is an error for that attachment, never partial output.

The API is chunk-at-a-time, so a host never holds a whole video:
`AttachmentSealer::new(size)` yields the key and chunk count, `seal(i,
plaintext)` returns a blob and its locator, and `AttachmentOpener::new(&pointer)`
opens chunk `i` from a blob. `blob_locator(&blob)` is public, so the relay
and every client compute locators with one function.

The crate uses `aes-gcm` 0.10.3, the AES-GCM that `openmls_rust_crypto`
already compiles in. It adds no crate to `Cargo.lock`.

## Wire: `pigeon-core/proto/pigeon/wire/v1/attachment.proto`

```proto
message AttachmentPointer {
  string relay_url = 1;               // wss:// URL of the relay holding the blobs
  repeated bytes chunk_locators = 2;  // 32 bytes each, in chunk order, 1..=100
  bytes key = 3;                      // 32 bytes
  uint64 size = 4;                    // plaintext bytes before padding
  string media_type = 5;              // MIME type, e.g. image/jpeg
  string file_name = 6;               // optional, display only
  uint32 width = 7;                   // pixels, 0 when not an image or video
  uint32 height = 8;
  uint32 duration_ms = 9;             // 0 when not a video or audio clip
  bytes thumbnail = 10;               // optional JPEG, at most 16 KiB
}
```

It is carried by `DirectMessage.attachments = 4` (1:1),
`GroupText.attachments = 3` (in MLS), `SendGroupMessage.attachments = 6`
(host command), and `GroupMessageReceived.attachments = 7` (host event). A
message's text may be empty only when it has at least one attachment.

The core validates every pointer where it enters (a host command or a
decrypted message), before anything else reads it:

| Field | Rule |
| --- | --- |
| `relay_url` | 1..=`MAX_RELAY_URL_BYTES`, `wss://` (or `ws://` only in tests that already allow it) |
| `chunk_locators` | 1..=100 entries, 32 bytes each, count equal to the one `size` implies |
| `key` | exactly 32 bytes |
| `size` | at most `100 * CHUNK_BYTES` |
| `media_type` | 1..=127 bytes of printable ASCII containing one `/` |
| `file_name` | at most 255 bytes, no `/`, `\`, NUL, or control characters |
| `thumbnail` | at most 16 KiB |
| per message | at most 10 attachments and 64 KiB of encoded pointers |

Hosts still treat `file_name`, `media_type`, and the dimensions as claims: the
app decodes images with a pixel cap and never uses a file name as a path.

## Relay: blob protocol 1 on `/blob/ws`

A separate WebSocket keeps chunk frames off the mailbox and group sockets and
their limits. Text frames are JSON; blob bytes travel in the binary frame that
immediately follows a `put_*` or `blob` frame. The relay handles one frame at a
time and replies in order, so a client may pipeline puts.

Client to relay:

| Frame | Fields |
| --- | --- |
| `hello` | `min_protocol_version`, `max_protocol_version` (first frame) |
| `put_mailbox` | `locator`, `recipient` (hex mailbox address), `size`; then the binary blob |
| `put_group` | `locator`, `coordination_id`, `capability_id`, `readers` (1..=128), `signature` (base64), `size`; then the binary blob |
| `get` | `locator` |

Relay to client: `compatible` and `incompatible` (as on `/ws`), `stored
{locator}`, `blob {locator, size}` then the binary blob, `missing {locator}`,
and `error {locator?, reason}` with `reason` one of `rejected`, `at_capacity`,
`unauthorized`, or `protocol`. Error replies never echo an address or content.

Rules:

- A blob is refused (`rejected`) if it is empty, over `MAX_BLOB_BYTES`, its
  length differs from `size`, or it does not hash to `locator`.
- `put_mailbox` needs no authentication, like `publish`. The blob is charged to
  the recipient's mailbox scope and counts as 15 readers: each of two people can
  list 8 devices ([ADR 0018](../adr/0018-one-person-uses-several-devices-each-with-its-own-identity.md)),
  and the one that uploads does not fetch. The relay uses this number for every
  1:1 blob, and the frame has no count. The sender is anonymous, so a count from
  it would limit nobody, and it would tell the relay how many devices a chat has.
  A relay older than 0.10.1 counts one reader. The upload works there too, but
  the fourth fetch gets `missing`.
- `put_group` is signed by a current append capability of the group:
  ML-DSA-65 over `"pigeon/blob-put/v1" || coordination_id || capability_id ||
  locator || u32be(readers)`. The relay checks the capability is in the
  group's current set with `can_append`, the same lookup an append uses, else
  `unauthorized`. The core's `PigeonClient::sign_group_blob_put` makes this
  signature, with the empty ML-DSA context like every Pigeon signature. The signature names the content-addressed locator, so a
  replay can only store the same bytes again.
- Storing a locator that is already stored replies `stored` and charges
  nothing, so a retry after a lost reply is safe.
- Each `get` spends one fetch. A blob is deleted with its last fetch (three
  per reader) or at its expiry, whichever is first.
- Quotas: at most `PIGEON_RELAY_BLOB_SCOPE_BYTES` (default 1 GiB) and 4,096
  blobs per scope, and `PIGEON_RELAY_BLOB_TOTAL_BYTES` (default 10 GiB) in all,
  else `at_capacity`. `PIGEON_RELAY_BLOB_TTL_SECS` defaults to 30 days.
- Blobs are stored durably (SQLite, its own `blobs.sqlite3`) and committed
  before `stored` is sent. Blob traffic shares the relay's connection slots and
  inbound byte budget; the socket accepts text frames of at most 16 KiB and
  binary frames of at most `MAX_BLOB_BYTES`. A put never triggers a push.

The relay sees: a scope, a padded length, a reader count, and when a
connection stored or fetched a blob. That is less than it sees of a mailbox
publish. The relay version becomes 0.7.0.

## Client flow

Sending (`pigeon-client`, and the app through the FFI):

1. Pick the relay. 1:1: the recipient's card relays in order, first that
   accepts. Group: the group relay.
2. Seal and upload each chunk over `/blob/ws` (`put_mailbox` with the
   recipient's mailbox address, or `put_group` with a core-signed transcript;
   the core signs inside its identity boundary, as it does relay challenges,
   with `readers` = member count minus one).
3. Only after every chunk of every attachment is `stored`, send the message
   with its pointers through the normal 1:1 or group path. A message never
   names a blob the relay has not stored.

A failed upload leaves the message unsent and retryable; the sender keeps its
own copy of the media. Blobs from an abandoned attempt expire.

Receiving: the message event carries the pointers (with thumbnails) at once.
The reader connects only to a relay it already uses: one of its own or its
groups' relays, current ones or ones left in the last 60 days. A pointer that
names any other relay fails without a connection, so a sender cannot learn a
reader's network address.

The host fetches the blobs over `/blob/ws` with `get`, verifies, and opens
them. `missing` means expired or used up; the host shows "no longer available"
and keeps the thumbnail.

## App behavior

- Composer: attach from the photo library (`PHPickerViewController`, several
  at once), the camera, or Files; paste and drag and drop where iOS allows.
  Up to 10 per message.
- Photos are re-encoded as JPEG (long edge at most 4096 px, quality 0.85) with
  all metadata removed. The composer shows "Location removed" with a switch to
  include it for that message, which sends the original bytes instead.
- Videos are exported to HEVC 1080p with metadata removed. Over 100 MiB after
  export, the composer says the video is too long to send.
- Files are sent as they are, with their name and type.
- Thumbnails: JPEG, longest edge at most 320 px, at most 16 KiB; the app lowers
  quality and size until the message's pointers fit 64 KiB.
- Inline media shows the thumbnail at once, upload and download progress, and
  Retry on failure. Photos download on view; files and videos on tap.
- Photos viewer per chat: a grid of every photo and video, newest first, then a
  full-screen swipeable pager with zoom, sender and time, jump to message, save
  to Photos, and share. Files open in Quick Look and can be shared.
- Received media is sealed under the vault key, one file per attachment, with
  `completeFileProtectionUntilFirstUserAuthentication`, so a running app saves
  it while locked. A failed save marks the attachment failed with Retry; it is
  never dropped silently. A cold launch while locked does not fetch blobs; it
  fetches after unlock. The notification extension never sees pointers.
- Every image the app decodes (thumbnail or full) goes through `CGImageSource`
  with a pixel cap: thumbnails at most 1024 px on a side, full images at most
  50 megapixels and 16,384 px on a side. Anything larger or malformed shows as
  a file.

## Terminal client

`/file <path>` in a chat sends a file as it is, with its name and a type from
its extension, and says that metadata is not removed. Received attachments are
listed under the message with a number; `/save <n> [dir]` fetches, verifies,
and writes attachment `n` to `dir` (default the current directory) under a
sanitized name that never overwrites an existing file.

## Open questions from the issue, answered

- **Maximum sizes.** 100 MiB per attachment, 10 attachments per message, 64 KiB
  of pointers per message. Photos are at most 4096 px on the long edge after
  re-encoding. Large enough for phone video at 1080p for several minutes; small
  enough that a 1 GiB scope quota holds ten of them.
- **How long the relay keeps an undownloaded blob, and members who never
  fetch.** 30 days, the mailbox TTL, so a message and its media expire
  together. A group blob is deleted once every intended reader has fetched it
  (three fetches each) or at 30 days. A 1:1 blob allows 45 fetches, so in
  practice it stays for the 30 days. That was already so, because a device
  fetches a blob once unless its connection drops. A member who never fetches holds that
  quota until expiry, and a member back after 30 days sees the thumbnail and
  "no longer available".
- **Video: transcode or send as is.** Transcode to HEVC 1080p on send. It
  removes location metadata, which a phone video always carries, and turns a
  1 GB 4K clip into tens of megabytes. Sending a video through Files sends it
  unchanged, within the 100 MiB limit.
- **Nearby links.** The pointer and thumbnail travel on any transport. The full
  media needs a relay in this version; carrying blobs over nearby links is a
  follow-up.

## Delivery plan

| PR | Change | Depends on |
| --- | --- | --- |
| 1 | This document and ADR 0011 | - |
| 2 | Relay `/blob/ws`, quotas, expiry, 0.7.0 | 1 |
| 3 | `attachment.proto`, core sealing and opening, pointer validation, group put signing | 1 |
| 4 | `pigeon-client` upload, fetch, send, events; e2e photo over the relay | 2, 3 |
| 5 | Terminal client `/file` and `/save` | 4 |
| 6 | FFI and the app: composer, inline media, Photos viewer, Quick Look, vault storage | 3, 4 |
| 7 | HOW_IT_WORKS, DELIVERY_AND_PRIVACY, SECURITY_MODEL sections, CHANGELOG | 2-6 |
