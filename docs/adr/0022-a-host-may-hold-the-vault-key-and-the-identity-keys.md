# 0022. A host may hold the vault key and the identity keys

- Status: Accepted
- Date: 2026-12-22

## Context

`pigeon-client` seals everything, the root seed included, in a vault under a
passphrase. That fits a terminal, a server, and an app that keeps a random
passphrase in the Keychain. It does not fit the Pigeon app, which has to move
onto the SDK. The app keeps

- its storage key behind Face ID or the passcode, readable only while the phone
  is unlocked;
- its root key in the Keychain, readable after the first unlock since boot, so a
  locked phone can sign in to its mailbox
  ([ADR 0010](0010-receiving-while-locked-is-always-on.md));
- its MLS, group capability, and group recovery keys in the Keychain, readable
  only while the phone is unlocked. CryptoKit signs with them, and no private key
  crosses into Rust.

Putting those keys in a passphrase vault would weaken all three. And the app's
existing users hold MLS state that must move without ever running twice: two
copies of one state encrypt different messages under the same keys.

## Decision

**The vault key.** A vault is sealed under a passphrase or under a 32-byte random
key the host supplies. `vault.json` names which. From a host key, the sealing key
is HKDF-SHA256 with the vault's random salt and the info string
`pigeon-client.vault.host-key.v1`, so it is never the same key the host uses for
its own files. The host key needs no Argon2id, because it is random. Passphrase
vaults keep their format.

**The identity keys.** The host may pass a signer, the same `PlatformIdentity`
the app's core client takes: `ensurePublicKey(purpose)` and `sign(purpose,
message)`. The keys, and the rules for when each is readable, stay with the
host. The vault keeps only the root and MLS public keys, sealed, and opens with a
signer that holds those keys and no other. The two choices are independent. The
Swift SDK ships one implementation of each, `KeychainVaultKey` and
`KeychainIdentity`, with the app's item names and accessibility classes.

**When a key is out of reach.** Every call that needs it fails with
`KeysUnavailable`. The core commits a command whole or not at all, so nothing is
used up, and an envelope is neither consumed nor acked.

| Case | What happens |
| --- | --- |
| The screen locks while the client runs | The vault key and the keys already read stay in memory, as in the app. `HostKeyedVault` reads the MLS and group keys when it opens the client. Files stay at `completeUntilFirstUserAuthentication`. |
| Cold launch while locked | `KeychainVaultKey.load` throws `.locked`. The app calls `BackgroundDelivery.drain`, which needs the root key only, and never opens the vault. |
| A key goes out of reach part way | A refused envelope stays on the relay or in the spool. An event stays pending until its receipt can be signed. A contact or relay change that was half made is recorded, and `keysAvailable` or the next open finishes it. |
| Clean Slate | `eraseMessagingStorage` deletes the header first. Without its salt the files cannot be opened, even with the old key. Then the app deletes its keys. Every step can be run again. |
| A passcode is set later | The next `KeychainVaultKey.load` moves the same key behind the owner's presence. One readable copy exists at every step. The vault does not change. |

`BackgroundDelivery` reads the identity's own root item, so an app that holds its
keys has no second copy of the root key.

**Import.** `importApp` takes the app's signer, its checkpoint store, and its
lists, and:

1. refuses if the directory holds a vault;
2. stages a vault that `open` and `create` refuse;
3. fills it, checks that the signer made the leaf in every chat and group, and
   registers or blocks whoever the core missed;
4. replaces the app's checkpoint with a **retired** one, through the store's own
   compare-and-swap on the generation;
5. removes the staging mark.

Step 4 decides everything. Before it, the app's state is whole, and nothing made
from the staged copy has left the device. After it, the retired checkpoint has a
version no core accepts, so every released build refuses to load it instead of
starting over. An old client still in memory cannot save, and the core releases no
ciphertext it could not save. If the old client commits first, the swap fails and
the import stops with the app untouched. The retired checkpoint names its import,
so running the import again after a crash finishes the vault that belongs to it,
and any other vault is refused.

Message history does not move. It belongs to the app
([ADR 0006](0006-a-headless-client-crate-owns-delivery-hosts-own-history.md)).

## What an attacker gains

- **Nothing in a new device state.** No key is readable while locked that was not
  before, and none syncs.
- **The host key in process memory.** While the client is open, the derived vault
  key is in memory, as the app's storage key is today.
- **A signer that lies.** A host's signer could return bad signatures. It is the
  host's own code, and it already owns the identity.
- **A disk image from before the import** still holds the app's old sealed state.
  Someone who also has the storage key could already read it. A restored copy
  could run the old state again, as it could before this change. The SDK's
  directory is excluded from backups.

## Alternatives considered

- **The host stores seeds and the SDK signs.** One less callback per signature.
  But the seeds would enter Rust memory, where the app never puts them, and the SDK
  would have to know each platform's accessibility rules.
- **Pass the random key as a passphrase.** No format change, but every open would
  spend 64 MiB and about 100 ms on Argon2id for nothing, and the host's key would
  become a string.
- **The host supplies the whole sealed store.** ADR 0006 allowed for it. Then each
  host would have to get atomic replacement, labels, and locking right, and the
  import could not control its last step.
- **Encrypt the seeds in the vault, and the vault under the host key only.** Simple,
  and offered for hosts that want it. For the app it would put the root key behind
  Face ID, and locked delivery would need a second copy of it.
- **Delete the old checkpoint instead of retiring it.** The app reads a missing
  checkpoint as data loss in one place and as a first launch in another, and a
  delete is not a compare-and-swap, so a running old client could write it back.
- **A marker file that tells the old code to stop.** Released builds do not look
  for one.

## Consequences

- The app can move onto the SDK with its Keychain items, their classes, and its
  storage key as they are. [The app on the SDK](../design/app-on-sdk.md) lists what
  the SDK still lacks and how the move splits.
- Importing is one way. An older build of the app then refuses to unlock.
- A host's signer is called while the client is busy, from the client's threads. It
  must not call the client.
- An event the app had not absorbed comes from the SDK, except the echo of the
  user's own group message, which the SDK settles silently. The app must absorb
  its pending events before it imports.
