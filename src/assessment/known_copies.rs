//! the copies of known kinds found for one command-line target, from what the 0.3 search already
//! reports: a git work tree, a sync folder or a trash folder above it, editor backups next to a named
//! file, the cloud placeholders its walk counted, and the volume's local snapshots or shadow copies.
//! a copy that is found is a hint; finding none is not proof that there is none.

use std::path::{Path, PathBuf};

use super::not_checked::{CouldNotCheck, Found};
use super::target::TargetKind;
use crate::preview::Summary;
use crate::storage::PlaceholderKind;

/// what placeholder files mean for their data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CloudState {
    /// macos dataless files: nothing is local, only the names go.
    NoLocalData,
    /// windows offline or recall-on-access files: they may be downloaded first.
    MayRecall,
}

impl CloudState {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::NoLocalData => "no_local_data",
            Self::MayRecall => "may_recall",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum KnownCopy {
    /// the target is inside a git work tree, or is one.
    Git {
        root: PathBuf,
        /// the target is the work tree itself, so its `.git` goes with it.
        erased_with_target: bool,
    },
    /// an editor backup, swap or lock file next to a named file.
    EditorBackup {
        path: PathBuf,
    },
    Sync {
        root: PathBuf,
    },
    /// the target is inside a trash folder; other trash folders may hold more.
    Trash {
        root: PathBuf,
    },
    Cloud {
        count: u64,
        state: CloudState,
    },
    /// snapshots of the whole volume; whether they hold this target is not known.
    #[cfg_attr(
        not(any(target_os = "macos", windows)),
        allow(dead_code, reason = "linux snapshots are probed only by --explain")
    )]
    Snapshots {
        tool: &'static str,
        count: usize,
    },
}

impl KnownCopy {
    /// the json `copies[].kind`, the same names `check --fail-on` will take.
    pub(crate) fn kind(&self) -> &'static str {
        match self {
            Self::Git { .. } => "git",
            Self::EditorBackup { .. } => "editor_backup",
            Self::Sync { .. } => "sync",
            Self::Trash { .. } => "trash",
            Self::Cloud { .. } => "cloud",
            Self::Snapshots { .. } => "snapshots",
        }
    }

    /// whether the copy is tied to the target itself: the kinds a check fails on by default. a
    /// repository erased with its history, snapshots of the volume and the trash are not.
    pub(crate) fn fails(&self) -> bool {
        match self {
            Self::Git {
                erased_with_target, ..
            } => !erased_with_target,
            Self::EditorBackup { .. } | Self::Sync { .. } | Self::Cloud { .. } => true,
            Self::Trash { .. } | Self::Snapshots { .. } => false,
        }
    }
}

/// the copies of one target and the probes that gave no answer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct KnownCopies {
    pub(crate) copies: Vec<KnownCopy>,
    pub(crate) could_not_check: Vec<CouldNotCheck>,
}

impl KnownCopies {
    /// what the not-checked list depends on.
    pub(crate) fn found(&self) -> Found {
        Found {
            git: self
                .copies
                .iter()
                .any(|copy| matches!(copy, KnownCopy::Git { .. })),
            sync: self
                .copies
                .iter()
                .any(|copy| matches!(copy, KnownCopy::Sync { .. })),
        }
    }
}

/// looks for the copies of a validated target. a link is erased as a link: nothing is looked for
/// behind it, and the volume it lives on is not probed.
pub(crate) fn find(path: &Path, kind: TargetKind, summary: &Summary) -> KnownCopies {
    let mut known = KnownCopies::default();
    if !matches!(kind, TargetKind::File | TargetKind::Dir) {
        return known;
    }
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        known.copies.extend(
            crate::copies::find(path, &meta)
                .into_iter()
                .map(|found| from_search(found, &absolute, kind)),
        );
    }
    if summary.placeholders > 0 {
        known.copies.push(KnownCopy::Cloud {
            count: summary.placeholders,
            state: match crate::storage::placeholder_kind() {
                PlaceholderKind::NoLocalData => CloudState::NoLocalData,
                PlaceholderKind::MayRecall => CloudState::MayRecall,
            },
        });
    }
    add_volume_snapshots(path, &mut known);
    known
}

fn from_search(found: crate::copies::Found, target: &Path, kind: TargetKind) -> KnownCopy {
    use crate::copies::Kind;

    match found.kind {
        Kind::GitWorkTree => KnownCopy::Git {
            erased_with_target: kind == TargetKind::Dir && found.path == target,
            root: found.path,
        },
        Kind::EditorBackup => KnownCopy::EditorBackup { path: found.path },
        Kind::SyncFolder => KnownCopy::Sync { root: found.path },
        Kind::Trash => KnownCopy::Trash { root: found.path },
    }
}

/// the volume's snapshot count, read only with the volume details that json and logs turn on. an
/// answer of none adds nothing; no answer is a check that could not run.
#[cfg(any(target_os = "macos", windows))]
fn add_volume_snapshots(path: &Path, known: &mut KnownCopies) {
    if !crate::storage::facts::volume_details() {
        return;
    }
    #[cfg(target_os = "macos")]
    let (tool, unanswered) = ("tmutil", CouldNotCheck::LocalSnapshots);
    #[cfg(windows)]
    let (tool, unanswered) = ("vss", CouldNotCheck::ShadowCopies);
    match crate::storage::facts::volume_at(path).view().snapshots {
        Some(0) => {}
        Some(count) => known.copies.push(KnownCopy::Snapshots { tool, count }),
        None => known.could_not_check.push(unanswered),
    }
}

/// linux snapshot probes (btrfs, zfs) run only for `--explain` so far.
#[cfg(not(any(target_os = "macos", windows)))]
fn add_volume_snapshots(_path: &Path, _known: &mut KnownCopies) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_in_a_work_tree_with_a_backup_finds_both() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        let file = dir.path().join("secret.txt");
        std::fs::write(&file, b"x").unwrap();
        std::fs::write(dir.path().join("secret.txt~"), b"older").unwrap();
        let known = find(&file, TargetKind::File, &Summary::default());
        let root = std::path::absolute(dir.path()).unwrap();
        assert!(known.copies.contains(&KnownCopy::Git {
            root: root.clone(),
            erased_with_target: false,
        }));
        assert!(known.copies.contains(&KnownCopy::EditorBackup {
            path: root.join("secret.txt~"),
        }));
        assert!(known.copies.iter().all(KnownCopy::fails));
        assert_eq!(
            known.found(),
            Found {
                git: true,
                sync: false
            }
        );
    }

    #[test]
    fn a_work_tree_erased_whole_takes_its_history_and_does_not_fail() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        let known = find(dir.path(), TargetKind::Dir, &Summary::default());
        let git = known
            .copies
            .iter()
            .find(|copy| copy.kind() == "git")
            .unwrap();
        assert!(matches!(
            git,
            KnownCopy::Git {
                erased_with_target: true,
                ..
            }
        ));
        assert!(!git.fails());
    }

    #[test]
    fn counted_placeholders_are_a_cloud_copy_and_links_get_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let summary = Summary {
            files: 3,
            placeholders: 2,
            ..Summary::default()
        };
        let known = find(dir.path(), TargetKind::Dir, &summary);
        assert!(
            known
                .copies
                .iter()
                .any(|copy| matches!(copy, KnownCopy::Cloud { count: 2, .. }))
        );
        assert_eq!(
            find(dir.path(), TargetKind::Link, &summary),
            KnownCopies::default()
        );
    }
}
