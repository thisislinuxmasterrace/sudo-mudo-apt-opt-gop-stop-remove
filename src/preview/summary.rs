//! what the walk of one path counted, and the total of several.

use std::path::PathBuf;

use crate::assessment::Assessment;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryAssessment {
    pub path: PathBuf,
    pub assessment: Assessment,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Summary {
    /// each visited entry has its own facts; a directory never supplies facts for its children.
    /// empty when `summarize` was not asked for them.
    pub assessments: Vec<EntryAssessment>,
    /// the root hard-link rule can refuse files otherwise counted by the preview.
    pub coverage_limited: bool,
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
        total.assessments.extend(part.assessments.iter().cloned());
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
