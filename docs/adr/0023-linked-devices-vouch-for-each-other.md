# 0023. Linked devices vouch for each other

- Status: Accepted
- Date: 2026-12-23

## Context

[ADR 0018](0018-one-person-uses-several-devices-each-with-its-own-identity.md) lets a
host's directory list one person's devices. An app with no accounts, such as the Pigeon
app, has no directory. Its users still want a phone and a tablet to be one person.

Something the user holds must then say which devices are theirs. Shipped systems use a
key on the primary phone (WhatsApp, Signal), one key that every device shares (iMessage,
Matrix), or each device's own key (Keybase).

## Decision

**Each device signs with its own root key.** A device of the person signs a link for the
new device, and the new device signs its consent. No key belongs to the person, and no
private key moves. Any current device can link or remove any other.

**The first device's member id names the person**, under a directory name that no host can
pin. A linked person and a directory account can never be the same person, and neither
replaces the other.

**Devices send all links and removals they know of, inside MLS.** The receiver merges
them. Nothing signs the whole, and there is no version. A removal is permanent for that
key and says which of the removed device's links still stand, so a link that a stolen
phone signs later counts for nothing. Of two such lists, only what both keep counts.

**The device the user already has decides.** One of the two shows a QR code and the
other scans it. The user types a code from the one that scanned on the other, then confirms
on the device they have.

**A new device is unverified.** The person then stops being verified in person until each
device is.

## Consequences

- Losing any one device, the first included, takes no control away, because another device
  can remove it.
- A thief with an unlocked device can link devices and remove the user's. With each contact,
  whoever is heard first wins. No rule can settle that without a party that orders
  events, and an age rule would let a stolen first phone win always. The contact can
  delete the person and scan the real device again.
- A removed device stays in a version 4 group that it owns, and in one where no admin
  acts. Linked people get version 4 groups only, where each device is a plain member.
- A user who loses every device starts with a new identity.
- Released clients see each device as a separate contact and keep working. They never
  learn of a removal.

[Link devices without a directory](../design/linked-devices.md) has the shapes, the steps,
and the sources.
