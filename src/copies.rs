//! look for possible copies without changing them. finding nothing cannot rule out other copies.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};

#[cfg(target_os = "linux")]
pub(crate) mod desktop;
pub(crate) mod git;
pub(crate) mod sync;

use sync::Provider;

/// top-level regular names in this user's trash on the selected volume.
/// bytes are file lengths, never an estimate of space that deletion would free.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct TrashUsage {
    pub(crate) files: u64,
    pub(crate) bytes: u64,
    pub(crate) incomplete: bool,
}

/// how many ancestors of a path are looked at.
const MAX_DEPTH: usize = 64;

/// targets in the same directory share the results of its ancestor lookups.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Ancestry {
    /// the nearest work tree root at or above the directory, unless the directory is inside a
    /// `.git` directory.
    pub(crate) git: Option<PathBuf>,
    pub(crate) sync: Option<(PathBuf, Provider)>,
    pub(crate) trash: Option<PathBuf>,
}

/// how many directories the cache holds.
const CACHE_LIMIT: usize = 256;

thread_local! {
    static CACHE: RefCell<HashMap<PathBuf, Ancestry>> = RefCell::new(HashMap::new());
}

/// the git work tree, sync folder and trash folder at or above `dir`, which must be absolute.
pub(crate) fn ancestry(dir: &Path) -> Ancestry {
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(ancestry) = cache.get(dir) {
            return ancestry.clone();
        }
        let ancestry = scan(dir);
        // keep the cache bounded even on long lists of unrelated targets.
        if cache.len() >= CACHE_LIMIT {
            cache.clear();
        }
        cache.insert(dir.to_path_buf(), ancestry.clone());
        ancestry
    })
}

fn scan(dir: &Path) -> Ancestry {
    let mut ancestry = Ancestry::default();
    // the files inside `.git` are the history itself, not a work tree that holds a copy.
    let mut inside_git_dir = false;
    for ancestor in dir.ancestors().take(MAX_DEPTH) {
        let name = ancestor
            .file_name()
            .map(|name| name.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if name == ".git" {
            inside_git_dir = true;
        }
        if ancestry.git.is_none() && fs::symlink_metadata(ancestor.join(".git")).is_ok() {
            ancestry.git = Some(ancestor.to_path_buf());
        }
        if ancestry.sync.is_none()
            && let Some(provider) = sync_root(ancestor)
        {
            ancestry.sync = Some((ancestor.to_path_buf(), provider));
        }
        if ancestry.trash.is_none() && is_trash(ancestor, &name) {
            ancestry.trash = Some(ancestor.to_path_buf());
        }
    }
    if inside_git_dir {
        ancestry.git = None;
    }
    ancestry
}

/// the provider of a folder that a sync client created (by its name, see `sync`), or of any
/// folder that holds a syncthing marker.
fn sync_root(path: &Path) -> Option<Provider> {
    let name = path.file_name()?;
    let parent = path.parent();
    let grandparent = parent.and_then(Path::parent).and_then(Path::file_name);
    sync::provider(name, parent.and_then(Path::file_name), grandparent).or_else(|| {
        fs::symlink_metadata(path.join(STFOLDER))
            .is_ok_and(|meta| meta.is_dir())
            .then_some(Provider::Syncthing)
    })
}

/// the marker directory that syncthing keeps at the root of each synced folder.
pub(crate) const STFOLDER: &str = ".stfolder";

/// the editor files next to a named file.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct EditorFiles {
    /// backups, swap and auto-save files that hold data: non-empty regular files.
    pub(crate) backups: Vec<PathBuf>,
    /// emacs lock links (`.#name`): the file is open in an editor; they hold no data.
    pub(crate) locks: Vec<PathBuf>,
}

/// the editor backups and locks of the file `name` in `dir`. nothing is followed: a link or an
/// empty file under a backup name holds no older content.
pub(crate) fn editor_files(dir: &Path, name: &OsStr) -> EditorFiles {
    let mut files = EditorFiles::default();
    for backup in backup_names(name) {
        let candidate = dir.join(&backup);
        let Ok(meta) = fs::symlink_metadata(&candidate) else {
            continue;
        };
        if is_lock_name(&backup, name) {
            files.locks.push(candidate);
        } else if meta.is_file() && meta.len() > 0 {
            files.backups.push(candidate);
        }
    }
    files
}

/// the editor backups in one directory listing that a walk already read, with no further lookup:
/// a non-empty regular file under a backup name of another regular file in the same listing.
/// `files` maps each regular file's name to its size. emacs locks hold no data. sorted by name.
pub(crate) fn backups_in_listing(files: &HashMap<OsString, u64>) -> Vec<OsString> {
    let mut found: Vec<OsString> = files
        .keys()
        .flat_map(|name| {
            backup_names(name)
                .into_iter()
                .filter(move |backup| !is_lock_name(backup, name))
        })
        .filter(|backup| files.get(backup).is_some_and(|len| *len > 0))
        .collect();
    found.sort();
    found.dedup();
    found
}

/// emacs names its lock of `name` `.#name`: a link on unix, a small file on windows, never data.
fn is_lock_name(candidate: &OsStr, name: &OsStr) -> bool {
    let mut lock = OsString::from(".#");
    lock.push(name);
    candidate == lock
}

/// the trash folders of freedesktop (`share/Trash`, `.Trash-<uid>`), macos (`.Trash`) and windows (`$Recycle.Bin`).
fn is_trash(path: &Path, lower_name: &str) -> bool {
    if lower_name == ".trash" || lower_name == "$recycle.bin" || lower_name.starts_with(".trash-") {
        return true;
    }
    lower_name == "trash"
        && path
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|parent| parent == "share")
}

/// names that vim, emacs and many editors give to a backup, swap or lock file of `name`.
fn backup_names(name: &OsStr) -> Vec<OsString> {
    let wrap = |prefix: &str, suffix: &str| {
        let mut wrapped = OsString::from(prefix);
        wrapped.push(name);
        wrapped.push(suffix);
        wrapped
    };
    vec![
        wrap("", "~"),
        wrap(".", ".swp"),
        wrap(".", ".swo"),
        wrap("", ".bak"),
        wrap("", ".orig"),
        wrap("#", "#"),
        wrap(".#", ""),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file_in(dir: &Path, name: &str) -> PathBuf {
        fs::create_dir_all(dir).unwrap();
        let file = dir.join(name);
        fs::write(&file, b"data").unwrap();
        file
    }

    #[test]
    fn git_work_tree_is_found_from_a_nested_file() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join(".git")).unwrap();
        let file = file_in(&root.path().join("a/b"), "secret");

        assert_eq!(
            ancestry(file.parent().unwrap()).git.as_deref(),
            Some(root.path())
        );
    }

    #[test]
    fn files_inside_the_git_directory_are_not_reported_as_a_work_tree_copy() {
        let root = tempfile::tempdir().unwrap();
        let file = file_in(&root.path().join(".git/objects"), "pack");

        assert!(ancestry(file.parent().unwrap()).git.is_none());
    }

    #[test]
    fn editor_backup_names_are_found_next_to_the_file() {
        let root = tempfile::tempdir().unwrap();
        let file = file_in(root.path(), "notes.txt");
        let backups = || editor_files(root.path(), file.file_name().unwrap()).backups;
        assert!(backups().is_empty());

        fs::write(root.path().join("notes.txt~"), b"old").unwrap();
        fs::write(root.path().join(".notes.txt.swp"), b"old").unwrap();

        assert_eq!(backups().len(), 2);
    }

    #[test]
    fn sync_and_trash_folders_are_found_by_name() {
        let root = tempfile::tempdir().unwrap();
        let synced = file_in(&root.path().join("Dropbox/docs"), "a");
        let trashed = file_in(&root.path().join("share/Trash/files"), "a");
        let other_trash = file_in(&root.path().join(".Trash-1000/files"), "a");
        let plain_trash = file_in(&root.path().join("Trash"), "a");

        assert!(ancestry(synced.parent().unwrap()).sync.is_some());
        assert!(ancestry(trashed.parent().unwrap()).trash.is_some());
        assert!(ancestry(other_trash.parent().unwrap()).trash.is_some());
        assert!(ancestry(plain_trash.parent().unwrap()).trash.is_none());
    }

    #[test]
    fn syncthing_marker_makes_a_sync_folder() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir_all(root.path().join("share/.stfolder")).unwrap();
        let file = file_in(&root.path().join("share/sub"), "a");

        assert!(ancestry(file.parent().unwrap()).sync.is_some());
    }

    #[test]
    fn only_non_empty_regular_files_are_editor_backups_and_a_lock_is_apart() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        file_in(dir, "notes.txt");
        fs::write(dir.join("notes.txt~"), b"older").unwrap();
        fs::write(dir.join("#notes.txt#"), b"auto-saved").unwrap();
        fs::write(dir.join("notes.txt.bak"), b"").unwrap();
        fs::create_dir(dir.join("notes.txt.orig")).unwrap();
        fs::write(dir.join(".#notes.txt"), b"ann@host.1234:1700000000").unwrap();

        let files = editor_files(dir, OsStr::new("notes.txt"));

        assert_eq!(
            files.backups,
            [dir.join("notes.txt~"), dir.join("#notes.txt#")]
        );
        assert_eq!(files.locks, [dir.join(".#notes.txt")]);
        assert_eq!(
            editor_files(dir, OsStr::new("other")),
            EditorFiles::default()
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_link_under_a_backup_name_is_not_a_backup_and_the_emacs_lock_link_is_a_lock() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let file = file_in(dir, "notes.txt");
        std::os::unix::fs::symlink(&file, dir.join("notes.txt~")).unwrap();
        std::os::unix::fs::symlink("ann@host.1234:1700000000", dir.join(".#notes.txt")).unwrap();

        let files = editor_files(dir, OsStr::new("notes.txt"));

        assert!(files.backups.is_empty(), "{files:?}");
        assert_eq!(files.locks, [dir.join(".#notes.txt")]);
    }

    #[test]
    fn macos_cloud_storage_roots_carry_their_provider() {
        let root = tempfile::tempdir().unwrap();
        let storage = root.path().join("Library/CloudStorage");
        let onedrive = file_in(&storage.join("OneDrive-Personal/docs"), "a");
        let google = file_in(&storage.join("GoogleDrive-ann@example.com/My Drive/x"), "a");
        let plain = file_in(&root.path().join("docs"), "a");
        let look_alike = file_in(&root.path().join("code/cloudstorage/src"), "lib.rs");
        let sync_of = |file: &Path| ancestry(file.parent().unwrap()).sync;

        assert_eq!(
            sync_of(&onedrive),
            Some((storage.join("OneDrive-Personal"), Provider::Onedrive))
        );
        assert_eq!(
            sync_of(&google),
            Some((
                storage.join("GoogleDrive-ann@example.com/My Drive"),
                Provider::GoogleDrive
            ))
        );
        assert_eq!(sync_of(&plain), None);
        assert_eq!(sync_of(&look_alike), None);
    }

    #[test]
    fn backups_in_a_listing_need_their_file_and_data() {
        let files: HashMap<OsString, u64> = [
            (".env", 4),
            (".env~", 4),
            ("#.env#", 2),
            (".#.env", 9),
            ("key.pem", 4),
            ("key.pem.bak", 0),
            ("lone~", 3),
            ("a", 1),
            ("a~", 1),
            ("a~~", 1),
        ]
        .into_iter()
        .map(|(name, len)| (OsString::from(name), len))
        .collect();
        // an empty backup holds no older content, a lock holds none, and a backup name without
        // its file in the listing is not taken.
        assert_eq!(
            backups_in_listing(&files),
            ["#.env#", ".env~", "a~", "a~~"].map(OsString::from)
        );
    }
}
