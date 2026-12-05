# Pigeon Encryption Export Compliance Documentation

Effective date: June 16, 2026

Describes: Pigeon for iOS 2.0.1

## Short App Description

Pigeon is an offline-capable messaging app for iPhone. It lets users exchange
messages with verified contacts over Bluetooth and local Wi-Fi when they are
nearby, and over federated relay servers when they are out of range. The
built-in relay is on by default; users can add, remove, or disable relays. The
app is designed for private, low-infrastructure
communication: users pair by exchanging public identity information, verify
peers with safety numbers, and send end-to-end encrypted messages without
requiring a Pigeon account, phone number, or central messaging service.

## Purpose Of Encryption

Pigeon uses encryption and cryptographic authentication for:

- End-to-end message confidentiality and integrity between conversation
  participants.
- Peer identity verification and protection against impersonation.
- Forward secrecy for conversations, and post-compromise recovery for every
  conversation, 1:1 or group, as members update their keys.
- Encrypted local storage of contacts and conversation state on the device.
- Authentication to relay mailboxes without revealing private keys.

Pigeon does not use encryption for digital rights management, payment
processing, VPN/tunneling, cryptocurrency, or general-purpose file encryption.

## Encryption Declaration

The app deliberately does not set `ITSAppUsesNonExemptEncryption`, neither in
its `Info.plist` nor in its build settings, so it asserts no exemption. Before
each App Store or TestFlight submission, a maintainer completes App Store
Connect's encryption questionnaire for that build and its distribution regions
and attaches any documentation Apple requests. See
[Releases and versions](../RELEASING.md).

## Algorithms And Standards

Pigeon uses standard, publicly known cryptographic algorithms. It does not
contain proprietary encryption algorithms.

Algorithms the iOS app uses:

- ML-KEM-768 (NIST FIPS 203) key encapsulation: inside MLS for group and 1:1
  chat key establishment, for one-shot encryption to group invite inboxes
  (HPKE), and for the phone-to-phone identity move.
- ML-DSA-65 (NIST FIPS 204) signatures: the long-term device identity, MLS
  leaf and message signatures, relay mailbox authentication, and group relay
  capabilities.
- MLS 1.0 (IETF RFC 9420) on ciphersuite `0x0051`,
  `MLS_192_MLKEM768_AES256GCM_SHA384_MLDSA65`, from the IETF draft
  `draft-ietf-mls-pq-ciphersuites`. Every chat, 1:1 or group, is an MLS group.
- HPKE (IETF RFC 9180), base mode with ML-KEM-768, HKDF-SHA384, and
  AES-256-GCM, inside MLS and for group invite inboxes.
- AES-256-GCM authenticated encryption: MLS messages, local encrypted storage,
  and identity-move frames.
- HKDF (IETF RFC 5869) with SHA-384 for the MLS key schedule and with SHA-256
  for the identity move.
- HMAC-SHA256 (IETF RFC 2104) for the 12-digit code the two phones show
  during an identity move.
- SHA-256, SHA-384, and SHA-512 hashing: SHA-256 for mailbox addresses and
  integrity digests, SHA-384 for member ids, and SHA-512 for safety numbers.
  SHA-3 and SHAKE run inside ML-KEM and ML-DSA.

Pigeon uses no classical public-key algorithm for message content, identity,
or key establishment. Three parts of the app's network traffic use classical
or hybrid components that Pigeon does not control:

- TLS to relays runs on Apple's system TLS stack (`URLSession`). It negotiates
  the hybrid `X25519MLKEM768` group when the relay's TLS front end offers it,
  and otherwise falls back to a classical group.
- Local Wi-Fi links use Apple's MultipeerConnectivity with session encryption
  required. Apple's framework chooses those algorithms.
- Push notifications go through Apple's APNs. The relay operator, not the app,
  signs APNs provider tokens (ES256).

These algorithms are standard algorithms accepted by international standards
communities or widely specified public cryptographic protocols. Pigeon does not
implement custom cryptographic primitives.

## Apple APIs And App Code

The messaging protocol (MLS) is provided by the OpenMLS Rust crates with the
RustCrypto provider (`openmls_rust_crypto`, `ml-kem`, `ml-dsa`, `aes-gcm`,
`sha2`, `hkdf`), linked into the app through the `pigeon-core` / `PigeonFFI`
XCFramework. The app itself uses Apple's CryptoKit for the remaining
operations: `MLDSA65` signatures with the identity keys, `MLKEM768` for the
identity move, SHA-2 hashing, HKDF, HMAC, and AES-GCM for at-rest storage and
move frames.

The app code composes these into:

- The identity binding: each MLS leaf carries the member's ML-DSA-65 root key
  and the root's signature over the leaf key, and a contact is named by the
  SHA-384 hash of that root key. Verifying a peer's safety number, which is
  derived from those hashes, authenticates the chat.
- A small encrypted-storage wrapper (`SecretBox`) using AES-256-GCM.

Neither the app nor `pigeon-core` implements low-level cryptographic math such as
lattice or curve operations, block ciphers, hash compression functions, or
polynomial authentication; that math comes from CryptoKit and the RustCrypto
crates.

## Key Management

Each device generates long-term identity key material locally. Private identity
material is stored on the device in the Apple Keychain. Private keys are not
uploaded to Pigeon infrastructure.

Conversation keys are established with ML-KEM-768 inside MLS and advanced by
the MLS key schedule. Message keys are used once and then deleted.

Relay servers do not receive private keys and are designed to handle only
opaque ciphertext plus routing metadata.

## Network And Relay Behavior

Pigeon can operate without Pigeon-operated servers when peers communicate over
Bluetooth or local Wi-Fi. The built-in relay is on by default, and users can
disable every relay. Relays store and forward end-to-end encrypted ciphertext addressed by a
mailbox address: the SHA-256 hash of a domain string and the recipient's
ML-DSA-65 public key. Relays may see network metadata such as IP addresses,
timing, mailbox addresses, and ciphertext sizes, but they are not designed to
decrypt message contents.

## Items To Confirm Before Filing

These points are uncertain or need a person to decide. They are listed here
rather than guessed.

- **Classical code compiled in but unused.** The OpenMLS RustCrypto provider
  compiles every MLS ciphersuite, so the app binary contains X25519, Ed25519,
  P-256, P-384, and ChaCha20-Poly1305 code from `openmls_rust_crypto` and
  `hpke-rs-rust-crypto`. Pigeon refuses every suite except `0x0051` and never
  calls that code. Confirm whether the filing must list algorithms the binary
  contains or only those it uses.
- **Draft standard.** Suite `0x0051` comes from an IETF draft, not a published
  RFC. ML-KEM-768 and ML-DSA-65 themselves are published NIST standards.
  Confirm that a draft-specified combination of published algorithms still
  counts as standard cryptography for the exemption.
- **System TLS key exchange.** Which TLS groups `URLSession` negotiates is up to
  iOS and the relay's TLS proxy, not Pigeon.
- **The export classification.** Whether the app qualifies for an exemption is
  a legal judgment for the Pigeon maintainers, made in App Store Connect's
  questionnaire for each submission. This document describes the
  cryptography; it does not make that judgment.

## Export-Relevant Summary

- Encryption is a primary feature of the app.
- Encryption is used for secure messaging, authentication, and local data
  protection.
- The app uses standard public algorithms.
- The app does not contain proprietary encryption algorithms.
- The app does not provide a general-purpose encryption toolkit to users.
- The app does not expose private cryptographic keys to Pigeon servers.
- The app is a consumer messaging application, not a military, intelligence, or
  government-only product.

## Related Internal Documentation

Additional implementation detail is available in:

- `docs/SECURITY_MODEL.md`
- `docs/adr/0002-post-quantum-only-asymmetric-cryptography.md`
- `pigeon-core/src/identity/mls.rs` (ciphersuite and MLS identity)
- `pigeon-core/src/identity/signing.rs` (ML-DSA-65 keys and signatures)
- `pigeon-core/src/identity/group/hpke.rs` (invite inbox HPKE)
- `Pigeon/Pigeon/Core/Identity/IdentityMoveChannel.swift` (ML-KEM-768 identity move)
- `Pigeon/Pigeon/Core/Storage/SecretBox.swift` (at-rest AES-GCM)
