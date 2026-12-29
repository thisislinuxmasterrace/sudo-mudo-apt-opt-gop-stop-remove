use super::*;
use test_support::{Memory, Torn};

#[cfg(target_os = "linux")]
#[test]
fn opened_log_checks_run_on_its_handle() {
    use std::os::unix::fs::MetadataExt;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("erase.log");
    let log = Log::create(&path).unwrap();
    let meta = fs::metadata(&path).unwrap();
    let expected = (meta.dev(), meta.ino());
    fs::remove_file(&path).unwrap();

    let identity = |file: &File| {
        let meta = file.metadata().unwrap();
        (meta.dev(), meta.ino())
    };
    assert_eq!(log.with_file(identity).unwrap(), expected);
    let memory = Log::new(&path, Box::new(Memory::default()));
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
    use std::time::{SystemTime, UNIX_EPOCH};

    let seconds = || {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
    };
    let before = seconds();
    let timestamp = record::now_secs();
    let after = seconds();

    assert!((before.min(after)..=before.max(after)).contains(&timestamp));
}

#[test]
fn utc_time_matches_known_values() {
    use record::rfc3339_utc;

    assert_eq!(rfc3339_utc(0), "1970-01-01T00:00:00Z");
    assert_eq!(rfc3339_utc(1_700_000_000), "2023-11-14T22:13:20Z");
    assert_eq!(rfc3339_utc(951_782_400), "2000-02-29T00:00:00Z");
    assert_eq!(rfc3339_utc(1_709_251_199), "2024-02-29T23:59:59Z");
    assert_eq!(rfc3339_utc(1_709_251_200), "2024-03-01T00:00:00Z");
    assert_eq!(rfc3339_utc(4_107_542_400), "2100-03-01T00:00:00Z");
}

fn erased(path: &Path) -> Entry<'_> {
    Entry {
        path,
        kind: Kind::File,
        size: 5,
        done: Done::Erased,
        overwritten: Some(true),
        read_back: None,
        name_at_reboot: false,
        detail: None,
    }
}

fn start(paths: &[PathBuf]) -> Start<'_> {
    Start {
        mode: "erase",
        read_back: true,
        paths,
        volume: None,
    }
}

#[test]
fn an_entry_has_the_fields_in_order_and_escapes_them() {
    let entry = Entry {
        path: Path::new("a\"b"),
        kind: Kind::File,
        size: 7,
        done: Done::Failed,
        overwritten: None,
        read_back: Some(ReadBack::Mismatch),
        name_at_reboot: false,
        detail: Some("read_back_mismatch"),
    };
    let line = record::entry(&entry);

    let tail = r#","path":"a\"b","kind":"file","size":7,"result":"failed","overwritten":null,"read_back":"mismatch","detail":"read_back_mismatch"}"#;
    assert!(
        line.starts_with("{\"schema_version\":2,\"type\":\"entry\",\"time\":\""),
        "{line}"
    );
    assert!(line.ends_with(&format!("{tail}\n")), "{line}");
    let at_reboot = record::entry(&Entry {
        name_at_reboot: true,
        ..erased(Path::new("a"))
    });
    assert!(
        at_reboot.ends_with(
            ",\"overwritten\":true,\"read_back\":null,\"name_removal\":\"at_reboot\",\"detail\":null}\n"
        ),
        "{at_reboot}"
    );
}

#[test]
fn a_run_has_start_target_entries_and_end() {
    let memory = Memory::default();
    let log = Log::new(Path::new("erase.log"), Box::new(memory.clone()));
    let paths = [PathBuf::from("dir")];
    log.start(&start(&paths)).unwrap();
    assert!(log.read_back());
    let target = crate::document::Target::free_space(Path::new("dir"), None, None, &[]);
    log.target(&target);
    log.entry(&erased(Path::new("dir/a")));
    log.entry(&Entry {
        kind: Kind::Dir,
        size: 0,
        done: Done::Kept,
        overwritten: Some(false),
        detail: Some("holds_excluded"),
        ..erased(Path::new("dir"))
    });
    log.end("incomplete", 4);

    let records: Vec<serde_json::Value> = memory
        .text()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let types: Vec<_> = records.iter().map(|record| &record["type"]).collect();
    assert_eq!(types, ["start", "target", "entry", "entry", "end"]);
    assert!(records.iter().all(|record| record["schema_version"] == 2));
    let start = &records[0];
    let run_id = start["run_id"].as_str().unwrap();
    assert_eq!(run_id.len(), 32);
    assert!(
        run_id
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    );
    assert_eq!(start["mode"], "erase");
    assert_eq!(start["read_back"], true);
    assert_eq!(start["paths"], serde_json::json!(["dir"]));
    assert_eq!(start["tool_version"], env!("CARGO_PKG_VERSION"));
    // the target record repeats the document's target, without its result.
    assert_eq!(records[1]["path"], "dir");
    assert!(records[1].get("result").is_none());
    assert!(records[1].get("time").is_none());
    let end = &records[4];
    assert_eq!(end["outcome"], "incomplete");
    assert_eq!(end["exit_code"], 4);
    assert_eq!(
        (
            &end["erased"],
            &end["removed"],
            &end["kept"],
            &end["failed"]
        ),
        (&1.into(), &0.into(), &1.into(), &0.into())
    );
    assert!(end.get("written").is_none());
}

#[test]
fn a_free_space_run_ends_with_the_bytes_written() {
    let memory = Memory::default();
    let log = Log::new(Path::new("fill.log"), Box::new(memory.clone()));
    let paths = [PathBuf::from("/mnt/data")];
    log.start(&Start {
        mode: "free_space",
        read_back: false,
        paths: &paths,
        volume: Some(Path::new("/mnt")),
    })
    .unwrap();
    log.set_written(4096);
    log.end("done", 0);

    let text = memory.text();
    let lines: Vec<_> = text.lines().collect();
    assert!(
        lines[0].ends_with(",\"paths\":[\"/mnt/data\"],\"volume\":\"/mnt\"}"),
        "{text}"
    );
    assert!(
        lines[1].ends_with(",\"outcome\":\"done\",\"exit_code\":0,\"written\":4096}"),
        "{text}"
    );
}

#[test]
fn only_the_first_interrupted_entry_is_written() {
    let memory = Memory::default();
    let log = Log::new(Path::new("erase.log"), Box::new(memory.clone()));
    let stopped = |path, kind| Entry {
        kind,
        done: Done::Failed,
        overwritten: None,
        detail: Some("interrupted"),
        ..erased(path)
    };

    log.interrupted_entry(&stopped(Path::new("dir/a.txt"), Kind::File));
    log.interrupted_entry(&stopped(Path::new("dir"), Kind::Dir));

    let entries = memory.records("entry");
    assert_eq!(entries.len(), 1, "{entries:?}");
    assert_eq!(entries[0]["path"], "dir/a.txt");
    assert_eq!(entries[0]["result"], "failed");
    assert_eq!(entries[0]["detail"], "interrupted");
}

#[test]
fn failed_write_keeps_the_completed_line_even_if_cutting_fails() {
    for fail_cut in [false, true] {
        let memory = Memory::default();
        let writes = std::rc::Rc::new(Cell::new(0));
        let log = Log::new(
            Path::new("erase.log"),
            Box::new(Torn {
                memory: memory.clone(),
                room: 250,
                fail_cut,
                writes: writes.clone(),
            }),
        );

        log.entry(&erased(Path::new("a")));
        let complete = memory.text();
        assert_eq!(complete.lines().count(), 1);
        assert!(complete.ends_with("}\n"));
        assert!(!log.failed());
        log.entry(&erased(Path::new("b")));
        assert!(log.failed());
        let text = memory.text();
        assert!(text.starts_with(&complete), "{text:?}");
        assert_eq!(text == complete, !fail_cut);
        let attempts = writes.get();
        log.entry(&erased(Path::new("c")));
        log.end("incomplete", 4);
        assert_eq!(writes.get(), attempts);
        assert_eq!(memory.text(), text);
    }
}

#[test]
fn an_end_that_cannot_be_written_leaves_a_finished_run_unfinished() {
    let paths = [PathBuf::from("a")];
    // the lines before `end` have the same length in every run: the run id and the times have a
    // fixed width.
    let measured = Memory::default();
    let log = Log::new(Path::new("erase.log"), Box::new(measured.clone()));
    log.start(&start(&paths)).unwrap();
    log.entry(&erased(Path::new("a")));
    let room = measured.text().len();

    for (code, expected) in [
        (crate::EXIT_DONE, crate::EXIT_INCOMPLETE),
        (crate::EXIT_NOT_CONFIRMED, crate::EXIT_NOT_CONFIRMED),
        (crate::EXIT_INCOMPLETE, crate::EXIT_INCOMPLETE),
    ] {
        let memory = Memory::default();
        let log = Log::new(
            Path::new("erase.log"),
            Box::new(Torn {
                memory: memory.clone(),
                room,
                fail_cut: false,
                writes: Default::default(),
            }),
        );
        log.start(&start(&paths)).unwrap();
        log.entry(&erased(Path::new("a")));
        let log = Rc::new(log);
        keep_open(log.clone());

        assert!(finish(ExitCode::from(code)) == ExitCode::from(expected));
        assert!(log.failed());
        assert!(memory.records("end").is_empty(), "{}", memory.text());
    }

    // a written `end` keeps the code, and without an open log there is nothing to write.
    let memory = Memory::default();
    let log = Rc::new(Log::new(Path::new("erase.log"), Box::new(memory.clone())));
    log.start(&start(&paths)).unwrap();
    keep_open(log);
    assert!(finish(ExitCode::from(crate::EXIT_DONE)) == ExitCode::from(crate::EXIT_DONE));
    assert_eq!(memory.records("end").len(), 1);
    assert!(finish(ExitCode::from(crate::EXIT_DONE)) == ExitCode::from(crate::EXIT_DONE));
}

#[test]
fn a_start_that_cannot_be_written_is_the_callers_error() {
    let memory = Memory::default();
    let log = Log::new(
        Path::new("erase.log"),
        Box::new(Torn {
            memory: memory.clone(),
            room: 0,
            fail_cut: false,
            writes: Default::default(),
        }),
    );

    assert!(log.start(&start(&[])).is_err());
    assert!(log.failed());
    assert_eq!(memory.text(), "");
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
