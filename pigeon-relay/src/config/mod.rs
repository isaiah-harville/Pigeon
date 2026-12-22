// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

use crate::blob::Config as BlobConfig;
use crate::coordinator::store::Config as CoordinatorConfig;
use crate::group::store::Config as GroupConfig;
use crate::invite::Config as InviteConfig;
use crate::limits::{
    DEFAULT_INVITE_ENTRY_BYTES, MAX_GROUP_CAPABILITIES, MAX_GROUP_FRAME_BYTES, MAX_GROUP_ITEM_BYTES,
};
use crate::mailbox::store::Config as MailboxConfig;
use crate::proxy::TrustedProxies;
use crate::signing::SEED_BYTES;
use crate::welcome::Config as WelcomeConfig;

mod apns;
mod blob;
mod parse;

use self::apns::apns_config;
pub use self::apns::{ApnsAlert, ApnsConfig, ApnsKey};
use self::blob::blob_config;
use self::parse::{at_most, parse_seed, parse_u64, parse_usize};

const MIB: usize = 1024 * 1024;
const DEFAULT_TTL_SECS: u64 = 30 * 24 * 3600;
const WITHIN_ONE_ITEM: &str = "must not exceed one MLS object plus its envelope (4.25 MiB)";
const COORDINATOR_SEED_VARIABLE: &str = "PIGEON_COORDINATOR_MLDSA65_SEED_HEX";
const ED25519_COORDINATOR_SEED_VARIABLE: &str = "PIGEON_COORDINATOR_SIGNING_SEED_HEX";
const TRUSTED_PROXY_VARIABLE: &str = "PIGEON_TRUSTED_PROXY_IP";
const WITHIN_TOTAL: &str = "must not exceed its total-byte limit";

#[derive(Clone)]
pub struct RelayConfig {
    pub bind_addr: String,
    pub max_connections: usize,
    pub max_inbound_bytes: usize,
    pub max_outbound_bytes: usize,
    /// How long a connection that reads a mailbox may send nothing.
    pub mailbox_idle: Duration,
    pub trusted_proxies: TrustedProxies,
    pub mailbox: MailboxConfig,
    pub group: GroupConfig,
    pub group_admission_difficulty: u8,
    pub invite: InviteConfig,
    pub coordinator: CoordinatorConfig,
    pub welcome: WelcomeConfig,
    pub blob: BlobConfig,
    pub apns: Option<ApnsConfig>,
    pub apns_min_interval: Duration,
    pub coordinator_signing_seed: Option<[u8; SEED_BYTES]>,
    pub state_dir: PathBuf,
}

impl fmt::Debug for RelayConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RelayConfig")
            .field("bind_addr", &self.bind_addr)
            .field("max_connections", &self.max_connections)
            .field("max_inbound_bytes", &self.max_inbound_bytes)
            .field("trusted_proxies", &self.trusted_proxies)
            .field("max_inbound_bytes", &self.max_inbound_bytes)
            .field("max_outbound_bytes", &self.max_outbound_bytes)
            .field("mailbox_idle", &self.mailbox_idle)
            .field("mailbox", &self.mailbox)
            .field("group", &self.group)
            .field("invite", &self.invite)
            .field("coordinator", &self.coordinator)
            .field("welcome", &self.welcome)
            .field("blob", &self.blob)
            .field("apns_configured", &self.apns.is_some())
            .field("apns_min_interval", &self.apns_min_interval)
            .field("state_dir", &self.state_dir)
            .field(
                "coordinator_signing_seed",
                &self.coordinator_signing_seed.map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError {
    variable: &'static str,
    reason: &'static str,
}

impl ConfigError {
    #[cfg(test)]
    pub fn variable(&self) -> &'static str {
        self.variable
    }

    fn new(variable: &'static str, reason: &'static str) -> Self {
        Self { variable, reason }
    }
}

impl fmt::Display for ConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "invalid relay configuration in {}: {}",
            self.variable, self.reason
        )
    }
}

impl std::error::Error for ConfigError {}

impl RelayConfig {
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(|key| std::env::var(key).ok())
    }

    fn from_lookup(mut lookup: impl FnMut(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let bind_addr = lookup("PIGEON_RELAY_ADDR").unwrap_or_else(|| "0.0.0.0:8080".into());
        if bind_addr.trim().is_empty() {
            return Err(ConfigError::new("PIGEON_RELAY_ADDR", "must not be empty"));
        }
        let max_connections = parse_usize(&mut lookup, "PIGEON_RELAY_MAX_CONNECTIONS", 1024)?;
        let max_inbound_bytes =
            frame_budget(&mut lookup, "PIGEON_RELAY_MAX_INBOUND_BYTES", 256 * MIB)?;
        let max_outbound_bytes =
            frame_budget(&mut lookup, "PIGEON_RELAY_MAX_OUTBOUND_BYTES", 128 * MIB)?;
        let mailbox_idle = Duration::from_secs(parse_u64(
            &mut lookup,
            "PIGEON_RELAY_MAILBOX_IDLE_SECS",
            90,
        )?);
        let trusted_proxies = lookup(TRUSTED_PROXY_VARIABLE)
            .map(|list| TrustedProxies::parse(&list))
            .transpose()
            .map_err(|reason| ConfigError::new(TRUSTED_PROXY_VARIABLE, reason))?
            .unwrap_or_default();

        let mailbox_total = parse_usize(&mut lookup, "PIGEON_RELAY_MAX_TOTAL_BYTES", 512 * MIB)?;
        let mailbox = MailboxConfig {
            ttl_secs: parse_u64(&mut lookup, "PIGEON_RELAY_TTL_SECS", DEFAULT_TTL_SECS)?,
            max_queue: parse_usize(&mut lookup, "PIGEON_RELAY_MAX_QUEUE", 2_000)?,
            max_mailbox_bytes: share(&mut lookup, "PIGEON_RELAY_MAX_MAILBOX_BYTES", mailbox_total)?,
            max_mailboxes: parse_usize(&mut lookup, "PIGEON_RELAY_MAX_MAILBOXES", 20_000)?,
            max_total_bytes: mailbox_total,
        };
        let group_ttl_secs = parse_u64(&mut lookup, "PIGEON_GROUP_TTL_SECS", DEFAULT_TTL_SECS)?;
        let group_total = parse_usize(&mut lookup, "PIGEON_GROUP_MAX_TOTAL_BYTES", 512 * MIB)?;
        let group = GroupConfig {
            ttl_secs: group_ttl_secs,
            lease_secs: parse_u64(&mut lookup, "PIGEON_GROUP_LEASE_SECS", DEFAULT_TTL_SECS)?,
            max_groups: parse_usize(&mut lookup, "PIGEON_GROUP_MAX_GROUPS", 10_000)?,
            max_capabilities_per_group: parse_usize(
                &mut lookup,
                "PIGEON_GROUP_MAX_CAPABILITIES",
                128,
            )?,
            max_entry_bytes: parse_usize(
                &mut lookup,
                "PIGEON_GROUP_MAX_ENTRY_BYTES",
                MAX_GROUP_ITEM_BYTES,
            )?,
            max_entries_per_group: parse_usize(&mut lookup, "PIGEON_GROUP_MAX_ENTRIES", 10_000)?,
            max_group_bytes: share(&mut lookup, "PIGEON_GROUP_MAX_GROUP_BYTES", group_total)?,
            max_total_bytes: group_total,
            max_fetch_batch_bytes: parse_usize(
                &mut lookup,
                "PIGEON_GROUP_MAX_FETCH_BYTES",
                4 * 1024 * 1024,
            )?,
            replaced_capability_ttl_secs: parse_u64(
                &mut lookup,
                "PIGEON_GROUP_REPLACED_CAPABILITY_TTL_SECS",
                group_ttl_secs,
            )?,
        };
        let group_admission_difficulty =
            parse_u64(&mut lookup, "PIGEON_GROUP_ADMISSION_DIFFICULTY_BITS", 18)?;
        at_most(
            "PIGEON_GROUP_ADMISSION_DIFFICULTY_BITS",
            group_admission_difficulty,
            28,
            "must be at most 28",
        )?;
        let group_admission_difficulty = group_admission_difficulty as u8;
        let invite = InviteConfig {
            ttl_secs: parse_u64(&mut lookup, "PIGEON_INVITE_TTL_SECS", 7 * 24 * 3600)?,
            max_mailboxes: parse_usize(&mut lookup, "PIGEON_INVITE_MAX_MAILBOXES", 10_000)?,
            max_entries_per_mailbox: parse_usize(&mut lookup, "PIGEON_INVITE_MAX_ENTRIES", 128)?,
            max_entry_bytes: parse_usize(
                &mut lookup,
                "PIGEON_INVITE_MAX_ENTRY_BYTES",
                DEFAULT_INVITE_ENTRY_BYTES,
            )?,
            max_total_bytes: parse_usize(
                &mut lookup,
                "PIGEON_INVITE_MAX_TOTAL_BYTES",
                64 * 1024 * 1024,
            )?,
            max_deposits_per_minute: parse_usize(
                &mut lookup,
                "PIGEON_INVITE_MAX_DEPOSITS_PER_MINUTE",
                120,
            )?,
        };
        at_most(
            "PIGEON_INVITE_TTL_SECS",
            invite.ttl_secs,
            365 * 24 * 3600,
            "must be at most one year",
        )?;
        at_most(
            "PIGEON_INVITE_MAX_ENTRY_BYTES",
            invite.max_entry_bytes,
            256 * 1024,
            "must be at most 256 KiB",
        )?;
        at_most(
            "PIGEON_INVITE_MAX_ENTRY_BYTES",
            invite.max_entry_bytes,
            invite.max_total_bytes,
            WITHIN_TOTAL,
        )?;
        at_most(
            "PIGEON_INVITE_MAX_ENTRIES",
            invite.max_entries_per_mailbox,
            128,
            "must be at most 128",
        )?;
        at_most(
            "PIGEON_GROUP_MAX_CAPABILITIES",
            group.max_capabilities_per_group,
            MAX_GROUP_CAPABILITIES,
            "must be at most 128, the largest group a client creates",
        )?;
        at_most(
            "PIGEON_GROUP_MAX_ENTRY_BYTES",
            group.max_entry_bytes,
            MAX_GROUP_ITEM_BYTES,
            WITHIN_ONE_ITEM,
        )?;
        at_most(
            "PIGEON_GROUP_MAX_ENTRY_BYTES",
            group.max_entry_bytes,
            group.max_group_bytes,
            "must not exceed PIGEON_GROUP_MAX_GROUP_BYTES",
        )?;
        at_most(
            "PIGEON_GROUP_MAX_FETCH_BYTES",
            group.max_fetch_batch_bytes,
            group.max_total_bytes,
            WITHIN_TOTAL,
        )?;

        let coordinator_total =
            parse_usize(&mut lookup, "PIGEON_COORDINATOR_MAX_TOTAL_BYTES", 256 * MIB)?;
        let coordinator = CoordinatorConfig {
            max_logs: parse_usize(&mut lookup, "PIGEON_COORDINATOR_MAX_LOGS", group.max_groups)?,
            max_candidates_per_log: parse_usize(
                &mut lookup,
                "PIGEON_COORDINATOR_MAX_CANDIDATES_PER_LOG",
                10_000,
            )?,
            max_candidates_per_epoch: parse_usize(
                &mut lookup,
                "PIGEON_COORDINATOR_MAX_PER_EPOCH",
                256,
            )?,
            max_candidates_per_capability_per_epoch: parse_usize(
                &mut lookup,
                "PIGEON_COORDINATOR_MAX_PER_CAPABILITY_PER_EPOCH",
                8,
            )?,
            max_candidate_bytes: parse_usize(
                &mut lookup,
                "PIGEON_COORDINATOR_MAX_CANDIDATE_BYTES",
                MAX_GROUP_ITEM_BYTES,
            )?,
            max_log_bytes: share(
                &mut lookup,
                "PIGEON_COORDINATOR_MAX_LOG_BYTES",
                coordinator_total,
            )?,
            max_total_bytes: coordinator_total,
            max_fetch_batch_bytes: parse_usize(
                &mut lookup,
                "PIGEON_COORDINATOR_MAX_FETCH_BYTES",
                4 * 1024 * 1024,
            )?,
            ttl_secs: parse_u64(&mut lookup, "PIGEON_COORDINATOR_TTL_SECS", DEFAULT_TTL_SECS)?,
        };
        at_most(
            "PIGEON_COORDINATOR_MAX_CANDIDATE_BYTES",
            coordinator.max_candidate_bytes,
            MAX_GROUP_ITEM_BYTES,
            WITHIN_ONE_ITEM,
        )?;
        at_most(
            "PIGEON_COORDINATOR_MAX_CANDIDATE_BYTES",
            coordinator.max_candidate_bytes,
            coordinator.max_log_bytes,
            "must not exceed PIGEON_COORDINATOR_MAX_LOG_BYTES",
        )?;
        at_most(
            "PIGEON_COORDINATOR_MAX_FETCH_BYTES",
            coordinator.max_fetch_batch_bytes,
            coordinator.max_total_bytes,
            WITHIN_TOTAL,
        )?;
        at_most(
            "PIGEON_COORDINATOR_MAX_PER_CAPABILITY_PER_EPOCH",
            coordinator.max_candidates_per_capability_per_epoch,
            coordinator.max_candidates_per_epoch,
            WITHIN_TOTAL,
        )?;

        let welcome = WelcomeConfig {
            ttl_secs: parse_u64(&mut lookup, "PIGEON_WELCOME_DROP_TTL_SECS", 7 * 24 * 3600)?,
            max_welcome_bytes: parse_usize(
                &mut lookup,
                "PIGEON_WELCOME_DROP_MAX_BYTES",
                MAX_GROUP_ITEM_BYTES,
            )?,
            max_per_group: parse_usize(&mut lookup, "PIGEON_WELCOME_DROP_MAX_PER_GROUP", 32)?,
            max_group_bytes: parse_usize(
                &mut lookup,
                "PIGEON_WELCOME_DROP_MAX_GROUP_BYTES",
                32 * 1024 * 1024,
            )?,
            max_total_bytes: parse_usize(
                &mut lookup,
                "PIGEON_WELCOME_DROP_MAX_TOTAL_BYTES",
                1024 * 1024 * 1024,
            )?,
        };
        at_most(
            "PIGEON_WELCOME_DROP_TTL_SECS",
            welcome.ttl_secs,
            365 * 24 * 3600,
            "must be at most one year",
        )?;
        at_most(
            "PIGEON_WELCOME_DROP_MAX_BYTES",
            welcome.max_welcome_bytes,
            MAX_GROUP_ITEM_BYTES,
            WITHIN_ONE_ITEM,
        )?;
        at_most(
            "PIGEON_WELCOME_DROP_MAX_BYTES",
            welcome.max_welcome_bytes,
            welcome.max_group_bytes,
            "must not exceed PIGEON_WELCOME_DROP_MAX_GROUP_BYTES",
        )?;
        at_most(
            "PIGEON_WELCOME_DROP_MAX_GROUP_BYTES",
            welcome.max_group_bytes,
            welcome.max_total_bytes,
            WITHIN_TOTAL,
        )?;

        let blob = blob_config(&mut lookup)?;
        let apns = apns_config(&mut lookup)?;
        let apns_min_interval =
            Duration::from_secs(parse_u64(&mut lookup, "PIGEON_APNS_MIN_INTERVAL_SECS", 30)?);
        if lookup(ED25519_COORDINATOR_SEED_VARIABLE).is_some() {
            return Err(ConfigError::new(
                ED25519_COORDINATOR_SEED_VARIABLE,
                "holds an Ed25519 seed, which this relay no longer reads. Remove it and set \
                 PIGEON_COORDINATOR_MLDSA65_SEED_HEX to a new seed from `openssl rand -hex 32`; \
                 never reuse the old one",
            ));
        }
        let coordinator_signing_seed =
            parse_seed(lookup(COORDINATOR_SEED_VARIABLE), COORDINATOR_SEED_VARIABLE)?;
        let state_dir = PathBuf::from(
            lookup("PIGEON_RELAY_STATE_DIR").unwrap_or_else(|| "/var/lib/pigeon-relay".into()),
        );
        if state_dir.as_os_str().is_empty() {
            return Err(ConfigError::new(
                "PIGEON_RELAY_STATE_DIR",
                "must not be empty",
            ));
        }

        Ok(Self {
            bind_addr,
            max_connections,
            max_inbound_bytes,
            max_outbound_bytes,
            mailbox_idle,
            trusted_proxies,
            mailbox,
            group,
            group_admission_difficulty,
            invite,
            coordinator,
            welcome,
            blob,
            apns,
            apns_min_interval,
            coordinator_signing_seed,
            state_dir,
        })
    }
}

/// The part of a total one mailbox or group may use: 64 MiB, or all of a
/// smaller total.
fn share(
    lookup: &mut impl FnMut(&str) -> Option<String>,
    variable: &'static str,
    total: usize,
) -> Result<usize, ConfigError> {
    let bytes = parse_usize(lookup, variable, total.min(64 * MIB))?;
    at_most(variable, bytes, total, WITHIN_TOTAL)?;
    Ok(bytes)
}

/// A relay-wide byte budget that whole group frames are charged to.
fn frame_budget(
    lookup: &mut impl FnMut(&str) -> Option<String>,
    variable: &'static str,
    default: usize,
) -> Result<usize, ConfigError> {
    let bytes = parse_usize(lookup, variable, default)?;
    if bytes < MAX_GROUP_FRAME_BYTES {
        return Err(ConfigError::new(
            variable,
            "must be at least one group frame (about 5.7 MiB), or a full-size group item \
             could never pass",
        ));
    }
    at_most(
        variable,
        bytes,
        tokio::sync::Semaphore::MAX_PERMITS,
        "is larger than this platform can count",
    )?;
    Ok(bytes)
}

#[cfg(test)]
mod tests;
