use super::super::locked::erase_locked_with;
use super::super::tests::{holder, set_readonly};
use super::*;
use crate::document::Code;
use std::fs::OpenOptions;
use std::io::Write;

#[test]
fn read_only_restore_failure_keeps_the_original_error_kind() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("file");
    fs::write(&path, b"data").unwrap();
    let keep = ReadOnly {
        cleared: Some(windows::open_entry(&path).unwrap()),
        expected: None,
    };

    let err = keep
        .restore_after::<()>(Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "interrupted",
        )))
        .unwrap_err();

    assert_eq!(err.kind(), io::ErrorKind::Interrupted);
    assert!(
        err.to_string()
            .contains("could not restore the read-only flag")
    );
}

fn kept(path: &Path) -> ReadOnly {
    ReadOnly::clear(path).unwrap()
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

#[test]
fn access_denied_never_closes_a_listed_holder() {
    let mut opts = options();
    opts.kill_holders = true;
    for code in [5, 32, 33] {
        let mut closed = false;
        let err = erase_locked_with(
            Path::new("held"),
            &opts,
            io::Error::from_raw_os_error(code),
            Ok(vec![holder()]),
            |_| {
                closed = true;
                Err(io::Error::other("test stopped before retry"))
            },
            &mut ReadOnly {
                cleared: None,
                expected: None,
            },
        )
        .unwrap_err();
        assert_eq!(closed, matches!(code, 32 | 33));
        if code == 5 {
            assert_eq!(err.raw_os_error(), Some(5));
            assert!(!err.to_string().contains("locked"));
        }
    }
}

#[test]
fn a_same_length_save_during_holder_shutdown_keeps_the_new_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("selected");
    fs::write(&path, b"data").unwrap();
    let id = windows::file_id(&path, false).unwrap();
    let modified = fs::metadata(&path).unwrap().modified().unwrap();
    let mut keep = ReadOnly::for_file(&path, Some((id, 4, modified))).unwrap();
    let mut opts = options();
    opts.kill_holders = true;
    let err = erase_locked_with(
        &path,
        &opts,
        io::Error::from_raw_os_error(32),
        Ok(vec![holder()]),
        |_| {
            fs::write(&path, b"save")?;
            fs::OpenOptions::new()
                .write(true)
                .open(&path)?
                .set_modified(modified + std::time::Duration::from_secs(10))
        },
        &mut keep,
    )
    .unwrap_err();
    assert_eq!(Code::of_io(&err, Code::Io), Code::SelectionChanged);
    assert_eq!(fs::read(path).unwrap(), b"save");
}

#[test]
fn a_changed_file_is_kept_before_attribute_changes_and_after_a_lock_retry() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("selected");
    let other = dir.path().join("other");
    fs::write(&path, b"data").unwrap();
    fs::write(&other, b"kept").unwrap();
    let id = windows::file_id(&path, false).unwrap();
    let other_id = windows::file_id(&other, false).unwrap();
    let mut opts = options();
    opts.kill_holders = true;
    set_readonly(&other, true);
    let err = erase_file(
        &other,
        &opts,
        Some((id, 4, fs::metadata(&path).unwrap().modified().unwrap())),
    )
    .unwrap_err();
    assert_eq!(Code::of_io(&err, Code::Io), Code::SelectionChanged);
    assert!(fs::metadata(&other).unwrap().permissions().readonly());
    set_readonly(&other, false);
    assert_eq!(fs::read(&other).unwrap(), b"kept");

    for replace in [false, true] {
        fs::write(&path, b"data").unwrap();
        let id = windows::file_id(&path, false).unwrap();
        let mut keep = ReadOnly::for_file(
            &path,
            Some((id, 4, fs::metadata(&path).unwrap().modified().unwrap())),
        )
        .unwrap();
        let result = erase_locked_with(
            &path,
            &opts,
            io::Error::from_raw_os_error(32),
            Ok(vec![holder()]),
            |_| {
                if replace {
                    fs::rename(&path, dir.path().join("moved"))?;
                    fs::rename(&other, &path)
                } else {
                    fs::write(&path, b"changed size")
                }
            },
            &mut keep,
        );
        let err = result.unwrap_err();
        assert_eq!(Code::of_io(&err, Code::Io), Code::SelectionChanged);
        if replace {
            assert_eq!(windows::file_id(&path, false).unwrap(), other_id);
            assert_eq!(fs::read(&path).unwrap(), b"kept");
        } else {
            assert_eq!(fs::read(&path).unwrap(), b"changed size");
        }
    }
}

#[test]
fn removing_one_hard_link_restores_read_only_on_the_other() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("one");
    let other = dir.path().join("two");
    fs::write(&path, b"data").unwrap();
    fs::hard_link(&path, &other).unwrap();
    set_readonly(&path, true);
    let id = windows::file_id(&path, false).unwrap();
    let mut opts = options();
    opts.allow_protected = true;
    erase_file(
        &path,
        &opts,
        Some((id, 4, fs::metadata(&path).unwrap().modified().unwrap())),
    )
    .unwrap();
    assert!(!path.exists());
    assert!(fs::metadata(&other).unwrap().permissions().readonly());
    set_readonly(&other, false);
}

#[test]
fn a_changed_file_never_triggers_a_holder_shutdown() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("selected");
    fs::write(&path, b"data").unwrap();
    let id = windows::file_id(&path, false).unwrap();
    let mut keep = ReadOnly::for_file(
        &path,
        Some((id, 4, fs::metadata(&path).unwrap().modified().unwrap())),
    )
    .unwrap();
    let mut opts = options();
    opts.kill_holders = true;
    fs::write(&path, b"new data").unwrap();
    let err = erase_locked_with(
        &path,
        &opts,
        io::Error::from_raw_os_error(32),
        Ok(vec![holder()]),
        |_| panic!("a different selection must stop the retry"),
        &mut keep,
    )
    .unwrap_err();
    assert_eq!(Code::of_io(&err, Code::Io), Code::SelectionChanged);
    assert_eq!(fs::read(path).unwrap(), b"new data");
}

#[test]
fn stream_failures_retain_the_cause_and_report_whole_file_coverage() {
    use crate::log::Log;
    use crate::log::test_support::Memory;
    use std::cell::Cell;
    use std::io::{Read, Seek, SeekFrom};

    thread_local! {
        static OBSERVER: Cell<Option<File>> = const { Cell::new(None) };
    }

    fn flip_byte() {
        let mut file = OBSERVER.take().unwrap();
        let mut byte = [0];
        file.read_exact(&mut byte).unwrap();
        file.seek(SeekFrom::Start(0)).unwrap();
        file.write_all(&[!byte[0]]).unwrap();
    }

    let mut opts = options();
    opts.read_back = true;
    for (call, os_code, code) in [
        ("read", Some(23), Code::ReadBackFailed),
        ("write", Some(1117), Code::Io),
        ("read", None, Code::ReadBackMismatch),
    ] {
        for named in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("file");
            let stream = dir.path().join("file:notes");
            fs::write(&path, b"main").unwrap();
            if named {
                fs::write(&stream, b"notes").unwrap();
            }
            let memory = Memory::default();
            let log = Log::new(Path::new("log"), Box::new(memory.clone()));
            let erase = || super::super::erase_path(&path, &opts, &[], Some(&log));
            let result = match os_code {
                Some(os_code) => crate::fault::with_failure(call, 1, os_code, erase),
                None => {
                    let target = if named { &stream } else { &path };
                    let file = OpenOptions::new()
                        .read(true)
                        .write(true)
                        .open(target)
                        .unwrap();
                    OBSERVER.set(Some(file));
                    crate::fault::with_hook(call, 1, flip_byte, erase)
                }
            };
            let err = result.unwrap_err();
            assert_eq!(Code::of_io(&err, Code::Io), code, "{err}");
            let (cause, _, incomplete) = crate::erase::cause(&err);
            assert_eq!(cause.raw_os_error(), os_code, "{err}");
            assert_eq!(incomplete, named);
            if named {
                assert!(err.to_string().contains(":notes:"), "{err}");
                assert_eq!(fs::read(&path).unwrap(), b"main");
            }
            let entries = memory.records("entry");
            assert_eq!(entries.len(), 1);
            let entry = &entries[0];
            assert_eq!(entry["detail"], code.as_str());
            if code == Code::ReadBackMismatch {
                assert_eq!(entry["read_back"], "mismatch");
            } else {
                assert!(entry["read_back"].is_null());
            }
            if !named && code == Code::ReadBackMismatch {
                assert_eq!(entry["overwritten"], true);
            } else {
                assert!(entry["overwritten"].is_null());
            }
        }
    }
}

#[test]
fn hide_renames_through_the_handle_to_a_hidden_name() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("data");
    fs::write(&path, b"data").unwrap();
    let file = windows::open_for_erase(&path).unwrap();

    let hidden = hide(&file).unwrap();

    assert!(!path.exists());
    assert_eq!(fs::read(&hidden.hidden).unwrap(), b"data");
    let name = hidden.hidden.file_name().unwrap().to_string_lossy();
    assert!(name.starts_with('.') && name.len() == 17, "{name}");
    // the handle still reaches the same file under its new name.
    assert_eq!(windows::link_count_of(&file).unwrap(), 1);
}

#[test]
fn name_goes_back_through_the_handle_when_a_file_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("data");
    fs::write(&path, b"data").unwrap();
    let file = windows::open_for_erase(&path).unwrap();
    let hidden = hide(&file).unwrap();

    let err = keep_under_name(Some(&hidden), &file, io::Error::other("boom"));

    assert_eq!(err.to_string(), "boom");
    assert_eq!(fs::read(&path).unwrap(), b"data");
    assert!(!hidden.hidden.exists());
}

#[test]
fn error_names_the_hidden_entry_when_the_name_cannot_be_given_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("data");
    fs::write(&path, b"data").unwrap();
    let file = windows::open_for_erase(&path).unwrap();
    let hidden = hide(&file).unwrap();
    // something else took the name meanwhile: it is not replaced.
    fs::write(&path, b"stranger").unwrap();

    let err = keep_under_name(Some(&hidden), &file, io::Error::other("boom"));

    assert!(err.to_string().contains("the entry is left as"), "{err}");
    assert_eq!(crate::erase::recovery(&err), Some(hidden.hidden.as_path()));
    assert_eq!(fs::read(&path).unwrap(), b"stranger");
    assert_eq!(fs::read(&hidden.hidden).unwrap(), b"data");
}

#[test]
fn delete_through_the_erase_handle_removes_the_name_while_it_is_open() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("data");
    fs::write(&path, b"data").unwrap();
    let file = windows::open_for_erase(&path).unwrap();
    let other = windows::open_for_erase(&path).unwrap();

    windows::posix_delete(&file).unwrap();
    drop(file);

    // the name went with the erase handle; another open handle does not keep it.
    assert!(!path.exists());
    fs::write(&path, b"new").unwrap();
    drop(other);
    assert_eq!(fs::read(&path).unwrap(), b"new");
}

#[test]
fn hide_follows_the_handle_when_the_name_is_taken_by_another_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("data");
    fs::write(&path, b"data").unwrap();
    let file = windows::open_for_erase(&path).unwrap();
    let moved = dir.path().join("moved");
    windows::rename_by_handle(&file, &moved).unwrap();
    fs::write(&path, b"stranger").unwrap();
    let expected = fs::canonicalize(&moved).unwrap();

    let hidden = hide(&file).unwrap();

    // the name to restore is the one the handle has now, not the stranger's.
    assert_eq!(hidden.original, expected);
    assert_eq!(fs::read(&path).unwrap(), b"stranger");
}

#[test]
fn classic_delete_runs_only_when_posix_delete_fails() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("data");
    fs::write(&path, b"data").unwrap();
    let file = windows::open_for_erase(&path).unwrap();
    let refuse = |_: &File| -> io::Result<()> { Err(io::Error::other("no posix delete here")) };

    // posix delete works: the classic one is not touched.
    assert!(delete_through_with(&file, windows::posix_delete, refuse));
    drop(file);
    assert!(!path.exists());

    fs::write(&path, b"data").unwrap();
    let file = windows::open_for_erase(&path).unwrap();
    assert!(delete_through_with(&file, refuse, windows::delete_on_close));
    // the name goes when the handle closes.
    drop(file);
    assert!(!path.exists());

    fs::write(&path, b"data").unwrap();
    let file = windows::open_for_erase(&path).unwrap();
    assert!(!delete_through_with(&file, refuse, refuse));
    drop(file);
    assert!(path.exists());
}

#[test]
fn path_delete_refuses_a_file_that_is_not_the_erased_one() {
    let dir = tempfile::tempdir().unwrap();
    let erased = dir.path().join("erased");
    let stranger = dir.path().join("stranger");
    fs::write(&erased, b"erased").unwrap();
    fs::write(&stranger, b"stranger").unwrap();
    let id = windows::file_id(&erased, true).unwrap();

    let err = remove_entry(&stranger, id, &options()).unwrap_err();

    assert!(err.to_string().contains("not the file"), "{err}");
    assert_eq!(fs::read(&stranger).unwrap(), b"stranger");

    let id = windows::file_id(&stranger, true).unwrap();
    remove_entry(&stranger, id, &options()).unwrap();
    assert!(!stranger.exists());

    // nothing at the name to check: nothing is deleted or scheduled.
    let err = remove_entry(&stranger, id, &options()).unwrap_err();
    assert!(err.to_string().contains("could not check"), "{err}");
}

#[test]
fn path_fallback_keeps_a_replacement_directory() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("selected");
    let moved = root.path().join("moved");
    fs::create_dir(&path).unwrap();
    let selected = windows::open_entry(&path).unwrap();
    fs::rename(&path, &moved).unwrap();
    fs::create_dir(&path).unwrap();

    assert!(unlink_with_random_name(&path, &selected).is_err());
    assert!(moved.is_dir());
    assert!(path.is_dir());
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 2);
}

#[test]
fn error_names_the_hidden_entry() {
    let path = Path::new(r"C:\dir\.0123");
    let err = left_as(io::Error::new(io::ErrorKind::Interrupted, "boom"), path);

    assert!(err.to_string().starts_with("boom; the entry is left as "));
    assert!(err.to_string().contains(".0123"), "{err}");
    assert_eq!(err.kind(), io::ErrorKind::Interrupted);
    assert_eq!(crate::erase::recovery(&err), Some(path));
}

#[test]
fn growth_after_the_last_pass_is_detected_through_the_handle() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("data");
    fs::write(&path, vec![1; 64]).unwrap();
    let file = windows::open_for_erase(&path).unwrap();
    assert!(unchanged_len(&file, 64).is_ok());

    OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap()
        .write_all(b"tail")
        .unwrap();

    let err = unchanged_len(&file, 64).unwrap_err();
    assert_eq!(
        err.to_string(),
        "the file changed size during the overwrite, the file is kept"
    );
}

#[test]
fn read_only_guard_puts_the_flag_back_unless_the_entry_is_gone() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("data");
    fs::write(&path, b"data").unwrap();
    let mut perms = fs::metadata(&path).unwrap().permissions();
    perms.set_readonly(true);
    fs::set_permissions(&path, perms).unwrap();

    let guard = kept(&path);
    let renamed = dir.path().join("renamed");
    fs::rename(&path, &renamed).unwrap();
    drop(guard);
    assert!(fs::metadata(&renamed).unwrap().permissions().readonly());

    let mut guard = kept(&renamed);
    assert!(!fs::metadata(&renamed).unwrap().permissions().readonly());
    guard.done();
    drop(guard);
    assert!(!fs::metadata(&renamed).unwrap().permissions().readonly());
}
