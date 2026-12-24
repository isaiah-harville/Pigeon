// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! How a device keeps its recovery state, sealed with its history.

use prost::Message;
use zeroize::Zeroize;

use super::setup::{Closed, Setup, WipeMark};
use super::state::{Closing, RecoveryState};
use crate::history::key::HistoryKey;

#[derive(Clone, PartialEq, Message)]
pub(super) struct ClosedKey {
    #[prost(bytes = "vec", tag = "1")]
    pub(super) id: Vec<u8>,
    #[prost(uint32, tag = "2")]
    pub(super) closed: u32,
    #[prost(int64, tag = "3")]
    pub(super) at_ms: i64,
}

/// This device's copy, as it last stored it.
#[derive(Clone, PartialEq, Message)]
pub(super) struct Copied {
    /// What the copy holds.
    #[prost(bytes = "vec", tag = "1")]
    pub(super) contents: Vec<u8>,
    #[prost(bytes = "vec", tag = "2")]
    pub(super) digest: Vec<u8>,
    #[prost(int64, tag = "3")]
    pub(super) at_ms: i64,
}

#[derive(Clone, PartialEq, Message)]
struct WireRecovery {
    #[prost(bytes = "vec", repeated, tag = "1")]
    own_keys: Vec<Vec<u8>>,
    #[prost(bool, tag = "2")]
    is_own: bool,
    #[prost(bytes = "vec", optional, tag = "3")]
    setup: Option<Vec<u8>>,
    #[prost(bytes = "vec", optional, tag = "4")]
    pending: Option<Vec<u8>>,
    #[prost(message, repeated, tag = "5")]
    closing: Vec<WireClosing>,
    #[prost(message, repeated, tag = "6")]
    closed: Vec<ClosedKey>,
    #[prost(uint32, tag = "7")]
    closed_elsewhere: u32,
    #[prost(int64, tag = "8")]
    closed_elsewhere_at_ms: i64,
    #[prost(bool, tag = "9")]
    wants_key: bool,
    #[prost(bool, tag = "10")]
    is_restoring: bool,
    #[prost(bytes = "vec", optional, tag = "11")]
    slot: Option<Vec<u8>>,
    #[prost(message, optional, tag = "12")]
    copied: Option<Copied>,
    #[prost(bytes = "vec", optional, tag = "13")]
    wipe_id: Option<Vec<u8>>,
    #[prost(int64, tag = "14")]
    wiped_at_ms: i64,
    #[prost(bytes = "vec", repeated, tag = "15")]
    passed_wipes: Vec<Vec<u8>>,
}

#[derive(Clone, PartialEq, Message)]
struct WireClosing {
    #[prost(bytes = "vec", tag = "1")]
    setup: Vec<u8>,
    #[prost(uint32, tag = "2")]
    closed: u32,
    #[prost(int64, tag = "3")]
    at_ms: i64,
    #[prost(bool, tag = "4")]
    clears: bool,
}

fn setup_bytes(setup: &Setup) -> Vec<u8> {
    setup.to_secret_bytes().to_vec()
}

fn read_setup(bytes: Option<&[u8]>) -> Option<Option<Setup>> {
    match bytes {
        Some(bytes) => Setup::from_secret_bytes(bytes).map(Some),
        None => Some(None),
    }
}

fn read_id(bytes: Option<&[u8]>) -> Option<Option<[u8; 16]>> {
    match bytes {
        Some(bytes) => bytes.try_into().ok().map(Some),
        None => Some(None),
    }
}

impl WireRecovery {
    fn wipe_keys(&mut self) {
        self.own_keys.zeroize();
        self.setup.zeroize();
        self.pending.zeroize();
        for closing in &mut self.closing {
            closing.setup.zeroize();
        }
    }
}

impl RecoveryState {
    pub(in crate::history) fn encode(&self) -> Vec<u8> {
        let mut wire = WireRecovery {
            own_keys: self
                .own_keys
                .iter()
                .map(|key| key.to_secret_bytes().to_vec())
                .collect(),
            is_own: self.is_own,
            setup: self.setup.as_ref().map(setup_bytes),
            pending: self.pending.as_ref().map(setup_bytes),
            closing: self
                .closing
                .iter()
                .map(|closing| WireClosing {
                    setup: setup_bytes(&closing.setup),
                    closed: closing.closed.to_wire(),
                    at_ms: closing.at_ms,
                    clears: closing.clears,
                })
                .collect(),
            closed: self.closed.clone(),
            closed_elsewhere: self
                .closed_elsewhere
                .map_or(0, |(closed, _)| closed.to_wire()),
            closed_elsewhere_at_ms: self.closed_elsewhere.map_or(0, |(_, at_ms)| at_ms),
            wants_key: self.wants_key,
            is_restoring: self.is_restoring,
            slot: self.slot.map(|slot| slot.to_vec()),
            copied: self.copied.clone(),
            wipe_id: self.wipe.map(|wipe| wipe.id.to_vec()),
            wiped_at_ms: self.wipe.map_or(0, |wipe| wipe.at_ms),
            passed_wipes: self.passed_wipes.iter().map(|id| id.to_vec()).collect(),
        };
        let bytes = wire.encode_to_vec();
        wire.wipe_keys();
        bytes
    }

    pub(in crate::history) fn decode(bytes: &[u8]) -> Option<Self> {
        let mut wire = WireRecovery::decode(bytes).ok()?;
        let state = Self::read(&wire);
        wire.wipe_keys();
        state
    }

    fn read(wire: &WireRecovery) -> Option<Self> {
        Some(Self {
            own_keys: wire
                .own_keys
                .iter()
                .map(|key| HistoryKey::from_secret_bytes(key))
                .collect::<Option<_>>()?,
            is_own: wire.is_own,
            setup: read_setup(wire.setup.as_deref())?,
            pending: read_setup(wire.pending.as_deref())?,
            closing: wire
                .closing
                .iter()
                .map(|closing| {
                    Some(Closing {
                        setup: Setup::from_secret_bytes(&closing.setup)?,
                        closed: Closed::from_wire(closing.closed)?,
                        at_ms: closing.at_ms,
                        clears: closing.clears,
                    })
                })
                .collect::<Option<_>>()?,
            closed: wire.closed.clone(),
            closed_elsewhere: Closed::from_wire(wire.closed_elsewhere)
                .map(|closed| (closed, wire.closed_elsewhere_at_ms)),
            wants_key: wire.wants_key,
            is_restoring: wire.is_restoring,
            slot: read_id(wire.slot.as_deref())?,
            copied: wire.copied.clone(),
            wipe: read_id(wire.wipe_id.as_deref())?.map(|id| WipeMark {
                id,
                at_ms: wire.wiped_at_ms,
            }),
            passed_wipes: wire
                .passed_wipes
                .iter()
                .map(|id| id.as_slice().try_into().ok())
                .collect::<Option<_>>()?,
        })
    }
}
