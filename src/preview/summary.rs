//! what the walk of one path counted, and the total of several.

use std::path::PathBuf;

#[cfg(test)]
use super::{erase, human_bytes};

impl Summary {
    /// compare the totals before and after a .git walk. an exclusion elsewhere in the
    /// work tree does not keep its history, but a single skipped object inside .git can.
    pub(super) fn uncovered(&self, enforce_root_rules: bool) -> u64 {
        self.skipped
            + self.excluded
            + self.refused
            + self.unreadable
            + self.other
            + if enforce_root_rules {
                self.hard_linked
            } else {
                0
            }
    }

    pub fn incomplete(&self) -> bool {
        self.coverage_limited
            || self.skipped + self.excluded + self.refused + self.unreadable + self.other > 0
    }

    /// entries the erase would remove: files, directories and links. an upper estimate for the strict
    /// confirmation: directories kept because of `--exclude` are counted too.
    pub fn objects(&self) -> u64 {
        self.files + self.dirs + self.links
    }

    /// one line per kind of thing the walk counted, in the 0.3 summary form. the card has its own
    /// lines now; the tests read these to check what the walk counted.
    #[cfg(test)]
    pub fn lines(&self, passes: u32) -> Vec<String> {
        use crate::ui::count;

        let mut first: Vec<String> = [
            (self.files, "file", "files"),
            (self.dirs, "directory", "directories"),
            (self.links, "link", "links"),
        ]
        .into_iter()
        .filter(|(n, _, _)| *n > 0)
        .map(|(n, one, many)| count(n, one, many))
        .collect();
        if first.is_empty() {
            first.push("nothing to erase".to_owned());
        }
        if self.files > 0 {
            first.push(human_bytes(self.bytes));
        }
        first.push(count(u64::from(passes), "pass", "passes"));
        let mut lines = vec![first.join(", ")];
        if self.hard_linked > 0 {
            lines.push(format!(
                "{}: the other names lose their content too",
                count(self.hard_linked, "hard-linked file", "hard-linked files")
            ));
        }
        if self.skipped > 0 {
            lines.push(format!(
                "{} skipped",
                count(
                    self.skipped,
                    "mount point or other filesystem",
                    "mount points or other filesystems"
                )
            ));
        }
        if self.excluded > 0 {
            lines.push(format!(
                "{} excluded by --exclude",
                count(self.excluded, "entry", "entries")
            ));
        }
        if self.kept_dirs > 0 {
            lines.push(format!(
                "{} kept because of --exclude",
                count(self.kept_dirs, "directory", "directories")
            ));
        }
        if self.refused > 0 {
            lines.push(format!(
                "{} refused: a mount point or another filesystem",
                count(self.refused, "target", "targets")
            ));
        }
        if self.unreadable > 0 {
            lines.push(count(
                self.unreadable,
                "unreadable entry",
                "unreadable entries",
            ));
        }
        if self.depth_limited {
            lines.push(format!(
                "directory nesting exceeds {} levels; deeper entries are kept",
                erase::MAX_DEPTH
            ));
        }
        if self.other > 0 {
            lines.push(format!(
                "{} refused (fifos, sockets, devices, unsupported reparse points)",
                count(self.other, "special entry", "special entries")
            ));
        }
        // excluded entries are left out on purpose, so they alone do not make the human summary incomplete.
        if self.coverage_limited || self.skipped + self.refused + self.unreadable + self.other > 0 {
            lines.push("the entries above were not checked for overwrite risks".to_owned());
        }
        lines
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Summary {
    /// present for an actual erase only. a dry run and a check need no per-entry storage.
    pub(crate) selection: Option<crate::erase::Selection>,
    /// the root hard-link rule can refuse files otherwise counted by the preview.
    pub coverage_limited: bool,
    /// the erase may stop before a desktop copy in this tree. per target only.
    #[cfg(target_os = "linux")]
    pub(crate) contains_protected: bool,
    pub depth_limited: bool,
    pub files: u64,
    pub dirs: u64,
    pub links: u64,
    pub bytes: u64,
    /// files that also have hard links; the other names lose their content too.
    pub hard_linked: u64,
    /// the part of `hard_linked` whose every name this walk met: their other names are erased
    /// with the tree. per target; `total` leaves it out.
    pub hard_linked_inside: u64,
    /// mount points and other filesystems inside a tree, skipped by the erase.
    pub skipped: u64,
    /// entries matched by `--exclude`. they are not walked, so their contents are not counted.
    pub excluded: u64,
    /// directories that stay because an entry inside them (at any depth) is excluded.
    pub kept_dirs: u64,
    /// targets that are mount points or on another filesystem; the erase refuses them outright.
    pub refused: u64,
    /// entries that could not be inspected; the erase may fail on them as well.
    pub unreadable: u64,
    /// fifos, sockets and device nodes: the erase refuses them and keeps their directory.
    pub other: u64,
    /// regular files that report a cloud or offline placeholder flag, for the warning and the
    /// json `cloud` copy.
    pub placeholders: u64,
    /// reparse points that report a placeholder flag (windows cloud files): the erase refuses
    /// them, and they are a `cloud` copy too.
    pub refused_placeholders: u64,
    /// regular files with no local data (macos dataless), for the verdict.
    pub dataless: u64,
    /// regular files whose metadata marks them compressed (the ntfs attribute, macos
    /// `UF_COMPRESSED`), for the verdict.
    pub compressed: u64,
    /// regular files marked as encrypted with efs. on a directory the same bit sets a default
    /// for new files, so it says nothing about the files already there.
    pub efs: u64,
    /// the walk asked each regular file whether it shares blocks with another file (linux, on
    /// xfs and ocfs2). per target; `total` leaves it out.
    pub shared_checked: bool,
    /// regular files that share blocks with another file, such as a reflink copy, for the json
    /// and card `shared_blocks` copy.
    pub shared: u64,
    /// regular files whose blocks could not be read for sharing.
    pub shared_unknown: u64,
    /// the work tree roots inside the tree, its own root included: directories that hold a
    /// `.git`, for the copies pass. per target; `total` leaves them out.
    pub repositories: Vec<NestedRepository>,
    /// directories inside the tree that hold a syncthing `.stfolder` marker. per target.
    pub sync_markers: Vec<PathBuf>,
    /// editor backups inside the tree, found from the directory listings the walk read: only
    /// `check` reports them, since an erase of the tree takes them along. per target.
    pub backups: Vec<PathBuf>,
}

/// a `.git` the walk met inside a tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NestedRepository {
    /// the directory that holds the `.git`.
    pub root: PathBuf,
    /// the `.git` is a directory that the erase walks and removes: the repository goes with the
    /// tree. a `.git` file (a linked work tree or a submodule) keeps its history elsewhere, and an
    /// excluded or skipped `.git` stays.
    pub history_erased: bool,
}

/// adds up the summaries of several paths.
pub fn total(parts: &[Summary]) -> Summary {
    let mut total = Summary::default();
    for part in parts {
        total.coverage_limited |= part.coverage_limited;
        total.depth_limited |= part.depth_limited;
        total.files += part.files;
        total.dirs += part.dirs;
        total.links += part.links;
        total.bytes += part.bytes;
        total.hard_linked += part.hard_linked;
        total.skipped += part.skipped;
        total.excluded += part.excluded;
        total.kept_dirs += part.kept_dirs;
        total.refused += part.refused;
        total.unreadable += part.unreadable;
        total.other += part.other;
        total.placeholders += part.placeholders;
        total.refused_placeholders += part.refused_placeholders;
        total.dataless += part.dataless;
        total.compressed += part.compressed;
        total.efs += part.efs;
        total.shared += part.shared;
        total.shared_unknown += part.shared_unknown;
    }
    total
}
