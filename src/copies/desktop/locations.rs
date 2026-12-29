//! pin only the invoking user's home trash and the two trash locations at a mount root.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};

use super::{User, access::Directory};

pub(super) struct Root {
    pub(super) dir: Directory,
    pub(super) location: PathBuf,
    pub(super) base: PathBuf,
    pub(super) topdir: bool,
    pub(super) identity: (u64, u64),
}

#[derive(Default)]
pub(super) struct Locations {
    pub(super) roots: Vec<Root>,
    pub(super) incomplete: bool,
}

impl Locations {
    pub(super) fn home(user: &User) -> Self {
        let mut result = Self::default();
        let base = user.home.join(".local/share");
        let dir = Directory::open(&user.home, user.uid)
            .and_then(|home| home.private_tree(&[".local", "share", "Trash"]));
        result.add(dir, base.join("Trash"), &base, None);
        result
    }

    pub(super) fn volume(user: &User, mount: &Path, dev: u64) -> Self {
        let mut result = Self::default();
        let Ok(top) = Directory::open(mount, user.uid) else {
            result.incomplete = true;
            return result;
        };
        if !top.identity().is_ok_and(|(id, _)| id == dev) {
            result.incomplete = true;
            return result;
        }
        let uid = user.uid.to_string();
        let shared = top.shared_trash().and_then(|dir| {
            if dir.identity()?.0 != dev {
                return Err(io::ErrorKind::InvalidData.into());
            }
            dir.child(OsStr::new(&uid))
        });
        result.add(shared, mount.join(".Trash").join(&uid), mount, Some(dev));
        let personal = format!(".Trash-{uid}");
        result.add(
            top.child(OsStr::new(&personal)),
            mount.join(&personal),
            mount,
            Some(dev),
        );
        result
    }

    fn add(
        &mut self,
        dir: io::Result<Directory>,
        location: PathBuf,
        base: &Path,
        dev: Option<u64>,
    ) {
        let dir = match dir {
            Ok(dir) => dir,
            Err(error) => {
                self.incomplete |= error.kind() != io::ErrorKind::NotFound;
                return;
            }
        };
        let Ok(identity) = dir.identity() else {
            self.incomplete = true;
            return;
        };
        if dev.is_some_and(|id| id != identity.0) {
            self.incomplete = true;
            return;
        }
        self.roots.push(Root {
            dir,
            location,
            base: base.to_path_buf(),
            topdir: dev.is_some(),
            identity,
        });
    }

    /// the same trash may be exposed under multiple names on a volume.
    pub(super) fn unique(mut self, other: Self) -> Self {
        self.incomplete |= other.incomplete;
        self.roots.extend(other.roots);
        let mut seen = HashSet::new();
        self.roots.retain(|root| seen.insert(root.identity));
        self
    }
}
