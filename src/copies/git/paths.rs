//! the distinct paths of nul-separated git listings, in bounded memory. a listing that would need
//! more than the bound stops the count: a count over the bound is never guessed.

use std::collections::HashMap;

/// a path listed by `git ls-files`: it is in the index.
pub(super) const INDEX: u8 = 1;
/// a path listed by `git log --name-only`: a commit changed it.
pub(super) const HISTORY: u8 = 2;

/// what one stored path costs beyond its bytes: the map entry and the vector header, roughly.
const ENTRY_COST: usize = 64;
/// no git path is this long; a longer entry means the listing is not what was asked for.
const LONGEST_PATH: usize = 64 * 1024;

#[derive(Debug)]
pub(super) struct PathSet {
    paths: HashMap<Vec<u8>, u8>,
    /// the start of an entry whose nul has not arrived yet.
    partial: Vec<u8>,
    cost: usize,
    limit: usize,
    /// the flags of every entry that arrived, also after the bound was reached.
    seen: u8,
}

impl PathSet {
    /// a set that holds paths worth at most `limit` bytes of memory.
    pub(super) fn new(limit: usize) -> Self {
        Self {
            paths: HashMap::new(),
            partial: Vec::new(),
            cost: 0,
            limit,
            seen: 0,
        }
    }

    /// adds the entries in a piece of a listing, marked with `flag`. false once the bound is
    /// reached; the set is incomplete then.
    pub(super) fn feed(&mut self, bytes: &[u8], flag: u8) -> bool {
        let mut rest = bytes;
        while let Some(end) = rest.iter().position(|&byte| byte == 0) {
            let complete = if self.partial.is_empty() {
                &rest[..end]
            } else {
                self.partial.extend_from_slice(&rest[..end]);
                self.partial.as_slice()
            };
            let entry = complete.to_vec();
            self.partial.clear();
            if !self.insert(entry, flag) {
                return false;
            }
            rest = &rest[end + 1..];
        }
        self.partial.extend_from_slice(rest);
        self.partial.len() <= LONGEST_PATH
    }

    /// ends a listing: an entry without its nul is still an entry.
    pub(super) fn finish(&mut self, flag: u8) -> bool {
        let entry = std::mem::take(&mut self.partial);
        self.insert(entry, flag)
    }

    fn insert(&mut self, entry: Vec<u8>, flag: u8) -> bool {
        // `log -z --format=` may put an empty entry between commits.
        if entry.is_empty() {
            return true;
        }
        self.seen |= flag;
        if let Some(flags) = self.paths.get_mut(&entry) {
            *flags |= flag;
            return true;
        }
        self.cost += entry.len() + ENTRY_COST;
        if self.cost > self.limit {
            return false;
        }
        self.paths.insert(entry, flag);
        true
    }

    /// distinct paths.
    pub(super) fn len(&self) -> u64 {
        self.paths.len() as u64
    }

    /// whether any entry had `flag`, counted or not.
    pub(super) fn seen(&self, flag: u8) -> bool {
        self.seen & flag != 0
    }

    /// whether a path has exactly `flag` and no other mark.
    pub(super) fn any_only(&self, flag: u8) -> bool {
        self.paths.values().any(|&flags| flags == flag)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn entries_split_across_pieces_and_repeated_paths_count_once() {
        let mut set = PathSet::new(usize::MAX);
        assert!(set.feed(b"d/a\0d/", INDEX));
        assert!(set.feed(b"b\0", INDEX));
        assert!(set.feed(b"d/a\0\0d/c\0d/a\0", HISTORY));
        assert!(set.finish(HISTORY));
        assert_eq!(set.len(), 3);
        assert!(set.seen(INDEX) && set.seen(HISTORY));
        // `d/b` is only in the index, `d/c` only in the history.
        assert!(set.any_only(INDEX));
        assert!(set.any_only(HISTORY));
        let mut history = PathSet::new(usize::MAX);
        assert!(history.feed(b"x\0", INDEX));
        assert!(history.feed(b"x\0", HISTORY));
        assert!(!history.any_only(INDEX));
    }

    #[test]
    fn a_listing_over_the_bound_stops_and_keeps_what_it_saw() {
        let mut set = PathSet::new(3 * (1 + ENTRY_COST));
        assert!(set.feed(b"a\0b\0c\0a\0", INDEX));
        assert!(!set.feed(b"d\0", HISTORY));
        assert!(set.seen(HISTORY));
        assert_eq!(set.len(), 3);
        let mut long = PathSet::new(usize::MAX);
        assert!(!long.feed(&vec![b'x'; LONGEST_PATH + 1], INDEX));
        let mut empty = PathSet::new(usize::MAX);
        assert!(empty.finish(INDEX));
        assert!(!empty.seen(INDEX));
        assert_eq!(empty.len(), 0);
    }

    proptest! {
        #[test]
        fn any_split_of_a_listing_gives_the_same_set(
            names in proptest::collection::vec("[a-z/é ]{1,12}", 0..40),
            cut in 0usize..400,
        ) {
            let listing: Vec<u8> = names
                .iter()
                .flat_map(|name| name.bytes().chain(std::iter::once(0)))
                .collect();
            let cut = cut.min(listing.len());
            let mut set = PathSet::new(usize::MAX);
            prop_assert!(set.feed(&listing[..cut], INDEX));
            prop_assert!(set.feed(&listing[cut..], INDEX));
            prop_assert!(set.finish(INDEX));
            let mut unique = names.clone();
            unique.sort();
            unique.dedup();
            prop_assert_eq!(set.len(), unique.len() as u64);
        }
    }
}
