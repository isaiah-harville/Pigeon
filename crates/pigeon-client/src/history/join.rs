// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

//! Which of two copies of one fact stands.

use std::cmp::Ordering;

use super::HistoryOrigin;
use super::fact::{DeletionFact, HistoryFact, MediaFact, Place};
use super::rows::Held;

/// What two copies of one fact make together.
pub(super) fn join(held: &Held, incoming: &HistoryFact, origin: &HistoryOrigin) -> HistoryFact {
    use HistoryFact::{Deletion, Edit, Media, Message, Reaction};
    let here = |origin: &HistoryOrigin| *origin == HistoryOrigin::ThisDevice;
    let (first, second) = (&held.fact, incoming);
    let better = if beats(second, first) { second } else { first };
    match (first, second) {
        (Deletion(a), Deletion(b)) => {
            let Deletion(better) = better else {
                return better.clone();
            };
            Deletion(DeletionFact {
                place: earliest(a.place, b.place),
                mine: a.mine || b.mine,
                ..better.clone()
            })
        }
        (Media(a), Media(b)) if a.copy == b.copy => Media(MediaFact {
            original: a.original.or(b.original),
            ..a.clone()
        }),
        (Message(_) | Edit(_) | Reaction(_), _) if here(&held.origin) != here(origin) => {
            let (own, other) = if here(origin) {
                (second, first)
            } else {
                (first, second)
            };
            if !same_words(own, other) {
                return own.clone();
            }
            recorded_by(own, recorded_at(own).min(recorded_at(other)))
        }
        _ => better.clone(),
    }
}

/// Whether one copy may lend the other its time. Someone can use an id again
/// for other words, and those are not as old.
fn same_words(a: &HistoryFact, b: &HistoryFact) -> bool {
    match (a, b) {
        (HistoryFact::Message(a), HistoryFact::Message(b)) => a.mine || a.content == b.content,
        _ => true,
    }
}

/// Whether the store should hold `ours` instead of `theirs`. A total order,
/// so two devices never both answer yes.
pub(super) fn beats(ours: &HistoryFact, theirs: &HistoryFact) -> bool {
    if let (HistoryFact::Media(ours), HistoryFact::Media(theirs)) = (ours, theirs) {
        return as_before_0_24_1(ours) < as_before_0_24_1(theirs);
    }
    let by_bytes = || ours.encode().cmp(&theirs.encode());
    let (ours_at, theirs_at) = (recorded_at(ours), recorded_at(theirs));
    let order = match ours {
        HistoryFact::ReadUpTo { .. } | HistoryFact::Contact(_) | HistoryFact::GroupName { .. } => {
            theirs_at.cmp(&ours_at)
        }
        HistoryFact::Deletion(deletion) => {
            let place = |fact: &HistoryFact| fact.place().map(|place| (place.at_ms, place));
            let is_mine = matches!(theirs, HistoryFact::Deletion(theirs) if theirs.mine);
            ours_at
                .cmp(&theirs_at)
                .then_with(|| match (place(ours), place(theirs)) {
                    (Some(ours), Some(theirs)) => ours.cmp(&theirs),
                    (ours, theirs) => theirs.is_some().cmp(&ours.is_some()),
                })
                .then(is_mine.cmp(&deletion.mine))
        }
        _ => ours_at.cmp(&theirs_at),
    };
    order.then_with(by_bytes) == Ordering::Less
}

/// A copy as every version of the client writes it, so that all pick the same.
fn as_before_0_24_1(media: &MediaFact) -> Vec<u8> {
    let media = MediaFact {
        original: None,
        ..media.clone()
    };
    HistoryFact::Media(media).encode().to_vec()
}

pub(super) fn earliest(a: Option<Place>, b: Option<Place>) -> Option<Place> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

pub(super) fn recorded_at(fact: &HistoryFact) -> i64 {
    match fact {
        HistoryFact::Message(message) => message.recorded_at_ms,
        HistoryFact::Edit(edit) => edit.recorded_at_ms,
        HistoryFact::Reaction(reaction) => reaction.recorded_at_ms,
        HistoryFact::Deletion(deletion) => deletion.recorded_at_ms,
        HistoryFact::ReadUpTo { at_ms, .. } | HistoryFact::HistoryDeleted { at_ms, .. } => *at_ms,
        HistoryFact::Contact(contact) => contact.updated_at_ms,
        HistoryFact::GroupName { updated_at_ms, .. } => *updated_at_ms,
        HistoryFact::Media(_) | HistoryFact::Removed(_) => 0,
    }
}

fn recorded_by(fact: &HistoryFact, at_ms: i64) -> HistoryFact {
    let mut fact = fact.clone();
    match &mut fact {
        HistoryFact::Message(message) => message.recorded_at_ms = at_ms,
        HistoryFact::Edit(edit) => edit.recorded_at_ms = at_ms,
        HistoryFact::Reaction(reaction) => reaction.recorded_at_ms = at_ms,
        _ => {}
    }
    fact
}
