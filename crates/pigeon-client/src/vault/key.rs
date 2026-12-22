// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Where a vault's sealing key comes from: a passphrase stretched with
//! Argon2id, or a random 32-byte key the host keeps in its platform key store.

use argon2::{Algorithm, Argon2, Params, Version};
use hkdf::Hkdf;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use zeroize::Zeroizing;

use super::VaultError;

pub const KEY_LEN: usize = 32;
const SALT_LEN: usize = 16;
/// Format 2 holds ML-DSA-65 identity seeds and MLS chat state. Format 1 held
/// Ed25519 and Olm state and is refused, never migrated.
const VAULT_VERSION: u32 = 2;
const CLASSICAL_VAULT_VERSION: u32 = 1;
/// Separates the sealing key from anything else the host does with its key.
const HOST_KEY_INFO: &[u8] = b"pigeon-client.vault.host-key.v1";

/// What opens a vault.
#[derive(Clone, Copy)]
pub(super) enum Secret<'a> {
    Passphrase(&'a str),
    HostKey(&'a [u8; KEY_LEN]),
}

/// KDF cost. Interactive-grade Argon2id (64 MiB, 3 passes) by default; tests
/// use a cheap profile so the suite stays fast.
#[derive(Clone, Copy, Debug)]
pub struct KdfCost {
    pub m_cost_kib: u32,
    pub t_cost: u32,
    pub p_cost: u32,
}

impl Default for KdfCost {
    fn default() -> Self {
        Self {
            m_cost_kib: 64 * 1024,
            t_cost: 3,
            p_cost: 1,
        }
    }
}

/// `vault.json`: how to derive the sealing key. Nothing in it is secret.
#[derive(Serialize, Deserialize)]
pub(super) struct Header {
    version: u32,
    #[serde(flatten)]
    kdf: Kdf,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kdf")]
enum Kdf {
    #[serde(rename = "argon2id")]
    Passphrase {
        m_cost_kib: u32,
        t_cost: u32,
        p_cost: u32,
        salt: String,
    },
    /// HKDF-SHA256 over a uniformly random host key, so it needs no
    /// stretching. The salt makes each vault's sealing key its own, and
    /// erasing the header makes the sealed files unreadable even to someone
    /// who has the host key.
    #[serde(rename = "host-key-hkdf-sha256")]
    HostKey { salt: String },
}

impl Header {
    /// A header with a fresh salt. `cost` applies to a passphrase only.
    pub(super) fn fresh(secret: Secret, cost: KdfCost) -> Result<Self, VaultError> {
        let mut salt = [0u8; SALT_LEN];
        getrandom::getrandom(&mut salt).map_err(|_| VaultError::Kdf)?;
        let salt = hex::encode(salt);
        Ok(Self {
            version: VAULT_VERSION,
            kdf: match secret {
                Secret::Passphrase(_) => Kdf::Passphrase {
                    m_cost_kib: cost.m_cost_kib,
                    t_cost: cost.t_cost,
                    p_cost: cost.p_cost,
                    salt,
                },
                Secret::HostKey(_) => Kdf::HostKey { salt },
            },
        })
    }

    pub(super) fn parse(bytes: &[u8]) -> Result<Self, VaultError> {
        let header: Self =
            serde_json::from_slice(bytes).map_err(|_| VaultError::Corrupt("header"))?;
        match header.version {
            VAULT_VERSION => Ok(header),
            CLASSICAL_VAULT_VERSION => Err(VaultError::ClassicalIdentity),
            _ => Err(VaultError::Corrupt("unsupported vault version")),
        }
    }

    pub(super) fn encode(&self) -> Result<Vec<u8>, VaultError> {
        serde_json::to_vec_pretty(self).map_err(|_| VaultError::Corrupt("header"))
    }

    pub(super) fn derive(&self, secret: Secret) -> Result<Zeroizing<[u8; KEY_LEN]>, VaultError> {
        let mut key = Zeroizing::new([0u8; KEY_LEN]);
        match (&self.kdf, secret) {
            (
                Kdf::Passphrase {
                    m_cost_kib,
                    t_cost,
                    p_cost,
                    salt,
                },
                Secret::Passphrase(passphrase),
            ) => {
                let params = Params::new(*m_cost_kib, *t_cost, *p_cost, Some(KEY_LEN))
                    .map_err(|_| VaultError::Corrupt("kdf parameters"))?;
                Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
                    .hash_password_into(passphrase.as_bytes(), &decode_salt(salt)?, key.as_mut())
                    .map_err(|_| VaultError::Kdf)?;
            }
            (Kdf::HostKey { salt }, Secret::HostKey(host_key)) => {
                Hkdf::<Sha256>::new(Some(&decode_salt(salt)?), host_key)
                    .expand(HOST_KEY_INFO, key.as_mut())
                    .map_err(|_| VaultError::Kdf)?;
            }
            _ => return Err(VaultError::WrongKeySource),
        }
        Ok(key)
    }
}

fn decode_salt(salt: &str) -> Result<[u8; SALT_LEN], VaultError> {
    hex::decode(salt)
        .ok()
        .and_then(|salt| salt.try_into().ok())
        .ok_or(VaultError::Corrupt("salt"))
}
