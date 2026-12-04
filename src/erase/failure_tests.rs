//! the overwrite of one file through the whole erase: a failed call or a failed read-back keeps the
//! file under its name with its permissions, a writer that appends meanwhile keeps it with its tail,
//! and a retained handle sees the pass.

use std::fs;
use std::io;

use super::tests::{erase_path, options, write_file};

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
