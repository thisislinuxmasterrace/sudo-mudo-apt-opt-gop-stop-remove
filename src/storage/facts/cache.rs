//! volume answers kept for the whole run, so the flash warning, the preview, the erase log and the
//! advice ask each volume once. on macos and windows the medium tier is cheap and the detail tier may
//! start slower tools. linux keeps its topology probe here, which may start `zpool status`, so
//! `--explain` builds it once per mount, and the btrfs and zfs snapshot counts.
//!
//! a probe runs without the lock held, so probes of different volumes overlap. a caller that asks
//! for an answer another thread is still probing waits for it instead of starting a second probe.

use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

enum Tier<T> {
    Empty,
    Probing,
    Ready(T),
}

struct Entry<K, M, D> {
    key: K,
    medium: Tier<M>,
    details: Tier<D>,
    /// how often each tier was probed for this key, so tests can tell a cached answer from a new
    /// probe that returned the same facts.
    #[cfg(test)]
    probes: (usize, usize),
}

/// picks one tier of an entry, so both tiers share the probing and waiting code.
type TierOf<K, M, D, T> = fn(&mut Entry<K, M, D>) -> &mut Tier<T>;

/// which tier a claim counts against in tests.
#[derive(Clone, Copy)]
enum Slot {
    Medium,
    Details,
}

fn medium_tier<K, M, D>(entry: &mut Entry<K, M, D>) -> &mut Tier<M> {
    &mut entry.medium
}

fn detail_tier<K, M, D>(entry: &mut Entry<K, M, D>) -> &mut Tier<D> {
    &mut entry.details
}

pub(super) struct Cache<K, M, D> {
    entries: Mutex<Vec<Entry<K, M, D>>>,
    /// signalled whenever a tier stops probing, with an answer or without one.
    settled: Condvar,
}

/// one tier of one entry that this caller is probing. `fill` stores the answer; dropped without
/// one, the tier goes back to empty and a waiting caller probes it itself.
pub(super) struct Claim<'a, K, M, D, T> {
    cache: &'a Cache<K, M, D>,
    index: usize,
    tier: TierOf<K, M, D, T>,
    filled: bool,
}

/// the detail probe of one volume, claimed before it runs on its own thread.
pub(super) type DetailClaim<K, M, D> = Claim<'static, K, M, D, D>;

impl<K, M, D, T> Claim<'_, K, M, D, T> {
    pub(super) fn fill(mut self, value: T) {
        self.settle(Tier::Ready(value));
        self.filled = true;
    }

    fn settle(&self, state: Tier<T>) {
        let mut entries = self.cache.lock();
        *(self.tier)(&mut entries[self.index]) = state;
        drop(entries);
        self.cache.settled.notify_all();
    }
}

impl<K, M, D, T> Drop for Claim<'_, K, M, D, T> {
    fn drop(&mut self) {
        if !self.filled {
            self.settle(Tier::Empty);
        }
    }
}

impl<K, M, D> Cache<K, M, D> {
    pub(super) const fn new() -> Self {
        Self {
            entries: Mutex::new(Vec::new()),
            settled: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Entry<K, M, D>>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl<K: Eq, M: Clone, D: Clone> Cache<K, M, D> {
    /// the index of `key`'s entry, added when missing. entries are never removed, so an index
    /// stays valid while the lock is released.
    fn index(entries: &mut Vec<Entry<K, M, D>>, key: K) -> usize {
        match entries.iter().position(|entry| entry.key == key) {
            Some(index) => index,
            None => {
                entries.push(Entry {
                    key,
                    medium: Tier::Empty,
                    details: Tier::Empty,
                    #[cfg(test)]
                    probes: (0, 0),
                });
                entries.len() - 1
            }
        }
    }

    /// the medium answer for `key`, and its details when `details` is set. each tier is probed at
    /// most once per key, unless a probe ended without an answer.
    pub(super) fn get_or_probe(
        &self,
        key: K,
        details: bool,
        medium: impl FnOnce() -> M,
        detail: impl FnOnce() -> D,
    ) -> (M, Option<D>) {
        let index = Self::index(&mut self.lock(), key);
        let medium = self.resolve(index, (medium_tier, Slot::Medium), medium);
        let details = details.then(|| self.resolve(index, (detail_tier, Slot::Details), detail));
        (medium, details)
    }

    /// the answer of one tier: the stored one, the one another thread is probing, or a new probe.
    fn resolve<T: Clone>(
        &self,
        index: usize,
        tier: (TierOf<K, M, D, T>, Slot),
        probe: impl FnOnce() -> T,
    ) -> T {
        let mut entries = self.lock();
        loop {
            match tier.0(&mut entries[index]) {
                Tier::Ready(value) => return value.clone(),
                Tier::Probing => {
                    entries = self
                        .settled
                        .wait(entries)
                        .unwrap_or_else(PoisonError::into_inner);
                }
                Tier::Empty => break,
            }
        }
        let claim = self.claim(&mut entries, index, tier);
        drop(entries);
        let value = probe();
        claim.fill(value.clone());
        value
    }

    fn claim<T>(
        &self,
        entries: &mut [Entry<K, M, D>],
        index: usize,
        (tier, slot): (TierOf<K, M, D, T>, Slot),
    ) -> Claim<'_, K, M, D, T> {
        *tier(&mut entries[index]) = Tier::Probing;
        #[cfg(test)]
        match slot {
            Slot::Medium => entries[index].probes.0 += 1,
            Slot::Details => entries[index].probes.1 += 1,
        }
        #[cfg(not(test))]
        let _ = slot;
        Claim {
            cache: self,
            index,
            tier,
            filled: false,
        }
    }

    /// claims the detail probe of `key` for a caller that runs it elsewhere. `None` when the details
    /// are known or already being probed: each volume is probed once however many targets it holds.
    pub(super) fn claim_details(&'static self, key: K) -> Option<DetailClaim<K, M, D>> {
        let mut entries = self.lock();
        let index = Self::index(&mut entries, key);
        if !matches!(entries[index].details, Tier::Empty) {
            return None;
        }
        Some(self.claim(&mut entries, index, (detail_tier, Slot::Details)))
    }

    /// how often the medium and the detail tier were probed for `key`.
    #[cfg(test)]
    pub(super) fn probes(&self, key: &K) -> (usize, usize) {
        self.lock()
            .iter()
            .find(|entry| entry.key == *key)
            .map_or((0, 0), |entry| entry.probes)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use super::*;

    #[test]
    fn each_tier_is_probed_once_per_volume_and_details_only_when_asked() {
        let cache: Cache<&str, u8, u16> = Cache::new();
        let (media, details) = (Cell::new(0), Cell::new(0));
        let probe = |key, wanted| {
            cache.get_or_probe(
                key,
                wanted,
                || {
                    media.set(media.get() + 1);
                    7
                },
                || {
                    details.set(details.get() + 1);
                    9
                },
            )
        };
        assert_eq!(probe("a", false), (7, None));
        assert_eq!(probe("a", false), (7, None));
        assert_eq!((media.get(), details.get()), (1, 0));
        assert_eq!(probe("a", true), (7, Some(9)));
        assert_eq!(probe("a", true), (7, Some(9)));
        assert_eq!((media.get(), details.get()), (1, 1));
        assert_eq!(probe("b", true), (7, Some(9)));
        assert_eq!((media.get(), details.get()), (2, 2));
        assert_eq!(cache.probes(&"a"), (1, 1));
        assert_eq!(cache.probes(&"b"), (1, 1));
        assert_eq!(cache.probes(&"c"), (0, 0));
    }

    #[test]
    fn a_volume_is_claimed_once_and_a_reader_waits_for_its_probe() {
        static CACHE: Cache<u32, (), u32> = Cache::new();
        static DETAILS: AtomicUsize = AtomicUsize::new(0);
        let first = CACHE.claim_details(1).unwrap();
        // a second target on the same volume, and a volume already probing, start nothing.
        assert!(CACHE.claim_details(1).is_none());
        let reader = std::thread::spawn(|| {
            CACHE.get_or_probe(
                1,
                true,
                || (),
                || {
                    DETAILS.fetch_add(1, Ordering::Relaxed);
                    0
                },
            )
        });
        std::thread::sleep(Duration::from_millis(50));
        assert!(!reader.is_finished());
        first.fill(5);
        assert_eq!(reader.join().unwrap(), ((), Some(5)));
        assert_eq!(DETAILS.load(Ordering::Relaxed), 0);
        assert!(CACHE.claim_details(1).is_none());
        assert_eq!(CACHE.probes(&1), (1, 1));
        // another volume is claimed on its own.
        assert!(CACHE.claim_details(2).is_some());
    }

    #[test]
    fn a_claim_dropped_without_an_answer_lets_a_reader_probe_itself() {
        static CACHE: Cache<u32, (), u32> = Cache::new();
        let claim = CACHE.claim_details(1).unwrap();
        let reader = std::thread::spawn(|| CACHE.get_or_probe(1, true, || (), || 3));
        std::thread::sleep(Duration::from_millis(50));
        drop(claim);
        assert_eq!(reader.join().unwrap(), ((), Some(3)));
        assert_eq!(CACHE.probes(&1), (1, 2));
    }
}
