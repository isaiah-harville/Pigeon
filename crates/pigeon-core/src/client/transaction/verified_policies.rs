use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use sha2::{Digest, Sha256};

/// Decoded group policies keyed by the SHA-256 of their stored bytes.
///
/// Decoding a policy verifies every member's ML-DSA-65 key binding, and
/// hosts take snapshots far more often than a group changes. A hit returns a
/// policy that was decoded and verified from exactly these bytes earlier in
/// this process; any other bytes are decoded and verified in full. The cache
/// keeps only the policies in the most recent snapshot.
pub(super) struct VerifiedPolicies<T> {
    decoded: Mutex<HashMap<[u8; 32], T>>,
}

impl<T> Default for VerifiedPolicies<T> {
    fn default() -> Self {
        Self {
            decoded: Mutex::new(HashMap::new()),
        }
    }
}

impl<T: Clone> VerifiedPolicies<T> {
    pub(super) fn resolve<'a, E>(
        &self,
        stored: impl IntoIterator<Item = &'a [u8]>,
        decode: impl Fn(&[u8]) -> Result<T, E>,
    ) -> Result<Vec<T>, E> {
        let mut decoded = self.decoded.lock().unwrap_or_else(PoisonError::into_inner);
        let mut current = HashMap::new();
        let mut policies = Vec::new();
        for bytes in stored {
            let digest: [u8; 32] = Sha256::digest(bytes).into();
            let policy = match decoded.remove(&digest) {
                Some(policy) => policy,
                None => decode(bytes)?,
            };
            current.insert(digest, policy.clone());
            policies.push(policy);
        }
        *decoded = current;
        Ok(policies)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::VerifiedPolicies;

    fn counting_decode(calls: &Cell<usize>) -> impl Fn(&[u8]) -> Result<Vec<u8>, ()> + '_ {
        move |bytes| {
            calls.set(calls.get() + 1);
            if bytes == b"tampered" {
                Err(())
            } else {
                Ok(bytes.to_vec())
            }
        }
    }

    #[test]
    fn unchanged_policies_are_verified_once() {
        let cache = VerifiedPolicies::default();
        let calls = Cell::new(0);
        let stored: [&[u8]; 2] = [b"group a", b"group b"];

        let first = cache.resolve(stored, counting_decode(&calls)).unwrap();
        let second = cache.resolve(stored, counting_decode(&calls)).unwrap();

        assert_eq!(first, second);
        assert_eq!(calls.get(), 2);
    }

    #[test]
    fn changed_bytes_are_verified_again_and_a_failure_is_returned() {
        let cache = VerifiedPolicies::default();
        let calls = Cell::new(0);
        cache
            .resolve([b"group a".as_slice()], counting_decode(&calls))
            .unwrap();

        let tampered = cache.resolve([b"tampered".as_slice()], counting_decode(&calls));

        assert_eq!(tampered, Err(()));
        assert_eq!(calls.get(), 2);
    }

    #[test]
    fn a_failed_policy_is_never_cached() {
        let cache = VerifiedPolicies::default();
        let calls = Cell::new(0);
        let stored: [&[u8]; 1] = [b"tampered"];

        assert!(cache.resolve(stored, counting_decode(&calls)).is_err());
        assert!(cache.resolve(stored, counting_decode(&calls)).is_err());

        assert_eq!(calls.get(), 2);
    }

    #[test]
    fn policies_no_longer_stored_are_dropped() {
        let cache = VerifiedPolicies::default();
        let calls = Cell::new(0);
        cache
            .resolve([b"group a".as_slice()], counting_decode(&calls))
            .unwrap();
        cache
            .resolve([b"group b".as_slice()], counting_decode(&calls))
            .unwrap();
        cache
            .resolve([b"group a".as_slice()], counting_decode(&calls))
            .unwrap();

        assert_eq!(calls.get(), 3);
    }
}
