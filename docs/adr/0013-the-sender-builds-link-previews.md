# 0013. The sender builds link previews

- Status: Accepted
- Date: 2026-12-05

## Context

People expect a link in a chat to show a card with the page's title, site,
and description. Something has to fetch the page to build it. If the
receiver fetches, the site learns who got the link and when, and a sender
can learn a recipient's IP address by sending a link to a server they run.
That holds even when the receiver never taps the link, so it defeats the
point of an end-to-end encrypted messenger that also works over a relay and
nearby links.

The relay must stay zero-knowledge (`AGENTS.md`), so it cannot fetch on
anyone's behalf either.

## Decision

The sender's app builds the preview and sends it inside the end-to-end
encrypted message, as a `LinkPreview` (`pigeon-core/proto/pigeon/wire/v1/link_preview.proto`):
URL, title, site name, description, and an optional image: the index of
an image attachment in the same message
([ADR 0011](0011-attachments-are-encrypted-blobs-on-the-recipients-relay.md)).
1:1 texts carry it in `DirectMessage.link_preview`, group texts in
`GroupText.link_preview`, and the core hands it to the host in the same
events that carry the text. The receiver shows the preview as sent and never
fetches the link, in the app, in `pigeon-core`, or in `pigeon-client`.

The core accepts a preview only if its URL is an http or https link that the
message text shows, with or without the scheme, and every field is within
its byte bound (URL 2 KiB, title and site name 512 bytes, description
1 KiB). A preview that fails either check is refused on send and on receipt,
like an over-long text, as is an image index that names no attachment of the
message or one whose media type is not `image/*`. Because the image is an
attachment, it is encrypted, bounded, and decoded like any other.

The sender can turn previews off for every message and remove one before
sending. The app's fetch is bounded in time, bytes, and redirects, and sends
no cookies.

## Alternatives considered

- **Receiver fetches**: leaks the receiver's IP address and read time to the
  site and to a sender who controls it.
- **Relay or a proxy fetches**: the relay would see every link, which breaks
  its zero-knowledge role, and a new proxy service needs a product decision.
- **No previews**: links still work, but chats look worse than people expect
  and shared links lose their context.
- **Preview image inline in the message**: an image in the text message would
  bypass the attachment path's size, encryption, and bounded decoding. A
  reference to an attachment reuses all of it.

## Consequences

- A preview shows what the sender's app saw. The sender can write anything in
  the title and description, so the card always shows the link's real host,
  with a lookalike or punycode host shown plainly.
- The sender's IP address reaches the site once, when they choose to send a
  preview. Turning previews off removes that.
- An older receiver ignores the field and shows the text alone.
- `pigeon-client` reports received previews in its `Message` and
  `GroupMessage` events. It has no API to send one yet.
