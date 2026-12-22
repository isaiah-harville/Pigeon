# 0020. Pigeon delivers only over relays

- Status: Accepted
- Date: 2026-12-22

## Context

The iOS app delivered 1:1 messages over three links: a Bluetooth LE mesh, local
Wi-Fi through MultipeerConnectivity, and relays. Each chat had a switch, and a
chat set to Local never used a relay. Groups, attachments, invite links, the
terminal client, and the SDK used relays only.

The app keeps its own Swift delivery code because the shared client library,
`pigeon-client`, has no nearby links. Moving the app onto the SDK, so that
delivery exists once, means the SDK gains those links or the app loses them.

Nearby delivery was a second path through all the code that decides whether a
message was sent, stored, or lost. Its status was a guess: the app marked a
message as sent when it broadcast it, whether or not anyone was in range.

## Decision

The product drops nearby delivery. Every message goes over relays.

- The CoreBluetooth and MultipeerConnectivity transports, the per-chat switch,
  and the flooding, fragmentation, and duplicate suppression in `pigeon-mesh` are
  removed. The app no longer asks for Bluetooth.
- `MeshPacket` and `SessionEnvelope` stay, byte for byte, because every 1:1 relay
  item is wrapped in them. A packet's TTL is always 1: versions up to 2.4 forward
  a packet with a higher one to nearby phones.
- Moving an identity to a new phone keeps its own MultipeerConnectivity link. It
  carries no messages.
- `mesh_enabled` stays in the group policy. The policy is authenticated, and
  released apps read it. Clients keep the value a group has and apply a change
  made by an older app, but cannot make one. New groups set it to false.
- A chat set to Local moves to relays at the first unlock after the update. The
  chat shows a notice, and the contact's app is told to use relays too, because an
  older app would otherwise keep sending nearby. The core ignores the
  `local_only` mark on items it had queued, so they go to the contact's relays.

## Consequences

- Pigeon does not work without the internet, or a network that reaches a relay.
- Relays see metadata for chats that used to avoid them: the recipient's mailbox,
  sizes, and timing. People who chose Local for that reason get no choice, only
  the notice.
- Someone with every relay off receives nothing. The app does not turn a relay
  on for them. It says so above the chat list and in each chat.
- A contact whose card lists no relay cannot be reached until they share a new
  one. Messages wait in the core, and the chat says why.
- An app on 2.4 or older that sets a chat to Local again sends messages that an
  updated app never receives. The older app shows them as not delivered.
