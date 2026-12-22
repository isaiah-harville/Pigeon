// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Pigeon contributors.

use std::sync::atomic::AtomicU64;
use std::sync::Arc;
use std::time::Duration;

use axum::routing::get;
use axum::Router;
use tokio::sync::Semaphore;

use crate::clock::now;
use crate::config::RelayConfig;
use crate::durable::{
    self, CoordinatorJournal, DurableError, GroupJournal, MailboxJournal, PushJournal,
};
use crate::limits::MAX_GROUP_FRAME_BYTES;
use crate::push::{ApnsGateway, PushRegistry};
use crate::signing::{SigningKey, SEED_BYTES};
use crate::socket::SocketLimits;
use crate::source::Sources;
use crate::{blob, coordinator, group, invite, mailbox, welcome};

#[derive(Clone)]
pub struct AppState {
    pub(crate) mailbox: mailbox::Service,
    pub(crate) mailbox_idle: Duration,
    pub(crate) group: group::Service,
    pub(crate) group_admission_difficulty: u8,
    pub(crate) invite: invite::Service,
    pub(crate) coordinator: coordinator::Service,
    pub(crate) welcome: welcome::Service,
    pub(crate) blobs: blob::Service,
    pub(crate) push: Arc<PushRegistry>,
    pub(crate) connection_ids: Arc<AtomicU64>,
    pub(crate) sockets: SocketLimits,
}

pub fn build_state(config: RelayConfig) -> Result<AppState, DurableError> {
    let configured = config.apns.is_some();
    let gateway = config.apns.and_then(ApnsGateway::new);
    match &gateway {
        Some(_) => eprintln!("pigeon-relay: push gateway enabled"),
        None => eprintln!("pigeon-relay: push gateway disabled (no APNS config)"),
    }

    durable::prepare_data_dir(&config.state_dir)?;
    if let Some(report) = durable::post_quantum_cutover(&config.state_dir)? {
        eprintln!("{report}");
    }
    let signer = coordinator_signer(config.coordinator_signing_seed);
    let group_journal = GroupJournal::open(&config.state_dir)?;
    let coordinator_journal = CoordinatorJournal::open(&config.state_dir, &signer.public_key())?;
    let mailbox = mailbox::Service::durable(
        config.mailbox,
        MailboxJournal::open(&config.state_dir)?,
        now(),
    )?;

    let push = match gateway {
        Some(gateway) => PushRegistry::open(gateway, &config.push, &config.state_dir, now())?,
        None => {
            // A gateway that is configured but broken may be fixed at the next
            // start, so only an unconfigured one deletes registrations.
            if !configured {
                PushJournal::remove(&config.state_dir)?;
            }
            PushRegistry::disabled()
        }
    };

    Ok(AppState {
        mailbox,
        mailbox_idle: config.mailbox_idle,
        group: group::Service::durable(config.group, group_journal, now())?,
        group_admission_difficulty: config.group_admission_difficulty,
        invite: invite::Service::open(&config.state_dir, config.invite, now())?,
        coordinator: coordinator::Service::durable(
            config.coordinator,
            signer,
            coordinator_journal,
            now(),
        )?,
        welcome: welcome::Service::open(&config.state_dir, config.welcome, now())?,
        blobs: blob::Service::open(&config.state_dir, config.blob, now())?,
        push: Arc::new(push),
        connection_ids: Arc::default(),
        sockets: SocketLimits {
            slots: Arc::new(Semaphore::new(config.max_connections)),
            inbound_bytes: Arc::new(Semaphore::new(config.max_inbound_bytes)),
            outbound_bytes: Arc::new(Semaphore::new(config.max_outbound_bytes)),
            sources: Sources::new(outbound_share(config.max_outbound_bytes)),
            trusted_proxies: config.trusted_proxies,
        },
    })
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route(
            "/",
            get(|| async { "pigeon-relay: blind ciphertext mailbox\n" }),
        )
        .route("/healthz", get(|| async { "ok" }))
        .route("/ws", get(mailbox::connection::ws_handler))
        .route("/group/ws", get(group::connection::ws_handler))
        .route("/blob/ws", get(blob::connection::ws_handler))
        .with_state(state)
}

pub async fn expiry_loop(state: AppState) {
    let mut ticker = tokio::time::interval(Duration::from_secs(60));
    loop {
        ticker.tick().await;
        let current_time = now();
        state
            .mailbox
            .expire(current_time.saturating_sub(state.mailbox.config.ttl_secs));
        state.group.expire(current_time);
        state.invite.expire(current_time);
        state.coordinator.expire(current_time);
        state.welcome.expire(current_time);
        state.blobs.expire(current_time);
        state.push.expire(current_time);
    }
}

/// One address may hold a quarter of the outbound budget, and always enough
/// for one group frame.
fn outbound_share(max_outbound_bytes: usize) -> usize {
    (max_outbound_bytes / 4).max(MAX_GROUP_FRAME_BYTES)
}

fn coordinator_signer(seed: Option<[u8; SEED_BYTES]>) -> SigningKey {
    if let Some(seed) = seed {
        return SigningKey::from_seed(&seed);
    }
    #[cfg(not(debug_assertions))]
    panic!("PIGEON_COORDINATOR_MLDSA65_SEED_HEX is required in release builds");

    #[cfg(debug_assertions)]
    {
        use rand::RngCore;

        let mut seed = [0_u8; SEED_BYTES];
        rand::thread_rng().fill_bytes(&mut seed);
        SigningKey::from_seed(&seed)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    use super::*;
    use crate::config::{PushConfig, RelayConfig};
    use crate::proxy::TrustedProxies;

    fn test_config() -> RelayConfig {
        RelayConfig {
            bind_addr: "127.0.0.1:0".into(),
            max_connections: 2,
            max_inbound_bytes: MAX_GROUP_FRAME_BYTES,
            max_outbound_bytes: MAX_GROUP_FRAME_BYTES,
            mailbox_idle: Duration::from_secs(90),
            trusted_proxies: TrustedProxies::default(),
            mailbox: mailbox::store::Config {
                ttl_secs: 60,
                max_queue: 8,
                max_mailbox_bytes: 1024,
                max_mailboxes: 8,
                max_total_bytes: 1024,
            },
            group: group::store::Config {
                ttl_secs: 60,
                lease_secs: 60,
                max_groups: 8,
                max_capabilities_per_group: 128,
                max_entry_bytes: 256,
                max_entries_per_group: 8,
                max_group_bytes: 1024,
                max_total_bytes: 1024,
                max_fetch_batch_bytes: 512,
                replaced_capability_ttl_secs: 60,
            },
            group_admission_difficulty: 18,
            invite: invite::Config {
                ttl_secs: 60,
                max_mailboxes: 8,
                max_entries_per_mailbox: 8,
                max_entry_bytes: 256,
                max_total_bytes: 1024,
                max_deposits_per_minute: 60,
            },
            coordinator: coordinator::store::Config {
                max_logs: 8,
                max_candidates_per_log: 8,
                max_candidates_per_epoch: 8,
                max_candidates_per_capability_per_epoch: 2,
                max_candidate_bytes: 256,
                max_log_bytes: 1024,
                max_total_bytes: 1024,
                max_fetch_batch_bytes: 512,
                ttl_secs: 60,
            },
            welcome: welcome::Config {
                ttl_secs: 60,
                max_welcome_bytes: 256,
                max_per_group: 8,
                max_group_bytes: 1024,
                max_total_bytes: 1024,
            },
            blob: blob::Config {
                ttl_secs: 60,
                max_scope_bytes: 1024,
                max_blobs_per_scope: 8,
                max_total_bytes: 1024,
            },
            apns: None,
            push: PushConfig {
                min_interval: Duration::from_secs(30),
                token_ttl_days: 90,
            },
            coordinator_signing_seed: Some([7; 32]),
            state_dir: tempfile::tempdir().unwrap().keep(),
        }
    }

    #[test]
    fn socket_capacity_is_bounded_and_released_on_disconnect() {
        let config = test_config();
        let state = build_state(config).unwrap();
        let slots = &state.sockets.slots;
        let first = slots.clone().try_acquire_owned().unwrap();
        let second = slots.clone().try_acquire_owned().unwrap();
        assert!(slots.clone().try_acquire_owned().is_err());
        drop(first);
        assert!(slots.clone().try_acquire_owned().is_ok());
        drop(second);
    }

    #[test]
    fn a_relay_without_a_push_gateway_keeps_no_registrations() {
        let config = test_config();
        let database = config.state_dir.join(crate::durable::PUSH_DATABASE);
        durable::prepare_data_dir(&config.state_dir).unwrap();
        drop(PushJournal::open(&config.state_dir).unwrap());
        assert!(database.exists());
        let state = build_state(config).unwrap();
        assert!(!state.push.enabled());
        assert!(!database.exists());
    }

    #[tokio::test]
    async fn router_preserves_public_routes() {
        let app = router(build_state(test_config()).unwrap());
        let health = app
            .clone()
            .oneshot(Request::get("/healthz").body(Body::empty()).unwrap())
            .await
            .unwrap();
        let mailbox = app
            .clone()
            .oneshot(Request::get("/ws").body(Body::empty()).unwrap())
            .await
            .unwrap();
        let group = app
            .clone()
            .oneshot(Request::get("/group/ws").body(Body::empty()).unwrap())
            .await
            .unwrap();
        let blob = app
            .oneshot(Request::get("/blob/ws").body(Body::empty()).unwrap())
            .await
            .unwrap();

        assert_eq!(health.status(), StatusCode::OK);
        assert_ne!(mailbox.status(), StatusCode::NOT_FOUND);
        assert_ne!(group.status(), StatusCode::NOT_FOUND);
        assert_ne!(blob.status(), StatusCode::NOT_FOUND);
    }
}
