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

fn options(passes: u32) -> Options {
    Options {
        passes,
        zero: false,
        verbose: false,
        force: true,
        kill_holders: false,
        allow_protected: false,
        quiet: true,
        verify: false,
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
        let mut opts = options(1);
        opts.verify = true;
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
        crate::fault::with_failure("fchmod", 1, libc::EACCES, || erase_path(&path, &options(1)))
            .unwrap_err();

    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    assert!(error.to_string().contains("could not restore permissions"));
    assert_eq!(fs::metadata(path).unwrap().len(), 8);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn final_zero_pass_is_verified_and_visible_through_retained_handle() {
    use std::io::Read;

    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "data.bin", &vec![0xab; 2_500_017]);
    let mut observer = fs::File::open(&path).unwrap();
    let mut opts = options(4);
    opts.zero = true;
    opts.verify = true;
    erase_path(&path, &opts).unwrap();
    assert!(!path.exists());
    let mut contents = Vec::new();
    observer.read_to_end(&mut contents).unwrap();
    assert_eq!(contents.len(), 2_500_017);
    assert!(contents.iter().all(|&byte| byte == 0));
}

#[cfg(unix)]
#[test]
fn readback_mismatch_restores_the_file_and_fails_the_erase() {
    use super::at::seam::{self, Stage};
    use std::io::Write;
    use std::os::unix::{ffi::OsStrExt, fs::PermissionsExt};

    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "verify.bin", b"data");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o400)).unwrap();
    let parent = dir.path().to_path_buf();
    let mut opts = options(2);
    opts.zero = true;
    opts.verify = true;
    seam::set(Stage::BeforeVerify, None, move |hidden| {
        let hidden = parent.join(std::ffi::OsStr::from_bytes(hidden.to_bytes()));
        fs::OpenOptions::new()
            .write(true)
            .open(hidden)
            .unwrap()
            .write_all(b"x")
            .unwrap();
    });

    let err = erase_path(&path, &opts).unwrap_err();

    assert!(err.to_string().contains("verify"), "{err}");
    assert_eq!(fs::read(&path).unwrap(), b"x\0\0\0");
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
    // another writer appends after the last pass, through the hidden name.
    seam::set(Stage::Written, None, move |hidden| {
        let hidden = parent.join(std::ffi::OsStr::from_bytes(hidden.to_bytes()));
        let mut file = fs::OpenOptions::new().append(true).open(hidden).unwrap();
        file.write_all(b" appended").unwrap();
    });

    let err = erase_path(&path, &options(1)).unwrap_err();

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
fn extra_zero_pass_preserves_the_requested_random_ending_before_it() {
    use super::Pattern;

    for requested in 1..=7 {
        let mut normal = options(requested);
        let patterns: Vec<_> = (0..requested).map(|pass| normal.pattern(pass)).collect();
        assert_eq!(patterns.last(), Some(&Pattern::Random));
        normal.passes += 1;
        normal.zero = true;
        for (pass, pattern) in patterns.iter().enumerate() {
            assert_eq!(normal.pattern(pass as u32), *pattern);
        }
        assert_eq!(normal.pattern(requested), Pattern::Zeros);
    }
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
        1,
        Box::new(Torn {
            memory: Memory::default(),
            room: 0,
            fail_cut: false,
            writes: Default::default(),
        }),
    );

    let result = super::erase_path(&tree, &options(1), &[], Some(&log));

    assert!(result.is_err());
    assert!(log.failed());
    // the first object was erased before its line failed; the other two were not touched.
    assert_eq!(fs::read_dir(&tree).unwrap().count(), 2);
}

#[test]
fn erase_removes_file_without_leaving_entries() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "secret.txt", b"secret");

    erase_path(&path, &options(2)).unwrap();

    assert!(!path.exists());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn erase_handles_empty_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_file(dir.path(), "empty.txt", b"");

    erase_path(&path, &options(1)).unwrap();

    assert!(!path.exists());
}

#[test]
fn erase_removes_directory_tree() {
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path().join("tree");
    fs::create_dir_all(tree.join("nested/deeper")).unwrap();
    write_file(&tree, "a.txt", b"a");
    write_file(&tree.join("nested/deeper"), "b.txt", b"b");

    erase_path(&tree, &options(1)).unwrap();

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

    erase_path(&tree, &options(1)).unwrap();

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

    erase_path(&tree, &options(1)).unwrap();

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

    erase_path(&tree, &options(1)).unwrap();

    assert!(!tree.exists());
}

#[cfg(unix)]
#[test]
fn symlink_is_removed_without_touching_target() {
    let dir = tempfile::tempdir().unwrap();
    let target = write_file(dir.path(), "target.txt", b"keep me");
    let link = dir.path().join("link.txt");
    std::os::unix::fs::symlink(&target, &link).unwrap();

    erase_path(&link, &options(1)).unwrap();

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

    erase_path(&tree, &options(1)).unwrap();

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

    let kept = super::erase_path(&tree, &options(1), &excludes, None).unwrap();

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
