# Pigeon encryption export compliance

Effective date: June 16, 2026

Describes: Pigeon for iOS 2.0.1

## App description

Pigeon is a messaging app for iPhone that can work without an internet
connection. Users exchange messages with verified contacts over Bluetooth and
local Wi-Fi when they are nearby, and over federated relay servers when they
are out of range. The built-in relay is on by default, and users can add,
remove, or disable relays. The app is built for private communication that
needs little infrastructure. Users pair by exchanging public identity
information, verify each other with safety numbers, and send end-to-end
encrypted messages. They need no Pigeon account, no phone number, and no
central messaging service.

## Purpose of encryption

Pigeon uses encryption and cryptographic authentication for these purposes:

- End-to-end confidentiality and integrity of messages between the people in
  a conversation.
- Verification of peer identities, and protection against impersonation.
- Forward secrecy for every conversation. A group conversation recovers after a
  compromise as members update their keys. A 1:1 conversation recovers only
  when it is replaced.
- Encrypted local storage of contacts and conversation state on the device.
- Authentication to relay mailboxes without revealing private keys.

Pigeon does not use encryption for digital rights management, payment
processing, VPNs or tunneling, cryptocurrency, or general-purpose file
encryption.

## Encryption declaration

The app deliberately does not set `ITSAppUsesNonExemptEncryption`, in its
`Info.plist` or in its build settings, so it claims no exemption. Before each
App Store or TestFlight submission, a maintainer completes App Store Connect's
encryption questionnaire for that build and its distribution regions. The
maintainer attaches any documentation that Apple requests. See
[Releases and versions](../RELEASING.md).

## Algorithms and standards

Pigeon uses standard, publicly known cryptographic algorithms. It contains no
proprietary encryption algorithm.

The iOS app uses these algorithms:

- ML-KEM-768 (NIST FIPS 203) key encapsulation. MLS uses it to establish keys
  for group and 1:1 chats. Pigeon also uses it, through HPKE, to encrypt one
  message to a group invite inbox, and for the identity move from one phone to
  another.
- ML-DSA-65 (NIST FIPS 204) signatures. They sign with the long-term device
  identity, sign MLS leaves and messages, authenticate relay mailboxes, and
  authenticate group relay capabilities.
- MLS 1.0 (IETF RFC 9420) on ciphersuite `0x0051`,
  `MLS_192_MLKEM768_AES256GCM_SHA384_MLDSA65`, from the IETF draft
  `draft-ietf-mls-pq-ciphersuites`. Every chat, 1:1 or group, is an MLS group.
- HPKE (IETF RFC 9180) in base mode, with ML-KEM-768, HKDF-SHA384, and
  AES-256-GCM. MLS uses it, and so does encryption to group invite inboxes.
- AES-256-GCM authenticated encryption, for MLS messages, local encrypted
  storage, and identity-move frames.
- HKDF (IETF RFC 5869), with SHA-384 for the MLS key schedule and with SHA-256
  for the identity move.
- HMAC-SHA256 (IETF RFC 2104), for the 12-digit code that the two phones show
  during an identity move.
- SHA-256 for mailbox addresses and integrity digests, SHA-384 for member ids,
  and SHA-512 for safety numbers. SHA-3 and SHAKE run inside ML-KEM and
  ML-DSA.

Pigeon uses no classical public-key algorithm for message content, identity,
or key establishment. Three parts of the app's network traffic use classical
or hybrid components that Pigeon does not control:

- TLS to relays runs on Apple's system TLS stack (`URLSession`). It negotiates
  the hybrid `X25519MLKEM768` group when the relay's TLS front end offers it.
  Otherwise it falls back to a classical group.
- Local Wi-Fi links use Apple's MultipeerConnectivity, with session encryption
  required. Apple's framework chooses those algorithms.
- Push notifications go through Apple's APNs. The relay operator, not the app,
  signs the APNs provider tokens (ES256).

International standards bodies accept these algorithms, or public protocol
specifications define them. Pigeon implements no custom cryptographic
primitive.

## Apple APIs and app code

The OpenMLS Rust crates provide the messaging protocol (MLS), with the
RustCrypto provider (`openmls_rust_crypto`, `ml-kem`, `ml-dsa`, `aes-gcm`,
`sha2`, and `hkdf`). They are linked into the app through `pigeon-core` and the
`PigeonFFI` XCFramework. The app uses Apple's CryptoKit for the other
operations:

- `MLDSA65` signatures with the identity keys.
- `MLKEM768` for the identity move.
- SHA-2 hashing, HKDF, and HMAC.
- AES-GCM for storage at rest and for identity-move frames.

The app code builds two things from these:

- The identity binding. Each MLS leaf carries the member's ML-DSA-65 root key
  and the root key's signature over the leaf key. A contact is named by the
  SHA-384 hash of that root key. The safety number comes from those hashes,
  so verifying it authenticates the chat.
- `SecretBox`, a small wrapper for encrypted storage with AES-256-GCM.

Neither the app nor `pigeon-core` implements low-level cryptographic math, such
as lattice or curve operations, block ciphers, hash compression functions, or
polynomial authentication. That math comes from CryptoKit and the RustCrypto
crates.

## Key management

Each device generates its long-term identity keys locally. The private
identity keys stay on the device, in the Apple Keychain. No private key is
uploaded to Pigeon infrastructure.

MLS establishes conversation keys with ML-KEM-768 and advances them with its
key schedule. Each message key is used once and then deleted.

Relay servers receive no private keys. They are designed to handle only opaque
ciphertext and routing metadata.

## Network and relay behavior

Pigeon works with no Pigeon-operated server when peers talk over Bluetooth or
local Wi-Fi. The built-in relay is on by default, and users can disable every
relay. A relay stores and forwards end-to-end encrypted ciphertext for a
mailbox address. The mailbox address is the SHA-256 hash of a domain string
and the recipient's ML-DSA-65 public key. A relay can see network metadata,
such as IP addresses, timing, mailbox addresses, and ciphertext sizes. It is
not designed to decrypt message contents.

## Items to confirm before filing

A person must decide these points. They are listed here instead of guessed.

- **Classical code compiled in but not used.** The OpenMLS RustCrypto provider
  compiles every MLS ciphersuite. So the app binary contains X25519, Ed25519,
  P-256, P-384, and ChaCha20-Poly1305 code from `openmls_rust_crypto` and
  `hpke-rs-rust-crypto`. Pigeon refuses every suite except `0x0051` and never
  calls that code. Confirm whether the filing must list the algorithms that
  the binary contains, or only the ones it uses.
- **Draft standard.** Suite `0x0051` comes from an IETF draft, not a published
  RFC. ML-KEM-768 and ML-DSA-65 are published NIST standards. Confirm that a
  combination of published algorithms, specified in a draft, still counts as
  standard cryptography for the exemption.
- **System TLS key exchange.** iOS and the relay's TLS proxy decide which TLS
  groups `URLSession` negotiates. Pigeon does not.
- **The export classification.** Whether the app qualifies for an exemption is
  a legal judgment for the Pigeon maintainers. They make it in App Store
  Connect's questionnaire for each submission. This document describes the
  cryptography. It does not make that judgment.

## Summary for export review

- Encryption is a primary feature of the app.
- The app uses encryption for secure messaging, authentication, and the
  protection of local data.
- The app uses standard public algorithms.
- The app contains no proprietary encryption algorithm.
- The app gives users no general-purpose encryption toolkit.
- The app does not expose private keys to Pigeon servers.
- The app is a consumer messaging app. It is not a military, intelligence, or
  government-only product.

## Related internal documentation

These files have more implementation detail:

- `docs/SECURITY_MODEL.md`
- `docs/adr/0002-post-quantum-only-asymmetric-cryptography.md`
- `pigeon-core/src/identity/mls.rs`, the ciphersuite and the MLS identity.
- `pigeon-core/src/identity/signing.rs`, the ML-DSA-65 keys and signatures.
- `pigeon-core/src/identity/group/hpke.rs`, the HPKE for invite inboxes.
- `Pigeon/Pigeon/Core/Identity/IdentityMoveChannel.swift`, the ML-KEM-768
  identity move.
- `Pigeon/Pigeon/Core/Storage/SecretBox.swift`, the AES-GCM for storage at
  rest.
