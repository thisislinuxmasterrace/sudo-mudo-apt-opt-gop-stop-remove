use super::*;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileTypeExt, PermissionsExt, symlink};

fn mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

fn fixture() -> (tempfile::TempDir, Directory) {
    let temp = tempfile::tempdir().unwrap();
    mode(temp.path(), 0o700);
    let dir = Directory::open(temp.path(), nix::unistd::geteuid().as_raw()).unwrap();
    (temp, dir)
}

fn refused<T>(result: io::Result<T>) {
    assert_ne!(result.err().unwrap().kind(), io::ErrorKind::NotFound);
}

fn directory(path: &Path) {
    fs::create_dir(path).unwrap();
    mode(path, 0o700);
}

fn regular(path: &Path, bytes: &[u8]) {
    fs::write(path, bytes).unwrap();
    mode(path, 0o600);
}

#[test]
fn names_must_be_single_components() {
    let (temp, dir) = fixture();
    for name in ["", ".", "..", "a/b", "./a", "a/", "a/.", "../a", "a\0b"] {
        let name = OsStr::new(name);
        refused(dir.child(name));
        refused(dir.metadata(name));
        refused(dir.read(name, 100));
    }
    refused(dir.child(temp.path().as_os_str()));
    refused(dir.metadata(temp.path().as_os_str()));
    refused(dir.read(temp.path().as_os_str(), 100));
}

#[test]
fn only_absent_entries_count_as_missing() {
    let (temp, dir) = fixture();
    let missing = OsStr::new("missing");
    let absent = io::ErrorKind::NotFound;
    assert_eq!(dir.metadata(missing).unwrap_err().kind(), absent);
    assert_eq!(dir.read(missing, 10).unwrap_err().kind(), absent);
    assert_eq!(dir.child(missing).err().unwrap().kind(), absent);
    assert_eq!(dir.shared_trash().err().unwrap().kind(), absent);
    assert_eq!(
        Directory::open(&temp.path().join(missing), dir.uid)
            .err()
            .unwrap()
            .kind(),
        absent
    );
}

#[test]
fn bases_need_an_absolute_path_without_links_or_parent_steps() {
    let (temp, dir) = fixture();
    let base = temp.path();
    directory(&base.join("real"));
    directory(&base.join("real/info"));
    symlink("real", base.join("link")).unwrap();
    refused(Directory::open(Path::new("relative"), dir.uid));
    refused(Directory::open(&base.join("real/.."), dir.uid));
    refused(Directory::open(&base.join("link"), dir.uid));
    refused(Directory::open(&base.join("link/info"), dir.uid));
    refused(dir.child(OsStr::new("link")));
    assert!(dir.metadata(OsStr::new("link")).unwrap().is_symlink());
}

#[test]
fn an_absent_cache_differs_from_a_cache_below_a_writable_directory() {
    let (temp, home) = fixture();
    let parent = temp.path().join(".local");
    directory(&parent);
    mode(&parent, 0o775);
    let path = &[".local", "share", "Trash"];
    assert_eq!(
        home.private_tree(path).unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
    directory(&parent.join("share"));
    directory(&parent.join("share/Trash"));
    refused(home.private_tree(path));
    mode(&parent, 0o755);
    assert!(home.private_tree(path).is_ok());
}

#[test]
fn a_sticky_ancestor_is_allowed_but_private_directories_need_safe_modes() {
    let (temp, dir) = fixture();
    let ancestor = temp.path().join("store");
    let info = ancestor.join("info");
    directory(&ancestor);
    directory(&info);
    for mode_bits in [0o720, 0o702] {
        mode(&ancestor, mode_bits);
        refused(Directory::open(&info, dir.uid));
        refused(dir.child(OsStr::new("store")));
        mode(&ancestor, mode_bits | 0o1000);
        Directory::open(&info, dir.uid).unwrap();
        refused(dir.child(OsStr::new("store")));
    }
}

#[test]
fn shared_trash_needs_a_direct_sticky_directory() {
    let (temp, dir) = fixture();
    let trash = temp.path().join(".Trash");
    directory(&trash);
    refused(dir.shared_trash());
    mode(&trash, 0o1777);
    let name = dir.uid.to_string();
    directory(&trash.join(&name));
    let shared = dir.shared_trash().unwrap();
    shared.child(OsStr::new(&name)).unwrap();
    mode(&trash.join(&name), 0o777);
    refused(shared.child(OsStr::new(&name)));
    fs::rename(&trash, temp.path().join("real")).unwrap();
    symlink("real", &trash).unwrap();
    refused(dir.shared_trash());
}

#[test]
fn an_unrelated_uid_cannot_supply_a_private_directory_or_file() {
    let (temp, mut dir) = fixture();
    directory(&temp.path().join("info"));
    regular(&temp.path().join("metadata"), b"info");
    dir.uid ^= 1;
    refused(dir.child(OsStr::new("info")));
    refused(dir.read(OsStr::new("metadata"), 4));
}

#[test]
fn only_root_can_supply_another_users_base_or_shared_trash() {
    let (temp, mut dir) = fixture();
    let trash = temp.path().join(".Trash");
    directory(&trash);
    mode(&trash, 0o1777);
    let root_owned = dir.uid == 0;
    dir.uid ^= 1;
    assert_eq!(Directory::open(temp.path(), dir.uid).is_ok(), root_owned);
    assert_eq!(dir.shared_trash().is_ok(), root_owned);
}

#[test]
fn neither_links_nor_special_files_are_read() {
    let (temp, dir) = fixture();
    let base = temp.path();
    regular(&base.join("data"), b"data");
    symlink("data", base.join("link")).unwrap();
    symlink("absent", base.join("dangling")).unwrap();
    directory(&base.join("subdir"));
    nix::unistd::mkfifo(&base.join("fifo"), Mode::S_IRWXU).unwrap();
    assert!(
        dir.metadata(OsStr::new("fifo"))
            .unwrap()
            .file_type()
            .is_fifo()
    );
    for name in ["link", "dangling", "subdir", "fifo"] {
        refused(dir.read(OsStr::new(name), 100));
    }
    refused(dir.child(OsStr::new("data")));
    fs::hard_link(base.join("data"), base.join("second")).unwrap();
    refused(dir.read(OsStr::new("data"), 100));
    refused(dir.read(OsStr::new("second"), 100));
}

#[test]
fn reads_are_bounded_and_require_safe_permissions() {
    let (temp, dir) = fixture();
    let name = OsStr::from_bytes(b"info-\xff");
    let file = temp.path().join(name);
    regular(&file, b"data");
    assert_eq!(dir.read(name, 4).unwrap(), b"data");
    refused(dir.read(name, 3));
    for bits in [0o620, 0o602] {
        mode(&file, bits);
        refused(dir.read(name, 4));
    }
    regular(&file, b"");
    assert!(dir.read(name, 0).unwrap().is_empty());
}

#[test]
fn a_pinned_file_on_another_device_is_refused_before_reading() {
    let (temp, dir) = fixture();
    let Ok(other) = tempfile::tempdir_in("/dev/shm") else {
        return;
    };
    let name = OsStr::new("info");
    regular(&temp.path().join(name), b"old");
    let dev = dir.metadata(name).unwrap().dev();
    regular(&other.path().join(name), b"new");
    let parent = File::open(other.path()).unwrap();
    let handle = pin(&parent, name).unwrap();
    if handle.metadata().unwrap().dev() == dev {
        return;
    }
    assert_eq!(
        dir.read_pinned(name, &handle, 3).unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
}

#[test]
fn a_replaced_file_cannot_supply_stale_metadata() {
    let (temp, dir) = fixture();
    let name = OsStr::new("info");
    let file = temp.path().join(name);
    regular(&file, b"old");
    let handle = pin(&dir.file, name).unwrap();
    fs::rename(&file, temp.path().join("moved")).unwrap();
    regular(&file, b"new");
    refused(dir.read_pinned(name, &handle, 3));
    assert_eq!(dir.read(name, 3).unwrap(), b"new");
}

#[test]
fn a_directory_rename_does_not_redirect_a_listing_or_read() {
    let (temp, root) = fixture();
    let original = temp.path().join("info");
    let moved = temp.path().join("moved");
    directory(&original);
    regular(&original.join("item"), b"original");
    let dir = root.child(OsStr::new("info")).unwrap();
    let identity = dir.identity().unwrap();
    fs::rename(&original, &moved).unwrap();
    directory(&original);
    regular(&original.join("item"), b"other");
    regular(&original.join("new"), b"extra");

    let mut listing = dir.entries().unwrap();
    let name = listing.next().unwrap().unwrap().file_name();
    assert!(listing.next().is_none());
    assert_eq!(name, "item");
    assert_eq!(dir.metadata(&name).unwrap().len(), 8);
    assert_eq!(dir.read(&name, 8).unwrap(), b"original");
    assert_eq!(dir.identity().unwrap(), identity);
    let at = |name| root.child(OsStr::new(name)).unwrap().identity().unwrap();
    assert_eq!(at("moved"), identity);
    assert_ne!(at("info"), identity);
}
