//! count positive placeholder flags without opening file contents or enumerating dataless directories.

use std::fs;
use std::path::{Path, PathBuf};

use crate::erase;
#[cfg(target_os = "macos")]
use crate::erase::MountTable;

use super::{Evidence, placeholder_entry_at};

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct PlaceholderTally {
    pub(crate) entries_inspected: usize,
    pub(crate) placeholders: usize,
    pub(crate) incomplete_walk: bool,
}

pub(crate) fn count_placeholders(
    paths: &[PathBuf],
    recursive: bool,
    excludes: &[String],
) -> PlaceholderTally {
    #[cfg(target_os = "macos")]
    {
        super::macos::without_materializing(|| count(paths, recursive, excludes)).unwrap_or(
            PlaceholderTally {
                incomplete_walk: true,
                ..PlaceholderTally::default()
            },
        )
    }
    #[cfg(windows)]
    count(paths, recursive, excludes)
}

fn count(paths: &[PathBuf], recursive: bool, excludes: &[String]) -> PlaceholderTally {
    let mut tally = PlaceholderTally::default();
    for path in paths {
        let mut walk = Walk {
            recursive,
            excludes,
            #[cfg(target_os = "macos")]
            mounts: MountTable::read(),
            tally: &mut tally,
        };
        walk.visit(path, Path::new(""));
    }
    tally
}

struct Walk<'a> {
    recursive: bool,
    excludes: &'a [String],
    #[cfg(target_os = "macos")]
    mounts: MountTable,
    tally: &'a mut PlaceholderTally,
}

impl Walk<'_> {
    fn visit(&mut self, path: &Path, rel: &Path) {
        if erase::check_depth(rel).is_err() {
            self.tally.incomplete_walk = true;
            return;
        }
        let Some(observation) = placeholder_entry_at(path) else {
            self.tally.incomplete_walk = true;
            return;
        };
        if observation.skip {
            return;
        }
        let flagged = matches!(observation.evidence, Evidence::Reported { .. });
        self.tally.entries_inspected += 1;
        self.tally.placeholders += usize::from(flagged);
        if !self.recursive || !observation.directory {
            return;
        }
        if flagged || observation.reparse {
            self.tally.incomplete_walk = true;
            return;
        }
        let Ok(entries) = fs::read_dir(path) else {
            self.tally.incomplete_walk = true;
            return;
        };
        for entry in entries {
            let Ok(entry) = entry else {
                self.tally.incomplete_walk = true;
                continue;
            };
            let child_rel = rel.join(entry.file_name());
            if erase::is_excluded(self.excludes, &child_rel) {
                continue;
            }
            let child = entry.path();
            #[cfg(target_os = "macos")]
            match erase::is_mount_boundary_in(&child, observation.device, &self.mounts) {
                Ok(false) => {}
                Ok(true) => continue,
                Err(_) => {
                    self.tally.incomplete_walk = true;
                    continue;
                }
            }
            self.visit(&child, &child_rel);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_only_observed_entries_and_distinguishes_incomplete_traversal() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("tree");
        fs::create_dir_all(root.join("ignored")).unwrap();
        fs::write(root.join("ignored/child"), b"excluded").unwrap();
        fs::write(root.join("visible"), b"observed").unwrap();
        let excludes = ["ignored".to_owned()];
        for (recursive, entries) in [(false, 1), (true, 2)] {
            assert_eq!(
                count_placeholders(std::slice::from_ref(&root), recursive, &excludes),
                PlaceholderTally {
                    entries_inspected: entries,
                    placeholders: 0,
                    incomplete_walk: false,
                }
            );
        }
        assert!(count_placeholders(&[root.join("missing")], true, &[]).incomplete_walk);
    }
}
