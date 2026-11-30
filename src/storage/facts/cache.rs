//! volume answers kept for the whole run, so the flash warning, the preview, the erase log and the
//! advice ask each volume once. the medium tier is cheap; the detail tier may start slower tools and
//! runs only when asked for.

use std::sync::{Mutex, PoisonError};

struct Entry<K, M, D> {
    key: K,
    medium: Option<M>,
    details: Option<D>,
}

pub(super) struct Cache<K, M, D> {
    entries: Mutex<Vec<Entry<K, M, D>>>,
}

impl<K: Eq, M: Clone, D: Clone> Cache<K, M, D> {
    pub(super) const fn new() -> Self {
        Self {
            entries: Mutex::new(Vec::new()),
        }
    }

    /// the medium answer for `key`, and its details when `details` is set. each probe runs at most
    /// once per key. the lock is held while probing, so two callers never probe the same volume.
    pub(super) fn get_or_probe(
        &self,
        key: K,
        details: bool,
        medium: impl FnOnce() -> M,
        detail: impl FnOnce() -> D,
    ) -> (M, Option<D>) {
        let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        let index = match entries.iter().position(|entry| entry.key == key) {
            Some(index) => index,
            None => {
                entries.push(Entry {
                    key,
                    medium: None,
                    details: None,
                });
                entries.len() - 1
            }
        };
        let entry = &mut entries[index];
        let medium = entry.medium.get_or_insert_with(medium).clone();
        let details = details.then(|| entry.details.get_or_insert_with(detail).clone());
        (medium, details)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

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
    }
}
