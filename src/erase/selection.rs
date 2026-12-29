//! the entries counted for confirmation. the first comparison covers every target before
//! any change. the walk checks again at each directory and entry since names can still move.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs::{self, Metadata};
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::document::{Code, Refusal};
use crate::log::Kind;

#[cfg(unix)]
type Id = (u64, u64);
#[cfg(windows)]
type Id = crate::platform::windows::FileId;

#[derive(Debug, PartialEq, Eq)]
struct Entry {
    id: Id,
    kind: Kind,
    size: u64,
    modified: Option<SystemTime>,
    #[cfg(unix)]
    changed: Option<(i64, i64)>,
    #[cfg(unix)]
    multiple_names: bool,
    children: usize,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Selection {
    /// a mount or depth boundary has a name but no authority to handle the entry.
    entries: HashMap<PathBuf, Option<Entry>>,
    beyond: u64,
    invalid: bool,
}

pub(crate) fn changed(rel: &Path) -> io::Error {
    let name = if rel.as_os_str().is_empty() {
        "the selected entry".to_owned()
    } else {
        crate::ui::shown(rel)
    };
    Refusal::new(
        Code::SelectionChanged,
        format!("{name} changed since the preview; review the remaining paths with -n"),
    )
    .into_io()
}

impl Entry {
    fn read(path: &Path, meta: &Metadata) -> io::Result<Self> {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        #[cfg(unix)]
        let id = {
            let _ = path;
            (meta.dev(), meta.ino())
        };
        #[cfg(windows)]
        let id = crate::platform::windows::file_id(path, false)?;
        let kind = if meta.is_symlink() {
            Kind::Link
        } else if crate::entry::is_unsupported_reparse(meta) {
            Kind::Other
        } else if meta.is_dir() {
            Kind::Dir
        } else if meta.is_file() {
            Kind::File
        } else {
            Kind::Other
        };
        let file = kind == Kind::File;
        Ok(Self {
            id,
            kind,
            size: if file { meta.len() } else { 0 },
            modified: if file { Some(meta.modified()?) } else { None },
            #[cfg(unix)]
            changed: file.then(|| (meta.ctime(), meta.ctime_nsec())),
            #[cfg(unix)]
            multiple_names: file && meta.nlink() > 1,
            children: 0,
        })
    }
}

impl Selection {
    fn insert(&mut self, rel: &Path, entry: Option<Entry>) {
        if let Some(parent) = rel.parent() {
            if let Some(Some(dir)) = self.entries.get_mut(parent) {
                dir.children += 1;
            } else {
                self.invalid = true;
            }
        }
        self.invalid |= self.entries.insert(rel.to_owned(), entry).is_some();
    }

    pub(crate) fn record(&mut self, rel: &Path, path: &Path, meta: &Metadata) {
        match Entry::read(path, meta) {
            Ok(entry) => self.insert(rel, Some(entry)),
            Err(_) => self.invalid = true,
        }
    }

    pub(crate) fn boundary(&mut self, rel: &Path, depth: bool) {
        self.beyond += u64::from(depth);
        self.insert(rel, None);
    }

    pub(crate) fn complete(&self, unreadable: u64, recursive: bool) -> bool {
        !self.invalid
            && unreadable == self.beyond
            && self
                .entry(Path::new(""))
                .is_ok_and(|root| recursive || root.kind != Kind::Dir)
    }

    fn entry(&self, rel: &Path) -> io::Result<&Entry> {
        self.entries
            .get(rel)
            .and_then(Option::as_ref)
            .ok_or_else(|| changed(rel))
    }

    pub(super) fn selected(&self, rel: &Path) -> bool {
        self.entry(rel).is_ok()
    }

    /// the size and timestamps of a directory may reflect changes to excluded children.
    /// compare its selected names instead. a changed file timestamp matters even if its
    /// replacement has the same length and the filesystem has reused its inode.
    pub(crate) fn verify(&self, root: &Path, excludes: &[String]) -> io::Result<()> {
        let mut pending = vec![PathBuf::new()];
        while let Some(rel) = pending.pop() {
            super::check_interrupted()?;
            let expected = self.entry(&rel)?;
            let path = if rel.as_os_str().is_empty() {
                root.to_owned()
            } else {
                root.join(&rel)
            };
            let meta = crate::entry::counted_metadata(&path).map_err(|_| changed(&rel))?;
            let mut now = Entry::read(&path, &meta).map_err(|_| changed(&rel))?;
            if now.id != expected.id || now.kind != expected.kind {
                return Err(changed(&rel));
            }
            if now.kind == Kind::Dir {
                let mut seen = HashSet::new();
                for child in fs::read_dir(&path).map_err(|_| changed(&rel))? {
                    super::check_interrupted()?;
                    let name = child.map_err(|_| changed(&rel))?.file_name();
                    let next = rel.join(&name);
                    if super::is_excluded(excludes, &next) {
                        continue;
                    }
                    if !seen.insert(name) {
                        return Err(changed(&next));
                    }
                    now.children += 1;
                    match self.entries.get(&next) {
                        Some(Some(_)) => pending.push(next),
                        Some(None) => {}
                        None => return Err(changed(&next)),
                    }
                }
            }
            if now != *expected {
                return Err(changed(&rel));
            }
        }
        Ok(())
    }

    pub(super) fn check_names(
        &self,
        rel: &Path,
        excludes: &[String],
        names: impl Iterator<Item = impl AsRef<OsStr>>,
    ) -> io::Result<()> {
        let mut seen = HashSet::new();
        for name in names {
            let child = rel.join(name.as_ref());
            if !super::is_excluded(excludes, &child)
                && (!self.entries.contains_key(&child) || !seen.insert(name.as_ref().to_owned()))
            {
                return Err(changed(&child));
            }
        }
        if seen.len() != self.entry(rel)?.children {
            return Err(changed(rel));
        }
        Ok(())
    }

    #[cfg(unix)]
    #[allow(clippy::unnecessary_cast)]
    pub(super) fn check_stat(
        &self,
        rel: &Path,
        st: &nix::sys::stat::FileStat,
        kind: Kind,
        size: u64,
    ) -> io::Result<()> {
        let expected = self.entry(rel)?;
        // removing one of several approved names changes ctime on the others.
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if kind == Kind::File
            && !expected.multiple_names
            && expected.changed != Some((st.st_ctime as i64, st.st_ctime_nsec as i64))
        {
            return Err(changed(rel));
        }
        if expected.id != (st.st_dev as u64, st.st_ino as u64)
            || expected.kind != kind
            || expected.size != size
        {
            return Err(changed(rel));
        }
        Ok(())
    }

    #[cfg(windows)]
    pub(super) fn check_windows(&self, rel: &Path, path: &Path, meta: &Metadata) -> io::Result<Id> {
        let expected = self.entry(rel)?;
        let now = Entry::read(path, meta).map_err(|_| changed(rel))?;
        if expected.id != now.id
            || expected.kind != now.kind
            || expected.size != now.size
            || expected.modified != now.modified
        {
            return Err(changed(rel));
        }
        Ok(expected.id)
    }
}

/// a vanished entry invalidates the plan. retain the system error for diagnostics.
pub(super) fn lookup_error(selection: Option<&Selection>, rel: &Path, err: io::Error) -> io::Error {
    if selection.is_some()
        && matches!(
            err.kind(),
            io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
        )
    {
        let change = changed(rel);
        let text = format!("{change}: {err}");
        super::context(change, text)
    } else {
        err
    }
}
