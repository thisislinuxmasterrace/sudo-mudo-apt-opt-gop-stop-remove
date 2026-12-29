//! protection checks against the entries and ancestors actually opened by unix operations.

use std::fs::File;
use std::io;
use std::sync::OnceLock;

use nix::sys::stat::{FileStat, SFlag, fstat};

use crate::document::{Code, Refusal};

fn same(a: &FileStat, b: &FileStat) -> bool {
    a.st_dev == b.st_dev && a.st_ino == b.st_ino
}

/// checks the selected entry and the parent chain without resolving the user's path again.
pub(crate) fn check_entry(parent: &File, entry: &FileStat, allow: bool) -> io::Result<()> {
    let directory = SFlag::from_bits_truncate(entry.st_mode) & SFlag::S_IFMT == SFlag::S_IFDIR;
    check(parent, directory.then_some(entry), allow, true)
}

pub(crate) fn check_wipe(dir: &File, allow: bool) -> io::Result<()> {
    check(dir, Some(&fstat(dir)?), allow, false)
}

/// checks an entry reached inside a walk by its own identity only, without walking its ancestors.
///
/// this equals `check_entry` for every entry below the walk's start. the start went through the full
/// check: no ancestor of it is a protected subtree root. every directory the walk entered below it
/// was compared with all protected identities (subtree roots, exact roots, homes) before it was
/// entered, so none of its ancestors is a subtree root either. that is all the ancestor walk looks for.
/// the filesystem-root refusal needs no repeat: a root of a filesystem is a mount point, and the walk
/// does not cross those. the one case this does not see is a directory that is already inside the
/// walk being moved under a protected subtree afterwards, which needs write access there.
pub(crate) fn check_walk_entry(entry: &FileStat, allow: bool) -> io::Result<()> {
    let directory = SFlag::from_bits_truncate(entry.st_mode) & SFlag::S_IFMT == SFlag::S_IFDIR;
    if directory {
        refuse_protected_identity(entry, allow, true)
    } else {
        Ok(())
    }
}

struct Protected {
    subtree: Vec<FileStat>,
    exact: Vec<FileStat>,
    /// roots that only erasing protects: `free-space` adds files there and removes none.
    erase_subtree: Vec<FileStat>,
    erase_exact: Vec<FileStat>,
    homes: Vec<FileStat>,
}

fn identities(roots: Vec<std::path::PathBuf>) -> Vec<FileStat> {
    roots
        .iter()
        .filter_map(|path| nix::sys::stat::stat(path).ok())
        .collect()
}

fn protected() -> &'static Protected {
    static ROOTS: OnceLock<Protected> = OnceLock::new();
    ROOTS.get_or_init(|| Protected {
        subtree: identities(super::protected_roots()),
        exact: identities(super::exact_roots()),
        erase_subtree: identities(super::erase_only_subtree_roots()),
        erase_exact: identities(super::erase_only_exact_roots()),
        homes: [std::env::home_dir(), crate::invocation::sudo_home()]
            .into_iter()
            .flatten()
            .filter_map(|path| nix::sys::stat::stat(&path).ok())
            .collect(),
    })
}

fn protected_entries(erase: bool) -> impl Iterator<Item = &'static FileStat> {
    let Protected {
        subtree,
        exact,
        erase_subtree,
        erase_exact,
        homes,
    } = protected();
    subtree.iter().chain(exact).chain(
        erase_subtree
            .iter()
            .chain(erase_exact)
            .chain(homes)
            .filter(move |_| erase),
    )
}

/// the preview may count a copy below a protected directory that the
/// erase will refuse to enter. that copy still needs a warning.
#[cfg(target_os = "linux")]
pub(crate) fn protected_directory(meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    protected_entries(true).any(|root| meta.dev() == root.st_dev && meta.ino() == root.st_ino)
}

/// refuses a directory that is one of the protected roots or homes. `erase` adds the roots and
/// homes that only erasing protects.
fn refuse_protected_identity(entry: &FileStat, allow: bool, erase: bool) -> io::Result<()> {
    if !allow && protected_entries(erase).any(|root| same(entry, root)) {
        return Err(protected_refusal());
    }
    Ok(())
}

fn protected_refusal() -> io::Error {
    Refusal::new(
        Code::ProtectedPath,
        "refusing to change a protected system path (--i-know-what-i-am-doing allows it)",
    )
    .into_io()
}

fn check(parent: &File, entry: Option<&FileStat>, allow: bool, erase: bool) -> io::Result<()> {
    if let Some(entry) = entry {
        refuse_protected_identity(entry, allow, erase)?;
    }
    let Protected {
        subtree,
        erase_subtree,
        ..
    } = protected();
    let mut dir = parent.try_clone()?;
    // bound ancestry traversal too; a failed or changing chain must never grant permission.
    for _ in 0..4096 {
        let here = fstat(&dir)?;
        let up = crate::platform::unix::open_parent(&dir)?;
        let above = fstat(&up)?;
        if same(&here, &above) {
            if entry.is_some_and(|entry| same(entry, &here)) {
                return Err(Refusal::new(
                    Code::FilesystemRoot,
                    "refusing to change a filesystem root",
                )
                .into_io());
            }
            return Ok(());
        }
        if !allow
            && subtree
                .iter()
                .chain(erase_subtree.iter().filter(|_| erase))
                .any(|root| same(&here, root))
        {
            return Err(protected_refusal());
        }
        dir = up;
    }
    Err(io::Error::other(
        "could not establish the opened directory's ancestors",
    ))
}
