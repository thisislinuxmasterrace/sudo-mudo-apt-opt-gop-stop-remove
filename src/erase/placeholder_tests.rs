//! files with no local data through the whole erase: such a file loses only its name, and its log
//! entry says so, as does the entry of a hard-linked file that the override lets through.

use std::fs;
use std::io;
use std::path::Path;

use crate::log::Log;
use crate::log::test_support::Memory;

use super::Options;
use super::tests::{options, write_file};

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
    // the `started` line comes before it is known that the file has no local data.
    assert_eq!(text.lines().count(), 2, "{text}");
    assert!(
        text.lines()
            .next()
            .unwrap()
            .contains("\"type\":\"started\""),
        "{text}"
    );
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
    if !crate::test_privileges::running_as_root() {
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
    if !crate::test_privileges::running_as_root() {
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
