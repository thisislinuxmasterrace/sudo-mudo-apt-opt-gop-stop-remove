//! the copies pass: the copies of known kinds of each command-line target, found once per target
//! before anything is printed. the ancestors of the target are read once (a git work tree, a sync
//! folder, a trash folder), editor backups are looked for next to a named file, the walk of a tree
//! gives the repositories and syncthing folders inside it and its cloud placeholders, git answers
//! for the index and the history, and the volume probes give the snapshots.
//! a copy that is found is a hint; finding none is not proof that there is none.

use std::path::{Path, PathBuf};

use super::not_checked::{CouldNotCheck, Found};
use super::target::TargetKind;
use crate::copies::git::Remote;
use crate::copies::sync::Provider;
use crate::preview::Summary;
use crate::storage::PlaceholderKind;

mod git;

pub(crate) use git::Pass;

/// what placeholder files mean for their data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CloudState {
    /// macos dataless files: nothing is local, only the names go.
    NoLocalData,
    /// windows offline or recall-on-access files: they may be downloaded first.
    MayRecall,
    /// windows cloud files shown as reparse points: the erase refuses them.
    #[cfg_attr(
        not(any(windows, test)),
        allow(dead_code, reason = "only windows refuses placeholders")
    )]
    Refused,
}

impl CloudState {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::NoLocalData => "no_local_data",
            Self::MayRecall => "may_recall",
            Self::Refused => "refused",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum KnownCopy {
    Git(GitCopy),
    /// a non-empty editor backup, swap or auto-save file next to a named file.
    EditorBackup {
        path: PathBuf,
    },
    Sync {
        root: PathBuf,
        provider: Provider,
    },
    /// the target is inside a trash folder; other trash folders may hold more.
    Trash {
        root: PathBuf,
    },
    Cloud {
        count: u64,
        state: CloudState,
    },
    /// files that share blocks with another file (a reflink copy, on xfs and ocfs2): the other
    /// file keeps the same bytes after the overwrite.
    #[cfg_attr(
        not(any(target_os = "linux", test)),
        allow(dead_code, reason = "read on linux only")
    )]
    SharedBlocks {
        count: u64,
    },
    /// snapshots of the volume, the btrfs subvolume or the zfs dataset; whether they hold this
    /// target is not known.
    Snapshots {
        tool: &'static str,
        scope: SnapshotScope,
        count: usize,
    },
}

/// a repository that holds the target's data, or one that is erased with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GitCopy {
    /// the work tree root, absolute.
    pub(crate) root: PathBuf,
    /// the target is the work tree or its `.git`, or holds the repository: the history goes with
    /// it, and only clones and remotes keep theirs. git is not asked then.
    pub(crate) erased_with_target: bool,
    /// in the index. `None` when git was not asked or could not tell, here and below.
    pub(crate) tracked: Option<bool>,
    /// only in the index: added, never committed.
    pub(crate) staged: Option<bool>,
    pub(crate) in_history: Option<bool>,
    pub(crate) remote: Remote,
    pub(crate) scope: GitScope,
}

/// what the git answer covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GitScope {
    File,
    /// a tree: the distinct paths under it that are tracked or in the history, `None` when unknown.
    Tree {
        files: Option<u64>,
    },
}

impl GitCopy {
    /// a repository that the erase removes with its history.
    pub(crate) fn erased(root: PathBuf, scope: GitScope) -> Self {
        Self {
            root,
            erased_with_target: true,
            tracked: None,
            staged: None,
            in_history: None,
            remote: Remote::Unknown,
            scope,
        }
    }

    fn fails(&self) -> bool {
        let files = matches!(self.scope, GitScope::Tree { files: Some(files) } if files > 0);
        !self.erased_with_target
            && (self.tracked == Some(true)
                || self.staged == Some(true)
                || self.in_history == Some(true)
                || files)
    }
}

/// what a snapshot count covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SnapshotScope {
    /// the apfs or ntfs volume.
    #[cfg_attr(
        target_os = "linux",
        allow(dead_code, reason = "linux counts per subvolume or dataset")
    )]
    Volume,
    /// the btrfs subvolume that holds the target.
    #[cfg_attr(
        not(target_os = "linux"),
        allow(dead_code, reason = "counted on linux only")
    )]
    Subvolume,
    /// the zfs dataset that holds the target.
    #[cfg_attr(
        not(target_os = "linux"),
        allow(dead_code, reason = "counted on linux only")
    )]
    Dataset,
}

impl SnapshotScope {
    /// the json `copies[].scope`.
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::Volume => "volume",
            Self::Subvolume => "subvolume",
            Self::Dataset => "dataset",
        }
    }
}

impl KnownCopy {
    /// the json `copies[].kind`, the same names `check --fail-on` will take.
    pub(crate) fn kind(&self) -> &'static str {
        match self {
            Self::Git(_) => "git",
            Self::EditorBackup { .. } => "editor_backup",
            Self::Sync { .. } => "sync",
            Self::Trash { .. } => "trash",
            Self::Cloud { .. } => "cloud",
            Self::SharedBlocks { .. } => "shared_blocks",
            Self::Snapshots { .. } => "snapshots",
        }
    }

    /// whether the copy is tied to the target itself: the kinds a check fails on by default. a
    /// repository erased with its history, snapshots of the volume and the trash are not.
    pub(crate) fn fails(&self) -> bool {
        match self {
            Self::Git(git) => git.fails(),
            Self::EditorBackup { .. }
            | Self::Sync { .. }
            | Self::Cloud { .. }
            | Self::SharedBlocks { .. } => true,
            Self::Trash { .. } | Self::Snapshots { .. } => false,
        }
    }
}

/// the detectors that gave a full answer for a target, for `no copies of known kinds found
/// (<these>)`. the trash and the snapshots are not detectors of copies tied to the target.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Detectors {
    /// no work tree above the target, or git answered for every repository in question.
    pub(crate) git: bool,
    /// named files only.
    pub(crate) editor_backups: bool,
    pub(crate) sync: bool,
    /// the walk reads placeholder flags (macos and windows).
    pub(crate) placeholders: bool,
    /// the walk read the shared blocks of every file (linux, on xfs and ocfs2).
    pub(crate) shared_blocks: bool,
}

impl Detectors {
    /// the names of the detectors that ran, in the card's order.
    pub(crate) fn names(self) -> Vec<&'static str> {
        [
            (self.git, "git"),
            (self.editor_backups, "editor backups"),
            (self.sync, "sync"),
            (self.placeholders, "placeholders"),
            (self.shared_blocks, "shared blocks"),
        ]
        .into_iter()
        .filter_map(|(ran, name)| ran.then_some(name))
        .collect()
    }
}

/// the copies of one target and the probes that gave no answer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct KnownCopies {
    pub(crate) copies: Vec<KnownCopy>,
    pub(crate) could_not_check: Vec<CouldNotCheck>,
    /// emacs locks next to a named file: the file is open in an editor. they hold no data, so they
    /// are not copies and never change the question; the card shows them only with `-v`, and the
    /// json document leaves them out.
    pub(crate) open_in_editor: Vec<PathBuf>,
    pub(crate) ran: Detectors,
}

impl KnownCopies {
    /// what the not-checked list depends on.
    pub(crate) fn found(&self) -> Found {
        Found {
            git: self
                .copies
                .iter()
                .any(|copy| matches!(copy, KnownCopy::Git(_))),
            sync: self
                .copies
                .iter()
                .any(|copy| matches!(copy, KnownCopy::Sync { .. })),
        }
    }

    fn could_not(&mut self, item: CouldNotCheck) {
        if !self.could_not_check.contains(&item) {
            self.could_not_check.push(item);
        }
    }
}

/// the copies of one validated target, with a pass of its own. a run looks at all its targets
/// with one `Pass`, so each repository has one time budget.
#[cfg(test)]
pub(crate) fn find(path: &Path, kind: TargetKind, summary: &Summary) -> KnownCopies {
    Pass::default().find(path, kind, summary)
}

impl Pass {
    /// looks for the copies of a validated target. a link is erased as a link: nothing is looked
    /// for behind it, and the volume it lives on is not probed.
    pub(crate) fn find(&mut self, path: &Path, kind: TargetKind, summary: &Summary) -> KnownCopies {
        let mut known = KnownCopies::default();
        if !matches!(kind, TargetKind::File | TargetKind::Dir) {
            return known;
        }
        let target = absolute(path);
        let dir = if kind == TargetKind::Dir {
            Some(target.as_path())
        } else {
            target.parent()
        };
        let resolved = Resolved::of(&target, kind);
        let real_dir = if kind == TargetKind::Dir {
            Some(resolved.real.as_path())
        } else {
            resolved.real.parent()
        };
        let ancestry = real_dir.map(crate::copies::ancestry).unwrap_or_default();
        self.add_git(
            &resolved,
            kind,
            ancestry.git.as_deref(),
            summary,
            &mut known,
        );
        add_sync(ancestry.sync, summary, &resolved, &mut known);
        if let Some(root) = ancestry.trash {
            known.copies.push(KnownCopy::Trash { root });
        }
        if kind == TargetKind::File
            && let (Some(dir), Some(name)) = (dir, target.file_name())
        {
            let files = crate::copies::editor_files(dir, name);
            known.copies.extend(
                files
                    .backups
                    .into_iter()
                    .map(|path| KnownCopy::EditorBackup { path }),
            );
            known.open_in_editor = files.locks;
            known.ran.editor_backups = true;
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
        if summary.refused_placeholders > 0 {
            known.copies.push(KnownCopy::Cloud {
                count: summary.refused_placeholders,
                state: CloudState::Refused,
            });
        }
        known.ran.placeholders = cfg!(any(target_os = "macos", windows));
        if summary.shared > 0 {
            known.copies.push(KnownCopy::SharedBlocks {
                count: summary.shared,
            });
        }
        if summary.shared_unknown > 0 {
            known.could_not(CouldNotCheck::SharedBlocks);
        }
        known.ran.shared_blocks = summary.shared_checked && summary.shared_unknown == 0;
        add_volume_snapshots(path, &mut known);
        known
    }
}

/// the sync folder above the target, and the syncthing folders inside a tree.
fn add_sync(
    above: Option<(PathBuf, Provider)>,
    summary: &Summary,
    resolved: &Resolved,
    known: &mut KnownCopies,
) {
    let mut roots = Vec::new();
    if let Some((root, provider)) = above {
        roots.push(root.clone());
        known.copies.push(KnownCopy::Sync { root, provider });
    }
    for marker in &summary.sync_markers {
        let root = resolved.walked(marker);
        if !roots.contains(&root) {
            roots.push(root.clone());
            known.copies.push(KnownCopy::Sync {
                root,
                provider: Provider::Syncthing,
            });
        }
    }
    known.ran.sync = true;
}

/// the target at its real place, as the copies pass names roots: a path inside a repository found
/// here is relative to the same root the pass found.
pub(crate) fn real_path(path: &Path, kind: TargetKind) -> PathBuf {
    Resolved::of(&absolute(path), kind).real
}

/// a relative path has no ancestors above the current directory, so a sync folder or git root
/// above it would be missed.
fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

/// a target at its real place: the git work tree, sync folder or trash it is in are found from
/// the real ancestors, so a link or `..` among the ancestors as given cannot hide them, and the
/// roots are named by their real path. a named file's own name is never followed.
#[derive(Debug)]
pub(super) struct Resolved {
    /// the absolute target as given.
    lexical: PathBuf,
    pub(super) real: PathBuf,
}

impl Resolved {
    fn of(target: &Path, kind: TargetKind) -> Self {
        let real = match (kind, target.parent(), target.file_name()) {
            (TargetKind::Dir, _, _) => real_dir(target),
            (_, Some(dir), Some(name)) => real_dir(dir).join(name),
            _ => target.to_path_buf(),
        };
        Self {
            lexical: target.to_path_buf(),
            real,
        }
    }

    /// a path the walk of the target met, moved onto the target's real path.
    pub(super) fn walked(&self, path: &Path) -> PathBuf {
        let path = absolute(path);
        match path.strip_prefix(&self.lexical) {
            Ok(rest) if rest.as_os_str().is_empty() => self.real.clone(),
            Ok(rest) => self.real.join(rest),
            Err(_) => path,
        }
    }
}

/// links resolved on unix. windows `absolute` already removes `..`; its resolved form would be a
/// `\\?\` path, so a link among the ancestors there is taken as given.
#[cfg(unix)]
fn real_dir(dir: &Path) -> PathBuf {
    std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf())
}

#[cfg(not(unix))]
fn real_dir(dir: &Path) -> PathBuf {
    dir.to_path_buf()
}

/// the snapshots of the volume, subvolume or dataset that holds `dir`, for the free-space card:
/// the blocks they hold are not free space. the volume probes must have been joined.
pub(crate) fn volume_snapshots(dir: &Path) -> KnownCopies {
    let mut known = KnownCopies::default();
    add_volume_snapshots(dir, &mut known);
    known
}

/// the volume's snapshot count, read with the volume details that every erase run turns on. an
/// answer of none adds nothing; no answer, whether the probe failed, timed out or printed too much,
/// is a check that could not run.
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
        Some(count) => known.copies.push(KnownCopy::Snapshots {
            tool,
            scope: SnapshotScope::Volume,
            count,
        }),
        None => known.could_not(unanswered),
    }
}

/// the btrfs or zfs snapshot count of the target's subvolume or dataset, from the run's probe.
#[cfg(target_os = "linux")]
fn add_volume_snapshots(path: &Path, known: &mut KnownCopies) {
    use crate::snapshots::tools::Tool;

    if !crate::storage::facts::volume_details() {
        return;
    }
    let Some(tool) = crate::storage::filesystem_name(path)
        .as_deref()
        .and_then(Tool::of)
    else {
        return;
    };
    add_tool_snapshots(
        tool,
        &crate::storage::facts::tool_snapshots(path, tool),
        known,
    );
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn add_volume_snapshots(_path: &Path, _known: &mut KnownCopies) {}

/// a count of none adds nothing. a probe without a count, because the tool is missing, failed,
/// timed out or printed more than its cap, is a check that could not run.
#[cfg(target_os = "linux")]
fn add_tool_snapshots(
    tool: crate::snapshots::tools::Tool,
    probe: &crate::snapshots::tools::Probe,
    known: &mut KnownCopies,
) {
    use crate::snapshots::tools::{Count, Tool};

    match probe {
        Ok(count) if count.count() == 0 => {}
        Ok(count) => known.copies.push(KnownCopy::Snapshots {
            tool: count.tool(),
            scope: match count {
                Count::Btrfs(_) => SnapshotScope::Subvolume,
                Count::Zfs { .. } => SnapshotScope::Dataset,
            },
            count: count.count(),
        }),
        Err(_) => known.could_not(match tool {
            Tool::Btrfs => CouldNotCheck::BtrfsSnapshots,
            Tool::Zfs => CouldNotCheck::ZfsSnapshots,
        }),
    }
}

#[cfg(test)]
mod tests;
