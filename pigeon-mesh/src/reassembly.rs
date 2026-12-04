//! Reassembles fragments from many sources into whole messages.
//!
//! Fragments may arrive out of order or duplicated. Every limit in
//! [`crate::limits`] applies here, so lost or hostile fragment streams cannot
//! hold more memory than the budget, nor hold it for longer than
//! [`PARTIAL_MESSAGE_IDLE_TIMEOUT`].

use std::collections::HashMap;
use std::hash::Hash;
use std::time::Instant;

use crate::fragment::{Fragment, FragmentationError};
use crate::limits::{
    MAX_MESSAGE_BYTES, MAX_PENDING_BYTES, MAX_PENDING_MESSAGES, MAX_PENDING_MESSAGES_PER_SOURCE,
    PARTIAL_MESSAGE_IDLE_TIMEOUT,
};

struct Pending {
    count: u16,
    fragments: HashMap<u16, Vec<u8>>,
    byte_count: usize,
    last_fragment_at: Instant,
    sequence: u64,
}

/// Incomplete messages keyed by the link they arrived on (`S`) and the
/// sender's message id, which is only unique per link.
pub struct Reassembler<S> {
    pending: HashMap<(S, u16), Pending>,
    sequence_counter: u64,
}

impl<S: Clone + Eq + Hash> Default for Reassembler<S> {
    fn default() -> Self {
        Self {
            pending: HashMap::new(),
            sequence_counter: 0,
        }
    }
}

impl<S: Clone + Eq + Hash> Reassembler<S> {
    /// Feeds one fragment from `source` in. Returns the complete message once
    /// its final missing fragment arrives, otherwise `None`. Messages idle past
    /// [`PARTIAL_MESSAGE_IDLE_TIMEOUT`] at `now` are dropped first.
    pub fn ingest(
        &mut self,
        source: S,
        fragment: Fragment,
        now: Instant,
    ) -> Result<Option<Vec<u8>>, FragmentationError> {
        self.expire(now);
        if fragment.count < 1 || fragment.index >= fragment.count {
            return Err(FragmentationError::InconsistentFragment);
        }
        let key = (source, fragment.message_id);

        if fragment.count == 1 {
            self.pending.remove(&key);
            if fragment.payload.len() > MAX_MESSAGE_BYTES {
                return Err(FragmentationError::MessageTooLarge);
            }
            return Ok(Some(fragment.payload));
        }

        self.sequence_counter = self.sequence_counter.wrapping_add(1);

        // A different count signals a reused message id, so start fresh.
        let mut entry = match self.pending.remove(&key) {
            Some(existing) if existing.count == fragment.count => existing,
            _ => Pending {
                count: fragment.count,
                fragments: HashMap::new(),
                byte_count: 0,
                last_fragment_at: now,
                sequence: 0,
            },
        };
        entry.last_fragment_at = now;
        entry.sequence = self.sequence_counter;

        if let std::collections::hash_map::Entry::Vacant(slot) =
            entry.fragments.entry(fragment.index)
        {
            entry.byte_count += fragment.payload.len();
            if entry.byte_count > MAX_MESSAGE_BYTES {
                return Err(FragmentationError::MessageTooLarge);
            }
            slot.insert(fragment.payload);
        }

        if entry.fragments.len() == entry.count as usize {
            let mut message = Vec::with_capacity(entry.byte_count);
            for index in 0..entry.count {
                match entry.fragments.get(&index) {
                    Some(part) => message.extend_from_slice(part),
                    None => return Err(FragmentationError::InconsistentFragment),
                }
            }
            return Ok(Some(message));
        }

        let source = key.0.clone();
        self.pending.insert(key, entry);
        self.evict_if_needed(&source);
        Ok(None)
    }

    /// Drops every incomplete message with no new fragment for
    /// [`PARTIAL_MESSAGE_IDLE_TIMEOUT`] at `now`.
    pub fn expire(&mut self, now: Instant) {
        self.pending.retain(|_, entry| {
            now.saturating_duration_since(entry.last_fragment_at) < PARTIAL_MESSAGE_IDLE_TIMEOUT
        });
    }

    /// Drops every incomplete message from `source`, as when its link closes.
    pub fn drop_source(&mut self, source: &S) {
        self.pending.retain(|(from, _), _| from != source);
    }

    /// Number of incomplete messages across every source.
    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }

    /// Fragment payload bytes held for incomplete messages across every source.
    pub fn pending_bytes(&self) -> usize {
        self.pending.values().map(|entry| entry.byte_count).sum()
    }

    fn evict_if_needed(&mut self, source: &S) {
        while self
            .pending
            .keys()
            .filter(|(from, _)| from == source)
            .count()
            > MAX_PENDING_MESSAGES_PER_SOURCE
        {
            self.evict_oldest(|from| from == source);
        }
        while self.pending.len() > MAX_PENDING_MESSAGES || self.pending_bytes() > MAX_PENDING_BYTES
        {
            self.evict_oldest(|_| true);
        }
    }

    fn evict_oldest(&mut self, within: impl Fn(&S) -> bool) {
        let oldest = self
            .pending
            .iter()
            .filter(|((from, _), _)| within(from))
            .min_by_key(|(_, entry)| entry.sequence)
            .map(|(key, _)| key.clone());
        if let Some(key) = oldest {
            self.pending.remove(&key);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::fragment::Fragmenter;

    fn fragments(message: &[u8], payload: usize) -> Vec<Fragment> {
        Fragmenter::default().fragment(message, payload).unwrap()
    }

    fn feed(
        reassembler: &mut Reassembler<u8>,
        source: u8,
        fragments: impl IntoIterator<Item = Fragment>,
        now: Instant,
    ) -> Option<Vec<u8>> {
        let mut result = None;
        for fragment in fragments {
            if let Some(done) = reassembler.ingest(source, fragment, now).unwrap() {
                result = Some(done);
            }
        }
        result
    }

    #[test]
    fn single_fragment_message_completes_at_once() {
        let mut reassembler = Reassembler::default();
        let message = vec![7; 30];
        let now = Instant::now();
        assert_eq!(
            feed(&mut reassembler, 1, fragments(&message, 100), now),
            Some(message)
        );
    }

    #[test]
    fn empty_message_is_deliverable() {
        let mut reassembler = Reassembler::default();
        assert_eq!(
            feed(&mut reassembler, 1, fragments(&[], 100), Instant::now()),
            Some(Vec::new())
        );
    }

    #[test]
    fn reordered_and_duplicated_fragments_reassemble() {
        let mut reassembler = Reassembler::default();
        let message: Vec<u8> = (0..900).map(|i| i as u8).collect();
        let mut pieces = fragments(&message, 100);
        pieces.reverse();
        let doubled = pieces.iter().chain(pieces.iter()).cloned();
        assert_eq!(
            feed(&mut reassembler, 1, doubled, Instant::now()),
            Some(message)
        );
        assert_eq!(reassembler.pending_count(), 0);
    }

    #[test]
    fn the_same_message_id_from_two_sources_stays_apart() {
        let mut reassembler = Reassembler::default();
        let now = Instant::now();
        reassembler
            .ingest(1, Fragment::new(5, 0, 2, vec![0xA1]), now)
            .unwrap();
        reassembler
            .ingest(2, Fragment::new(5, 0, 2, vec![0xB1]), now)
            .unwrap();
        assert_eq!(
            reassembler
                .ingest(1, Fragment::new(5, 1, 2, vec![0xA2]), now)
                .unwrap(),
            Some(vec![0xA1, 0xA2])
        );
        assert_eq!(
            reassembler
                .ingest(2, Fragment::new(5, 1, 2, vec![0xB2]), now)
                .unwrap(),
            Some(vec![0xB1, 0xB2])
        );
    }

    #[test]
    fn reused_message_id_resets_state() {
        let mut reassembler = Reassembler::default();
        let now = Instant::now();
        reassembler
            .ingest(1, Fragment::new(1, 0, 3, vec![0xAA]), now)
            .unwrap();
        reassembler
            .ingest(1, Fragment::new(1, 0, 2, vec![0xBB]), now)
            .unwrap();
        assert_eq!(
            reassembler
                .ingest(1, Fragment::new(1, 1, 2, vec![0xCC]), now)
                .unwrap(),
            Some(vec![0xBB, 0xCC])
        );
    }

    #[test]
    fn oversize_message_is_refused_and_frees_its_bytes() {
        let mut reassembler = Reassembler::default();
        let now = Instant::now();
        let half = MAX_MESSAGE_BYTES / 2;
        reassembler
            .ingest(1, Fragment::new(7, 0, 3, vec![0; half]), now)
            .unwrap();
        reassembler
            .ingest(1, Fragment::new(7, 1, 3, vec![0; half]), now)
            .unwrap();
        assert_eq!(
            reassembler.ingest(1, Fragment::new(7, 2, 3, vec![0; 1]), now),
            Err(FragmentationError::MessageTooLarge)
        );
        assert_eq!(reassembler.pending_bytes(), 0);
    }

    #[test]
    fn a_lost_fragment_expires_and_frees_its_budget() {
        let mut reassembler = Reassembler::default();
        let start = Instant::now();
        let mut pieces = fragments(&vec![3; 40_000], 175);
        let lost = pieces.remove(17);
        assert_eq!(feed(&mut reassembler, 1, pieces, start), None);
        assert_eq!(reassembler.pending_bytes(), 40_000 - 175);

        reassembler.expire(start + PARTIAL_MESSAGE_IDLE_TIMEOUT - Duration::from_millis(1));
        assert_eq!(reassembler.pending_count(), 1);

        reassembler.expire(start + PARTIAL_MESSAGE_IDLE_TIMEOUT);
        assert_eq!(reassembler.pending_count(), 0);
        assert_eq!(reassembler.pending_bytes(), 0);

        let late = reassembler
            .ingest(1, lost, start + PARTIAL_MESSAGE_IDLE_TIMEOUT)
            .unwrap();
        assert_eq!(late, None);
        assert_eq!(reassembler.pending_bytes(), 175);
    }

    #[test]
    fn a_fragment_keeps_its_message_alive() {
        let mut reassembler = Reassembler::default();
        let start = Instant::now();
        let pieces = fragments(&vec![4; 1_000], 175);
        let mut now = start;
        for fragment in &pieces[..pieces.len() - 1] {
            reassembler.ingest(1, fragment.clone(), now).unwrap();
            now += PARTIAL_MESSAGE_IDLE_TIMEOUT / 2;
        }
        assert_eq!(
            reassembler
                .ingest(1, pieces.last().unwrap().clone(), now)
                .unwrap(),
            Some(vec![4; 1_000])
        );
    }

    #[test]
    fn ingesting_expires_idle_messages_from_other_sources() {
        let mut reassembler = Reassembler::default();
        let start = Instant::now();
        reassembler
            .ingest(1, Fragment::new(1, 0, 2, vec![1; 100]), start)
            .unwrap();
        reassembler
            .ingest(
                2,
                Fragment::new(1, 0, 2, vec![2; 50]),
                start + PARTIAL_MESSAGE_IDLE_TIMEOUT,
            )
            .unwrap();
        assert_eq!(reassembler.pending_bytes(), 50);
    }

    #[test]
    fn dropping_a_source_frees_only_its_messages() {
        let mut reassembler = Reassembler::default();
        let now = Instant::now();
        reassembler
            .ingest(1, Fragment::new(1, 0, 2, vec![1; 100]), now)
            .unwrap();
        reassembler
            .ingest(2, Fragment::new(1, 0, 2, vec![2; 50]), now)
            .unwrap();
        reassembler.drop_source(&1);
        assert_eq!(reassembler.pending_count(), 1);
        assert_eq!(reassembler.pending_bytes(), 50);
    }

    #[test]
    fn one_source_keeps_at_most_its_share_of_messages() {
        let mut reassembler = Reassembler::default();
        let now = Instant::now();
        for id in 0..(MAX_PENDING_MESSAGES_PER_SOURCE as u16 * 3) {
            reassembler
                .ingest(1, Fragment::new(id, 0, 2, vec![id as u8]), now)
                .unwrap();
        }
        reassembler
            .ingest(2, Fragment::new(0, 0, 2, vec![0]), now)
            .unwrap();
        assert_eq!(
            reassembler.pending_count(),
            MAX_PENDING_MESSAGES_PER_SOURCE + 1
        );
        let newest = MAX_PENDING_MESSAGES_PER_SOURCE as u16 * 3 - 1;
        assert_eq!(
            reassembler
                .ingest(1, Fragment::new(newest, 1, 2, vec![0xFF]), now)
                .unwrap(),
            Some(vec![newest as u8, 0xFF])
        );
    }

    #[test]
    fn concurrent_large_reassemblies_stay_within_the_total_budget() {
        let mut reassembler = Reassembler::default();
        let now = Instant::now();
        let nearly_full = MAX_MESSAGE_BYTES - 1;
        let sources = (MAX_PENDING_BYTES / nearly_full + 4) as u8;
        for source in 0..sources {
            reassembler
                .ingest(
                    source,
                    Fragment::new(1, 0, 2, vec![source; nearly_full]),
                    now,
                )
                .unwrap();
            assert!(reassembler.pending_bytes() <= MAX_PENDING_BYTES);
        }
        assert!(reassembler.pending_count() < sources as usize);
        assert_eq!(
            reassembler
                .ingest(sources - 1, Fragment::new(1, 1, 2, vec![0xCD]), now)
                .unwrap()
                .map(|message| message.len()),
            Some(MAX_MESSAGE_BYTES)
        );
        assert_eq!(
            reassembler
                .ingest(0, Fragment::new(1, 1, 2, vec![0xCD]), now)
                .unwrap(),
            None
        );
    }

    #[test]
    fn many_empty_partials_are_capped_by_count() {
        let mut reassembler = Reassembler::default();
        let now = Instant::now();
        for source in 0..=u8::MAX {
            for id in 0..2 {
                reassembler
                    .ingest(source, Fragment::new(id, 0, 2, Vec::new()), now)
                    .unwrap();
            }
        }
        assert_eq!(reassembler.pending_count(), MAX_PENDING_MESSAGES);
    }
}
