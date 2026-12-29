use super::*;

#[cfg(unix)]
#[test]
fn failed_signal_query_returns_invalid_before_installing_a_handler() {
    let result = crate::fault::with_failure("sigaction_query", 1, libc::EIO, start_interrupt_guard);
    assert_eq!(result.err(), Some(ExitCode::from(EXIT_STOPPED)));
}

#[test]
fn failed_log_open_returns_invalid_before_checking_its_location() {
    let dir = tempfile::tempdir().unwrap();
    let log_path = dir.path().join("erase.log");
    #[cfg(unix)]
    let denied = libc::EACCES;
    #[cfg(windows)]
    let denied = windows_sys::Win32::Foundation::ERROR_ACCESS_DENIED as i32;
    let result = crate::fault::with_failure("open", 1, denied, || {
        open_log(&log_path, &start(&[]), |_| {
            panic!("a failed open has no location")
        })
    });

    assert_eq!(result.err(), Some(ExitCode::from(EXIT_STOPPED)));
    assert!(!log_path.exists());
}

#[test]
fn open_log_removes_only_the_log_whose_location_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("target");
    std::fs::create_dir(&target).unwrap();
    let log_path = target.join("erase.log");
    let sentinel = target.join("keep");
    std::fs::write(&sentinel, b"keep this file").unwrap();
    #[cfg(unix)]
    let selected = [erase::Selected::open(&target).unwrap()];

    let check = |created: &log::Log| {
        created.check_open_location(
            std::slice::from_ref(&target),
            #[cfg(unix)]
            &selected,
        )
    };
    let mut rechecked = false;
    let targets = [target.clone()];
    let result = open_log(&log_path, &start(&targets), |created| {
        rechecked = true;
        assert!(log_path.is_file());
        let error = check(created).unwrap_err();
        assert!(
            error.text.contains("the log would be erased with"),
            "{error}"
        );
        assert_eq!(error.code, Code::LogInsideTarget);
        Err(error)
    });

    assert_eq!(result.err(), Some(ExitCode::from(EXIT_STOPPED)));
    assert!(rechecked);
    assert!(!log_path.exists());
    let accepted = dir.path().join("erase.log");
    drop(open_log(&accepted, &start(&targets), check).unwrap());
    assert!(accepted.is_file());
    assert_eq!(std::fs::read(&sentinel).unwrap(), b"keep this file");
    // the accepted log starts with its `start` record, and nothing else is written yet.
    let text = std::fs::read_to_string(&accepted).unwrap();
    assert_eq!(text.lines().count(), 1, "{text}");
    assert!(text.starts_with("{\"schema_version\":2,\"type\":\"start\","));
}

#[test]
fn a_log_that_cannot_take_its_start_record_is_removed() {
    let dir = tempfile::tempdir().unwrap();
    let log_path = dir.path().join("erase.log");
    // the first write of the new file fails, the way a full disk does.
    let result = crate::fault::with_failure("log_write", 1, disk_full(), || {
        open_log(&log_path, &start(&[]), |_| Ok(()))
    });

    assert_eq!(result.err(), Some(ExitCode::from(EXIT_STOPPED)));
    assert!(!log_path.exists());
}

fn start(paths: &[PathBuf]) -> log::Start<'_> {
    log::Start {
        mode: "erase",
        read_back: false,
        paths,
        volume: None,
    }
}

#[cfg(unix)]
fn disk_full() -> i32 {
    libc::ENOSPC
}

#[cfg(windows)]
fn disk_full() -> i32 {
    windows_sys::Win32::Foundation::ERROR_DISK_FULL as i32
}
