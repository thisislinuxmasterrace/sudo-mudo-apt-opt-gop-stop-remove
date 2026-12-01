use super::*;
use test_support::{Memory, Torn};

#[cfg(target_os = "linux")]
#[test]
fn opened_log_checks_run_on_its_handle() {
    use std::os::unix::fs::MetadataExt;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("erase.log");
    let log = Log::create(&path, 1).unwrap();
    let meta = fs::metadata(&path).unwrap();
    let expected = (meta.dev(), meta.ino());
    fs::remove_file(&path).unwrap();

    let identity = |file: &File| {
        let meta = file.metadata().unwrap();
        (meta.dev(), meta.ino())
    };
    assert_eq!(log.with_file(identity).unwrap(), expected);
    let memory = Log::new(&path, 1, Box::new(Memory::default()));
    assert!(memory.with_file(identity).is_err());
}

#[test]
fn directory_identity_omits_regular_targets() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("file");
    fs::write(&target, b"data").unwrap();

    assert!(directory_identity(&target).unwrap().is_none());
    assert!(directory_identity(dir.path()).unwrap().is_some());
}

#[test]
fn relative_log_name_uses_the_current_directory_as_its_parent() {
    let relative = Path::new("erase.log");
    let absolute = std::env::current_dir().unwrap().join(relative);

    assert_eq!(
        log_dir_chain(relative).unwrap(),
        log_dir_chain(&absolute).unwrap()
    );
}

#[test]
fn timestamp_is_sampled_from_the_current_wall_clock() {
    let seconds = || {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
    };
    let before = seconds();
    let timestamp = now_secs();
    let after = seconds();

    assert!((before.min(after)..=before.max(after)).contains(&timestamp));
}

#[test]
fn utc_time_matches_known_values() {
    assert_eq!(rfc3339_utc(0), "1970-01-01T00:00:00Z");
    assert_eq!(rfc3339_utc(1_700_000_000), "2023-11-14T22:13:20Z");
    assert_eq!(rfc3339_utc(951_782_400), "2000-02-29T00:00:00Z");
    assert_eq!(rfc3339_utc(1_709_251_199), "2024-02-29T23:59:59Z");
    assert_eq!(rfc3339_utc(1_709_251_200), "2024-03-01T00:00:00Z");
    assert_eq!(rfc3339_utc(4_107_542_400), "2100-03-01T00:00:00Z");
}

#[test]
fn line_has_the_fields_in_order_and_escapes_them() {
    let line = line(Path::new("a\"b"), Kind::File, 7, 3, Outcome::Error, "x\\y");

    let tail =
        r#","path":"a\"b","kind":"file","size":7,"passes":3,"result":"error","detail":"x\\y"}"#;
    assert!(line.starts_with("{\"schema_version\":1,\"time\":\""));
    assert!(line.ends_with(&format!("{tail}\n")), "{line}");
}

#[test]
fn interrupted_is_written_once_per_run() {
    let memory = Memory::default();
    let log = Log::new(Path::new("erase.log"), 1, Box::new(memory.clone()));

    log.record_interrupted(Path::new("dir/a.txt"), Kind::File, 5);
    log.record_interrupted(Path::new("dir"), Kind::Dir, 0);

    let text = memory.text();
    assert_eq!(text.lines().count(), 1, "{text}");
    assert!(text.contains("\"path\":\"dir/a.txt\""));
    assert!(text.contains("\"result\":\"error\",\"detail\":\"interrupted\""));
}

#[test]
fn failed_write_keeps_the_completed_line_even_if_cutting_fails() {
    for fail_cut in [false, true] {
        let memory = Memory::default();
        let writes = std::rc::Rc::new(Cell::new(0));
        let log = Log::new(
            Path::new("erase.log"),
            1,
            Box::new(Torn {
                memory: memory.clone(),
                room: 150,
                fail_cut,
                writes: writes.clone(),
            }),
        );

        log.record(Path::new("a"), Kind::File, 5, Outcome::Ok, "");
        let complete = memory.text();
        assert_eq!(complete.lines().count(), 1);
        assert!(complete.ends_with("}\n"));
        assert!(!log.failed());
        log.record(Path::new("b"), Kind::File, 5, Outcome::Ok, "");
        assert!(log.failed());
        let text = memory.text();
        assert!(text.starts_with(&complete), "{text:?}");
        assert_eq!(text == complete, !fail_cut);
        let attempts = writes.get();
        log.record(Path::new("c"), Kind::File, 5, Outcome::Ok, "");
        assert_eq!(writes.get(), attempts);
        assert_eq!(memory.text(), text);
    }
}

#[test]
fn log_inside_a_target_is_refused_however_the_path_is_spelled() {
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path().join("tree");
    fs::create_dir_all(tree.join("sub")).unwrap();
    let targets = std::slice::from_ref(&tree);
    let spellings = [
        tree.join("erase.log"),
        tree.join("sub").join("erase.log"),
        PathBuf::from(format!("{}//./erase.log", tree.display())),
        tree.join("sub").join("..").join("erase.log"),
    ];

    for spelling in &spellings {
        assert!(
            check_location(spelling, targets).is_err(),
            "{}",
            spelling.display()
        );
    }
    assert!(check_location(&dir.path().join("erase.log"), targets).is_ok());
}

#[test]
fn a_directory_with_the_same_name_prefix_is_not_a_target() {
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path().join("tree");
    let other = dir.path().join("tree2");
    fs::create_dir_all(&tree).unwrap();
    fs::create_dir_all(&other).unwrap();

    assert!(check_location(&other.join("erase.log"), std::slice::from_ref(&tree)).is_ok());
}

#[cfg(unix)]
#[test]
fn a_link_to_the_log_directory_is_not_a_target() {
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path().join("tree");
    let link = dir.path().join("link");
    fs::create_dir(&tree).unwrap();
    std::os::unix::fs::symlink(&tree, &link).unwrap();

    assert!(check_location(&tree.join("erase.log"), std::slice::from_ref(&link)).is_ok());
}

#[test]
fn existing_log_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("erase.log");
    fs::write(&log, b"").unwrap();

    let error = check_path(&log, &[]).unwrap_err();
    assert_eq!(error.code, crate::document::Code::LogExists);
}

#[test]
fn empty_log_path_is_refused_before_checking_targets() {
    let error = check_path(Path::new(""), &[PathBuf::from("missing-target")]).unwrap_err();
    assert!(error.text.contains("the log needs a file name"), "{error}");
}
