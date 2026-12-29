//! keep the tool on the selected subvolume or dataset even if the name changes.

use std::collections::HashMap;
use std::fs::File;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, PoisonError};

use nix::fcntl::{OFlag, open};
use nix::sys::stat::Mode;

use super::tools::Tool;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Identity {
    pub(crate) dev: u64,
    pub(crate) mount: u64,
    ino: u64,
}

// several targets share a count but each must still name its original file when the
// report reads that count. retain identities only for paths with a snapshot tool.
type Selections = HashMap<PathBuf, (Identity, Tool)>;
static SELECTED: LazyLock<Mutex<Selections>> = LazyLock::new(Mutex::default);

pub(crate) fn selected(path: &Path) -> Option<(Identity, Tool)> {
    SELECTED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(path)
        .copied()
}

pub(crate) struct Target {
    pub(crate) file: File,
    pub(crate) id: Identity,
}

impl Target {
    pub(crate) fn open(path: &Path) -> Option<Self> {
        let flags = OFlag::O_PATH | OFlag::O_CLOEXEC | OFlag::O_NOFOLLOW;
        let file = File::from(open(path, flags, Mode::empty()).ok()?);
        let meta = file.metadata().ok()?;
        if !meta.is_file() && !meta.is_dir() {
            return None;
        }
        let id = Identity {
            dev: meta.dev(),
            mount: crate::erase::mount_id(&file).ok()??,
            ino: meta.ino(),
        };
        Some(Self { file, id })
    }

    pub(crate) fn tool(&self) -> Option<Tool> {
        Tool::of(&crate::storage::opened_filesystem_name(&self.file)?)
    }

    pub(crate) fn remember(&self, path: &Path, tool: Tool) {
        SELECTED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(path.to_path_buf())
            .or_insert((self.id, tool));
    }

    pub(crate) fn still_at(&self, path: &Path) -> bool {
        Self::open(path).is_some_and(|current| current.id == self.id)
    }

    /// on btrfs a file and its parent share a subvolume unless the file is a mount.
    /// a different device number or mount rules out using that parent's root id.
    pub(super) fn directory(&self, path: &Path) -> Option<File> {
        if self.file.metadata().ok()?.is_dir() {
            return self.file.try_clone().ok();
        }
        let path = std::path::absolute(path).ok()?;
        let flags = OFlag::O_PATH | OFlag::O_CLOEXEC | OFlag::O_DIRECTORY;
        let parent = File::from(open(path.parent()?, flags, Mode::empty()).ok()?);
        if parent.metadata().ok()?.dev() != self.id.dev
            || crate::erase::mount_id(&parent).ok()?? != self.id.mount
        {
            return None;
        }
        Some(parent)
    }
}
