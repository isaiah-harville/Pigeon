// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

#[derive(Debug)]
pub enum VaultError {
    Io(std::io::Error),
    /// The passphrase or key did not open the vault, or a sealed file was
    /// tampered with.
    Unseal,
    Corrupt(&'static str),
    AlreadyExists,
    NotInitialized,
    /// A format 1 vault, from before post-quantum identities. Its Ed25519
    /// seed is never reused as an ML-DSA seed.
    ClassicalIdentity,
    /// Another Pigeon process holds the vault. Two writers would fork the
    /// ratchet state, so this is a hard stop rather than a wait.
    Busy,
    Kdf,
    /// The vault is sealed under a passphrase and a host key was given, or
    /// the other way round.
    WrongKeySource,
    /// An import into this vault did not finish, so only finishing it may
    /// open the vault.
    ImportUnfinished,
    /// The vault was made with a host's key store and none was given.
    NeedsHostIdentity,
    /// The vault holds its own identity keys and a host's key store was given.
    HoldsIdentity,
    /// The host's key store holds other keys than the ones the vault was
    /// made with.
    IdentityMismatch,
    /// The host's key store cannot be read now, as on a locked device.
    KeysUnavailable,
}

impl std::fmt::Display for VaultError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(f, "storage error: {error}"),
            Self::Unseal => f.write_str("wrong passphrase or key, or tampered vault"),
            Self::Corrupt(what) => write!(f, "vault file is corrupt: {what}"),
            Self::AlreadyExists => f.write_str("a Pigeon identity already exists here"),
            Self::NotInitialized => f.write_str("no Pigeon identity here; run `pigeon init` first"),
            Self::ClassicalIdentity => f.write_str(
                "this vault holds a classical (pre-post-quantum) identity that Pigeon no longer opens; run `pigeon --home <new directory> init`, share your new card, and re-add your contacts",
            ),
            Self::Busy => f.write_str("another Pigeon process is using this vault"),
            Self::Kdf => f.write_str("vault key derivation failed"),
            Self::WrongKeySource => f.write_str(
                "this vault is sealed the other way; open a passphrase vault with its passphrase and a host-key vault with its key",
            ),
            Self::ImportUnfinished => f.write_str(
                "an import into this vault did not finish; run the import again to finish it",
            ),
            Self::NeedsHostIdentity => f.write_str(
                "this vault's identity keys are in the host's key store; open it with that key store",
            ),
            Self::HoldsIdentity => f.write_str(
                "this vault holds its own identity keys; open it without a key store",
            ),
            Self::IdentityMismatch => f.write_str(
                "the host's key store holds another identity than the one this state belongs to",
            ),
            Self::KeysUnavailable => f.write_str(
                "the host's key store cannot be read now; unlock the device and try again",
            ),
        }
    }
}

impl std::error::Error for VaultError {}

impl From<std::io::Error> for VaultError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}
