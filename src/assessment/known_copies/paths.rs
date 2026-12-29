//! resolve the target once for checks that match its real name and ancestors.

use super::{KnownCopies, KnownCopy, Path, PathBuf, Provider, Summary, TargetKind};

/// the sync folder above the target, and the syncthing folders inside a tree.
pub(super) fn add_sync(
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
pub(super) fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

/// a target at its real place: the git work tree, sync folder or trash it is in are found from
/// the real ancestors, so a link or `..` among the ancestors as given cannot hide them, and the
/// roots are named by their real path. a named file's own name is never followed.
#[derive(Debug)]
pub(super) struct Resolved {
    /// the absolute target as given.
    pub(super) lexical: PathBuf,
    pub(super) real: PathBuf,
    #[cfg(target_os = "linux")]
    pub(super) verified: bool,
}

impl Resolved {
    pub(super) fn of(target: &Path, kind: TargetKind) -> Self {
        let real = match (kind, target.parent(), target.file_name()) {
            (TargetKind::Dir, _, _) => resolve(target),
            (_, Some(dir), Some(name)) => resolve(dir).map(|path| path.join(name)),
            _ => None,
        };
        Self {
            lexical: target.to_path_buf(),
            #[cfg(target_os = "linux")]
            verified: real.is_some(),
            real: real.unwrap_or_else(|| target.to_path_buf()),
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
fn resolve(dir: &Path) -> Option<PathBuf> {
    std::fs::canonicalize(dir).ok()
}

#[cfg(not(unix))]
fn resolve(dir: &Path) -> Option<PathBuf> {
    Some(dir.to_path_buf())
}
