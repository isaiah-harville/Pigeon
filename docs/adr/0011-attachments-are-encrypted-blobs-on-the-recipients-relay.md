# 0011. Attachments are encrypted blobs on the recipient's relay

- Status: Accepted
- Date: 2026-12-05

## Context

People want to send photos, videos, and files in 1:1 chats and groups (issue
#261). A chat message rides in one MLS application message, and every path
that carries one is sized for text: a mailbox entry is at most 256 KiB of
base64, a group entry 4.25 MiB, and a nearby link fragments everything over BLE.
A phone video is tens of megabytes, and a group of 128 would carry each copy
127 times if media went inline.

The relay must stay zero-knowledge (`AGENTS.md`): no plaintext, file names,
types, or sizes beyond padded ciphertext length, and nothing that links a
sender to a recipient that it cannot already link. Locked-device delivery and
the rule that the notification extension never decrypts still hold.

## Decision

Media travels out of band as encrypted **blobs**, and the chat message carries a
small **attachment pointer** inside MLS.

- **Encryption.** The sender picks a fresh random 256-bit key per attachment,
  splits the plaintext into 1 MiB chunks, pads the last chunk to a power of
  two, and seals each chunk with AES-256-GCM (nonce = chunk index, associated
  data = domain, index, and chunk count). Each sealed chunk is a blob named by
  its **locator**, `SHA-256("pigeon/attachment-blob/v1" || ciphertext)`.
- **Pointer.** `AttachmentPointer` (`pigeon-core/proto/pigeon/wire/v1/attachment.proto`)
  carries the relay URL, the locators in order, the key, the plaintext size,
  the media type, an optional file name, dimensions, duration, and a JPEG
  thumbnail of at most 16 KiB. It rides in `DirectMessage` and `GroupText`, so
  MLS encrypts and authenticates it like text, and every member who decrypts
  the message fetches the same ciphertext.
- **Where blobs live.** A 1:1 attachment goes to the recipient's first card
  relay that accepts it, scoped to the recipient's mailbox address: the sender
  stays anonymous, as it does when it publishes. A group attachment goes to
  the group relay, scoped to the group and signed by the sender's append
  capability. Readers fetch by locator alone over `/blob/ws` (blob protocol 1).
- **Retention.** A blob is deleted after each intended reader has had three
  fetches (one reader for a 1:1 blob, the uploader's count for a group) or
  after its TTL, 30 days by default, the same as a mailbox entry. Each scope
  and the relay as a whole have byte quotas.
- **Limits.** 100 MiB per attachment, 10 attachments per message, 64 KiB for
  the encoded pointers of one message.
- **Privacy defaults.** Photos are re-encoded without metadata, so EXIF and
  location are gone unless the sender turns on "Include location" for that
  message. Videos are transcoded to HEVC 1080p with metadata removed. Files go
  as they are.

The full design, including wire details and the answers to the issue's open
questions, is in [docs/design/attachments.md](../design/attachments.md).

## Alternatives considered

- **Inline media in the MLS message**: every path would need multi-megabyte
  entries, and a group would store one copy per member.
- **Blobs on the sender's relay, charged to the sender's authenticated
  mailbox**: the recipient would connect to a relay the sender chose, which
  learns the recipient's address and links it to the sender's mailbox. The
  recipient's own relay already sees the sender publish to it.
- **HTTP upload and download**: no WebSocket base64, but a second transport
  stack in every client, a second TLS configuration to keep post-quantum only,
  and per-request authentication. Binary WebSocket frames carry chunks with no
  base64 and reuse the existing sockets and TLS.
- **One key for all of a message's attachments, or a key derived from the MLS
  epoch**: a per-attachment key lets a pointer be forwarded or reused (a link
  preview image is just an attachment) without exposing anything else.
- **ChaCha20-Poly1305 or a new streaming AEAD crate**: AES-256-GCM is the MLS
  suite's own AEAD and already in the build, so no new crypto dependency.

## Consequences

- The relay learns that a scope stored N padded chunks for up to R readers,
  and when a connection fetched one. It cannot read, name, or type them.
- Anyone with a contact's card can fill that contact's blob quota on their
  relay, as they can fill a mailbox today. Quotas and the TTL bound it.
- A recipient offline for longer than the TTL gets the message and its
  thumbnail, but not the full media.
- Nearby links carry the pointer and thumbnail; the full media needs a relay.
- Hosts store received media sealed under the vault key, never in the shared
  photo library unless the person saves it.
- A pointer names the relay, and the sender writes the pointer. A reader
  therefore fetches only from relays that already know their network address:
  their own relays and their groups', current ones and ones left in the last 60
  days. That is one relay lifetime for the new card or group state to reach the
  sender, and one for the blob. `pigeon-client` refuses any other relay with
  `UnknownRelay`.
- Blob protocol 1 and relay 0.7.0 are needed to send media. A 0.6 relay refuses
  `/blob/ws`, and the sender shows the attachment as failed.
