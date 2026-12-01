//! erase tests across the whole path: files, trees, links, read-only entries, excludes and log failures.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::log::Log;
use crate::log::test_support::{Memory, Torn};

use super::Options;

fn erase_path(path: &Path, opts: &Options) -> io::Result<()> {
    super::erase_path(path, opts, &[], None).map(|_| ())
}

fn options() -> Options {
    Options {
        verbose: false,
        force: true,
        kill_holders: false,
        allow_protected: false,
        quiet: true,
        read_back: false,
    }
}

pub(super) fn write_file(dir: &Path, name: &str, data: &[u8]) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, data).unwrap();
    path
}

#[cfg(unix)]
#[test]
fn syscall_failures_keep_the_selected_name_and_restore_its_permissions() {
    use std::os::unix::fs::PermissionsExt;

    let calls = [
        ("open", 1, true),
        ("fstatat", 1, true),
        ("openat", 1, true),
        #[cfg(target_os = "linux")]
        ("openat", 2, true),
        ("fstat", 1, true),
        ("fchmodat", 1, true),
        ("write", 1, true),
        ("fsync", 1, false),
        ("read", 1, false),
        ("unlinkat", 1, false),
        #[cfg(target_os = "linux")]
        ("statx", 1, true),
        #[cfg(target_os = "linux")]
        ("renameat2", 1, true),
    ];

    for (call, nth, intact) in calls {
        let dir = tempfile::tempdir().unwrap();
        let data = b"original contents";
        let path = write_file(dir.path(), "data", data);
        let mut opts = options();
        opts.read_back = true;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o400)).unwrap();

        let error = crate::fault::with_failure(call, nth, libc::EIO, || erase_path(&path, &opts))
            .unwrap_err();

        assert_eq!(
            error.kind(),
            io::Error::from_raw_os_error(libc::EIO).kind(),
            "{call}"
        );
        let metadata = fs::metadata(&path).unwrap();
        assert_eq!(metadata.len(), data.len() as u64, "{call}");
        assert_eq!(metadata.permissions().mode() & 0o777, 0o400, "{call}");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1, "{call}");
        if intact {
            assert_eq!(fs::read(&path).unwrap(), data, "{call}");
        }
    }
}

#[cfg(unix)]
#[test]
fn denied_permission_restoration_keeps_the_file_and_reports_the_error() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "data", b"original");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o400)).unwrap();
    let error =
        crate::fault::with_failure("fchmod", 1, libc::EACCES, || erase_path(&path, &options()))
            .unwrap_err();

    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    assert!(error.to_string().contains("could not restore permissions"));
    assert_eq!(fs::metadata(path).unwrap().len(), 8);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn the_read_back_pass_is_visible_through_a_retained_handle() {
    use std::io::Read;

    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "data.bin", &vec![0xab; 2_500_017]);
    let mut observer = fs::File::open(&path).unwrap();
    let mut opts = options();
    opts.read_back = true;
    erase_path(&path, &opts).unwrap();
    assert!(!path.exists());
    let mut contents = Vec::new();
    observer.read_to_end(&mut contents).unwrap();
    assert_eq!(contents.len(), 2_500_017);
    // every mib was written: none keeps the old bytes, none is a fixed pattern.
    for chunk in contents.chunks(1 << 20) {
        assert!(chunk.iter().any(|&byte| byte != 0xab));
        assert!(chunk.iter().any(|&byte| byte != chunk[0]));
    }
}

#[cfg(unix)]
#[test]
fn readback_mismatch_restores_the_file_and_fails_the_erase() {
    use super::at::seam::{self, Stage};
    use std::cell::Cell;
    use std::io::{Read, Seek, SeekFrom, Write};
    use std::os::unix::{ffi::OsStrExt, fs::PermissionsExt};
    use std::rc::Rc;

    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "verify.bin", b"data");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o400)).unwrap();
    let parent = dir.path().to_path_buf();
    let mut opts = options();
    opts.read_back = true;
    // another writer flips the first written byte, so it differs from what the pass wrote.
    let flipped = Rc::new(Cell::new(0u8));
    let seen = flipped.clone();
    seam::set(Stage::BeforeVerify, None, move |hidden| {
        let hidden = parent.join(std::ffi::OsStr::from_bytes(hidden.to_bytes()));
        let mut file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(hidden)
            .unwrap();
        let mut first = [0u8];
        file.read_exact(&mut first).unwrap();
        seen.set(!first[0]);
        file.seek(SeekFrom::Start(0)).unwrap();
        file.write_all(&[!first[0]]).unwrap();
    });

    let err = erase_path(&path, &opts).unwrap_err();

    assert!(err.to_string().contains("read-back"), "{err}");
    let kept = fs::read(&path).unwrap();
    assert_eq!(kept.len(), 4);
    assert_eq!(kept[0], flipped.get());
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o400
    );
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn file_that_grows_during_the_overwrite_is_kept_with_its_tail() {
    use super::at::seam::{self, Stage};
    use std::io::Write;
    use std::os::unix::ffi::OsStrExt;

    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "grow.bin", b"original data");
    let parent = dir.path().to_path_buf();
    // another writer appends after the pass, through the hidden name.
    seam::set(Stage::Written, None, move |hidden| {
        let hidden = parent.join(std::ffi::OsStr::from_bytes(hidden.to_bytes()));
        let mut file = fs::OpenOptions::new().append(true).open(hidden).unwrap();
        file.write_all(b" appended").unwrap();
    });

    let err = erase_path(&path, &options()).unwrap_err();

    assert!(
        err.to_string()
            .contains("the file changed size during the overwrite, the file is kept"),
        "{err}"
    );
    let contents = fs::read(&path).unwrap();
    assert_eq!(contents.len(), 22);
    assert!(contents.ends_with(b" appended"));
}

#[test]
fn erase_stops_after_a_log_line_cannot_be_written() {
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path().join("tree");
    fs::create_dir(&tree).unwrap();
    for name in ["a", "b", "c"] {
        write_file(&tree, name, b"data");
    }
    let log = Log::new(
        Path::new("erase.log"),
        Box::new(Torn {
            memory: Memory::default(),
            room: 0,
            fail_cut: false,
            writes: Default::default(),
        }),
    );

    let result = super::erase_path(&tree, &options(), &[], Some(&log));

    assert!(result.is_err());
    assert!(log.failed());
    // the first object was erased before its line failed; the other two were not touched.
    assert_eq!(fs::read_dir(&tree).unwrap().count(), 2);
}

/// erases `path` with the given fault armed and returns the log text.
#[cfg(unix)]
fn erase_logged_with_failure(
    path: &Path,
    call: &'static str,
    nth: usize,
    code: i32,
) -> (io::Result<bool>, String) {
    let memory = Memory::default();
    let log = Log::new(Path::new("erase.log"), Box::new(memory.clone()));
    let result = crate::fault::with_failure(call, nth, code, || {
        super::erase_path(path, &options(), &[], Some(&log))
    });
    (result, memory.text())
}

/// a file whose open descriptor reports no local data keeps its contents: only the name goes.
#[cfg(unix)]
#[test]
fn a_file_with_no_local_data_loses_only_its_name() {
    use std::io::Read;

    let dir = tempfile::tempdir().unwrap();
    let data = b"kept only by the provider";
    let path = write_file(dir.path(), "data", data);
    // a descriptor opened before the erase still reads the same bytes when nothing was written.
    let mut before = fs::File::open(&path).unwrap();
    super::take_placeholders();

    let (result, text) = erase_logged_with_failure(&path, "dataless", 1, 0);

    assert!(!result.unwrap());
    assert!(!path.exists());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    let mut read = Vec::new();
    before.read_to_end(&mut read).unwrap();
    assert_eq!(read, data);
    assert_eq!(super::take_placeholders(), 1);
    assert_eq!(text.lines().count(), 1, "{text}");
    assert!(text.contains("\"kind\":\"file\""), "{text}");
    assert!(text.contains(NAME_ONLY), "{text}");

    // inside a tree the directory is removed as usual and gets its own line.
    let tree = dir.path().join("tree");
    fs::create_dir(&tree).unwrap();
    write_file(&tree, "only", data);
    let (result, text) = erase_logged_with_failure(&tree, "dataless", 1, 0);
    assert!(!result.unwrap());
    assert!(!tree.exists());
    assert_eq!(super::take_placeholders(), 1);
    assert_eq!(
        text.matches("\"result\":\"removed\",\"overwritten\":false")
            .count(),
        2,
        "{text}"
    );
    assert_eq!(text.matches(NAME_ONLY).count(), 1, "{text}");

    // an ordinary file is overwritten and counts nothing.
    let plain = write_file(dir.path(), "plain", data);
    let memory = Memory::default();
    let log = Log::new(Path::new("erase.log"), Box::new(memory.clone()));
    assert!(!super::erase_path(&plain, &options(), &[], Some(&log)).unwrap());
    assert_eq!(super::take_placeholders(), 0);
    assert!(memory.text().contains(ERASED), "{}", memory.text());
}

/// the entry of a file with no local data: its name went and nothing was written.
#[cfg(unix)]
const NAME_ONLY: &str = "\"result\":\"removed\",\"overwritten\":false,\"read_back\":null,\"detail\":\"cloud_placeholder\"";
/// the entry of a file whose bytes were all written, without read-back.
#[cfg(unix)]
const ERASED: &str =
    "\"result\":\"erased\",\"overwritten\":true,\"read_back\":null,\"detail\":null";

/// under root, a hard-linked file with no local data that the override lets through still loses
/// only its name.
#[cfg(unix)]
#[test]
fn a_hard_linked_file_with_no_local_data_loses_only_its_name_under_the_override() {
    if !super::running_as_root() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "data", b"linked");
    fs::hard_link(&path, dir.path().join("other")).unwrap();
    let memory = Memory::default();
    let log = Log::new(Path::new("erase.log"), Box::new(memory.clone()));
    let opts = Options {
        allow_protected: true,
        ..options()
    };
    super::take_placeholders();

    let result = crate::fault::with_failure("dataless", 1, 0, || {
        super::erase_path(&path, &opts, &[], Some(&log))
    });

    assert!(!result.unwrap());
    assert!(!path.exists());
    assert_eq!(super::take_placeholders(), 1);
    let text = memory.text();
    assert!(text.contains(NAME_ONLY), "{text}");
}

/// under root, a hard-linked file that the override lets through says so in its entry.
#[cfg(unix)]
#[test]
fn a_hard_linked_file_erased_under_the_override_says_so() {
    if !super::running_as_root() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "data", b"linked");
    let other = dir.path().join("other");
    fs::hard_link(&path, &other).unwrap();
    let memory = Memory::default();
    let log = Log::new(Path::new("erase.log"), Box::new(memory.clone()));
    let opts = Options {
        allow_protected: true,
        ..options()
    };

    assert!(!super::erase_path(&path, &opts, &[], Some(&log)).unwrap());

    assert!(!path.exists());
    assert_ne!(fs::read(&other).unwrap(), b"linked");
    let text = memory.text();
    assert!(
        text.contains("\"result\":\"erased\",\"overwritten\":true,\"read_back\":null,\"detail\":\"hard_link_allowed\""),
        "{text}"
    );
}

/// runs `action` while every renamed entry reports the dataless flag, which only the kernel sets.
#[cfg(unix)]
fn with_dataless_flag<T>(action: impl FnOnce() -> T) -> T {
    struct Reset;

    impl Drop for Reset {
        fn drop(&mut self) {
            super::unix::FLAGGED.set(false);
        }
    }

    super::unix::FLAGGED.set(true);
    let _reset = Reset;
    action()
}

/// with materialization off, macos fails the open of a dataless file instead of downloading it.
#[cfg(unix)]
#[test]
fn a_dataless_open_failure_removes_only_the_name() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "data", b"evicted");
    super::take_placeholders();

    let (result, text) =
        with_dataless_flag(|| erase_logged_with_failure(&path, "openat", 1, libc::EDEADLK));

    assert!(!result.unwrap());
    assert!(!path.exists());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    assert_eq!(super::take_placeholders(), 1);
    assert!(text.contains(NAME_ONLY), "{text}");
}

/// when materialization cannot be turned off, a dataless file is kept instead of being downloaded and
/// overwritten; a file without the flag has its data locally and is erased as usual.
#[cfg(unix)]
#[test]
fn a_dataless_file_is_kept_when_materialization_stays_on() {
    let dir = tempfile::tempdir().unwrap();
    let data = b"kept only by the provider";
    let path = write_file(dir.path(), "data", data);
    super::take_placeholders();

    let (result, text) =
        with_dataless_flag(|| erase_logged_with_failure(&path, "setiopolicy_np", 1, 0));

    let err = result.unwrap_err();
    assert!(
        err.to_string()
            .contains("its download could not be turned off, the file is kept"),
        "{err}"
    );
    assert_eq!(fs::read(&path).unwrap(), data);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    assert_eq!(super::take_placeholders(), 0);
    assert!(text.contains(KEPT_UNWRITTEN), "{text}");
    assert!(!text.contains("cloud_placeholder"), "{text}");

    let (result, text) = erase_logged_with_failure(&path, "setiopolicy_np", 1, 0);
    assert!(!result.unwrap());
    assert!(!path.exists());
    assert!(text.contains(ERASED), "{text}");
}

/// the entry of a file that failed before or during its overwrite.
#[cfg(unix)]
const KEPT_UNWRITTEN: &str = "\"result\":\"failed\",\"overwritten\":null";

/// the same error on an entry without the dataless flag proves nothing: the file is kept.
#[cfg(unix)]
#[test]
fn an_unflagged_deadlock_error_keeps_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let data = b"local data";
    let path = write_file(dir.path(), "data", data);
    super::take_placeholders();

    let (result, text) = erase_logged_with_failure(&path, "openat", 1, libc::EDEADLK);

    let err = result.unwrap_err();
    assert!(err.to_string().ends_with(", the file is kept"), "{err}");
    assert_eq!(fs::read(&path).unwrap(), data);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    assert_eq!(super::take_placeholders(), 0);
    assert!(text.contains(KEPT_UNWRITTEN), "{text}");
    assert!(!text.contains("cloud_placeholder"), "{text}");
}

/// elsewhere the same error is an ordinary failure that keeps the file.
#[cfg(target_os = "linux")]
#[test]
fn a_deadlock_error_on_linux_keeps_the_file() {
    for nth in [1, 2] {
        let dir = tempfile::tempdir().unwrap();
        let data = b"local data";
        let path = write_file(dir.path(), "data", data);
        super::take_placeholders();

        let (result, text) = erase_logged_with_failure(&path, "openat", nth, libc::EDEADLK);

        assert!(result.is_err(), "{nth}");
        assert_eq!(fs::read(&path).unwrap(), data, "{nth}");
        assert_eq!(super::take_placeholders(), 0, "{nth}");
        assert!(!text.contains("cloud_placeholder"), "{text}");
    }
}

#[test]
fn erase_removes_file_without_leaving_entries() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "secret.txt", b"secret");

    erase_path(&path, &options()).unwrap();

    assert!(!path.exists());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn erase_handles_empty_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "empty.txt", b"");

    erase_path(&path, &options()).unwrap();

    assert!(!path.exists());
}

#[test]
fn erase_removes_directory_tree() {
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path().join("tree");
    fs::create_dir_all(tree.join("nested/deeper")).unwrap();
    write_file(&tree, "a.txt", b"a");
    write_file(&tree.join("nested/deeper"), "b.txt", b"b");

    erase_path(&tree, &options()).unwrap();

    assert!(!tree.exists());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn erase_removes_read_only_file_and_directory() {
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path().join("tree");
    fs::create_dir(&tree).unwrap();
    let file = write_file(&tree, "locked.txt", b"data");

    let mut perms = fs::metadata(&file).unwrap().permissions();
    perms.set_readonly(true);
    fs::set_permissions(&file, perms).unwrap();
    let mut perms = fs::metadata(&tree).unwrap().permissions();
    perms.set_readonly(true);
    fs::set_permissions(&tree, perms).unwrap();

    erase_path(&tree, &options()).unwrap();

    assert!(!tree.exists());
}

#[cfg(unix)]
#[test]
fn erase_removes_nested_read_only_directory() {
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path().join("tree");
    let nested = tree.join("nested");
    fs::create_dir_all(&nested).unwrap();
    write_file(&nested, "data.txt", b"data");
    let mut perms = fs::metadata(&nested).unwrap().permissions();
    perms.set_readonly(true);
    fs::set_permissions(&nested, perms).unwrap();

    erase_path(&tree, &options()).unwrap();

    assert!(!tree.exists());
}

#[cfg(unix)]
#[test]
fn erase_removes_mode_000_file_and_directory() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path().join("tree");
    let nested = tree.join("nested");
    fs::create_dir_all(&nested).unwrap();
    let file = write_file(&nested, "data.txt", b"data");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).unwrap();
    fs::set_permissions(&nested, fs::Permissions::from_mode(0o000)).unwrap();
    fs::set_permissions(&tree, fs::Permissions::from_mode(0o000)).unwrap();

    erase_path(&tree, &options()).unwrap();

    assert!(!tree.exists());
}

#[cfg(unix)]
#[test]
fn symlink_is_removed_without_touching_target() {
    let dir = tempfile::tempdir().unwrap();
    let target = write_file(dir.path(), "target.txt", b"keep me");
    let link = dir.path().join("link.txt");
    std::os::unix::fs::symlink(&target, &link).unwrap();

    erase_path(&link, &options()).unwrap();

    assert!(!link.exists());
    assert_eq!(fs::read(&target).unwrap(), b"keep me");
}

#[cfg(unix)]
#[test]
fn symlink_inside_tree_does_not_erase_outside_target() {
    let outside = tempfile::tempdir().unwrap();
    let outside_file = write_file(outside.path(), "outside.txt", b"keep me");

    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path().join("tree");
    fs::create_dir(&tree).unwrap();
    std::os::unix::fs::symlink(outside.path(), tree.join("link")).unwrap();

    erase_path(&tree, &options()).unwrap();

    assert!(!tree.exists());
    assert_eq!(fs::read(&outside_file).unwrap(), b"keep me");
}

#[test]
fn excluded_directory_is_skipped_with_its_contents() {
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path().join("tree");
    let skipped = tree.join("skip");
    fs::create_dir_all(&skipped).unwrap();
    let inside = write_file(&skipped, "inside.txt", b"keep me");
    let erased = write_file(&tree, "gone.txt", b"gone");
    let excludes = ["skip".to_owned()];
    #[cfg(unix)]
    fs::set_permissions(&tree, fs::Permissions::from_mode(0o500)).unwrap();

    let kept = super::erase_path(&tree, &options(), &excludes, None).unwrap();

    assert!(kept);
    assert_eq!(fs::read(&inside).unwrap(), b"keep me");
    assert!(!erased.exists());
    assert!(tree.exists());
    #[cfg(unix)]
    {
        let mode = fs::metadata(&tree).unwrap().permissions().mode() & 0o777;
        fs::set_permissions(&tree, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(mode, 0o500);
    }
}
