# 0010. Receiving while locked is always on

- Status: Accepted
- Date: 2026-12-05

## Context

Delivery to a locked phone is a product requirement (`AGENTS.md`, Security
Invariants). Two paths read the ML-DSA-65 root seed while the phone is locked:
a cold background relaunch, which signs the relay's mailbox challenge, and the
notification service extension, which signs it to spool ciphertext before it
acks the relay. Both need the seed's Keychain item readable while locked.

Through 2.0.0 the app had a "Receive while locked" toggle in Advanced settings,
on by default. Turning it off rewrote the root seed from
`kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly` to
`kSecAttrAccessibleWhenUnlockedThisDeviceOnly` and told the extension not to
drain. A user who turned it off broke both locked paths: the cold relaunch
waited for unlock, the extension left every envelope on the relay, and an
envelope the user did not collect before the relay's TTL was lost. The toggle
let one tap disable a requirement, for a trade-off most users cannot weigh.

Both classes are `ThisDeviceOnly`: the item never syncs to iCloud, is not in
backups, and never restores onto another device. The only difference is when
iOS holds the key that unwraps it.

## Decision

Receiving while locked is always on. The root seed is always stored
`afterFirstUnlock` (`IdentityManager.rootAccessibility`), and the extension
spools whenever it has a mailbox and relays. The toggle, its
`pigeon.background.delivery` default, and the extension's
`pigeon.spool.enabled` flag are removed. On the first launch with protected
data available, `LockedDeliveryMigration` rewrites the root seed to
`afterFirstUnlock` if either flag is still stored, then removes both flags. A
failed rewrite records a release-visible diagnostic and keeps the flags, so the
next unlocked launch tries again. Until it lands, a locked launch cannot read
the seed and waits for unlock, as it did with the toggle off. MLS signing,
group-capability, and recovery keys stay `whenUnlocked`.

## What an attacker gains

The attacker holds a phone that has been unlocked once since boot and is now
locked, and can run code on it or extract its Keychain (a forensic tool with a
lock-screen or kernel exploit). Compared with `whenUnlocked`, they can read the
root seed. With it they can:

- authenticate as the user's mailbox to every relay, so they can drain and ack
  pending envelopes (deleting them from the relay) and see their sender and
  recipient mailbox addresses, which the relay already sees;
- sign as the user's root identity anywhere a root signature is the proof.

They still cannot read messages. History and the core checkpoint are sealed
under the vault key, which needs Face ID or the passcode. The MLS signing and
group keys are `whenUnlocked`, so the attacker cannot decrypt group traffic or
send in an existing group. Spooled envelopes are ciphertext. A phone that has
not been unlocked since boot gives them nothing new, and a reboot (including
iOS's inactivity reboot of a long-locked phone) ends the window.

## Alternatives considered

- **Keep the toggle, on by default**: a user can still break a product
  requirement, and messages can expire on the relay without any warning.
- **Always `whenUnlocked`**: breaks the cold locked relaunch and the extension,
  so no locked delivery at all.
- **A separate relay-auth key at `afterFirstUnlock`, root at `whenUnlocked`**:
  narrows the exposure to mailbox access, but the mailbox address is the hash
  of the root public key and the relay checks a root signature. That is a wire
  and relay protocol change right after the 2.0.0 clean break; it can be its
  own decision later.
- **Secure Enclave**: the root seed must reach the Rust core, the extension,
  and a phone-to-phone move, which an Enclave key cannot (`SECURITY_MODEL.md`
  §4).

## Consequences

- One locked-delivery behavior for every user; nothing in settings can turn it
  off short of turning off connectivity.
- Every install has the root seed at `afterFirstUnlock` after its next unlocked
  launch, so the exposure above applies to every user, not only most.
- A user who wants the stricter state can reboot the phone, which returns it to
  before-first-unlock until the next unlock.
