// --log json lines, schema version 2. the --json document is in json_document.rs.
// run in the vm only (tests erase files): cargo test --locked --test log_json
mod common;

use std::fs;
use std::path::PathBuf;

use common::*;
use serde_json::Value;

fn types(records: &[Value]) -> Vec<&str> {
    records
        .iter()
        .map(|record| record["type"].as_str().unwrap())
        .collect()
}

#[test]
fn log_has_start_target_one_entry_per_object_and_end() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let tree = make_tree(dir.path(), "tree", 3);
    let log = dir.path().join("erase.log");

    let out = run(&["-r", "-y", "--log", path_str(&log), path_str(&tree)], "");

    assert_exit(&out, 0);
    assert!(!tree.exists());
    let text = fs::read_to_string(&log).unwrap();
    assert!(!text.contains("sensitive data"));
    assert!(
        text.lines()
            .all(|line| line.starts_with("{\"schema_version\":2,\"type\":\"")),
        "{text}"
    );
    let records = log_records(&log);
    // unix writes a `started` record before each file's overwrite, with the hidden name it is
    // written under.
    let expected: &[&str] = if cfg!(unix) {
        &[
            "start", "target", "started", "entry", "started", "entry", "started", "entry", "entry",
            "end",
        ]
    } else {
        &["start", "target", "entry", "entry", "entry", "entry", "end"]
    };
    assert_eq!(types(&records), expected, "{text}");
    if cfg!(unix) {
        let (started, entry) = (&records[2], &records[3]);
        assert_eq!(started["path"], entry["path"], "{text}");
        let hidden = PathBuf::from(started["hidden"].as_str().unwrap());
        let path = PathBuf::from(entry["path"].as_str().unwrap());
        let parent = fs::canonicalize(dir.path()).unwrap().join("tree");
        assert_eq!(hidden.parent(), Some(parent.as_path()), "{text}");
        assert_eq!(path.parent(), Some(tree.as_path()), "{text}");
        assert!(
            hidden
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with('.'),
            "{text}"
        );
        assert!(started["time"].is_string(), "{text}");
    }

    let start = &records[0];
    let run_id = start["run_id"].as_str().unwrap();
    assert_eq!(run_id.len(), 32, "{start}");
    assert!(
        run_id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    );
    assert_eq!(start["mode"], "erase");
    assert_eq!(start["read_back"], false);
    assert_eq!(start["paths"], serde_json::json!([path_str(&tree)]));
    assert_eq!(start["tool_version"], env!("CARGO_PKG_VERSION"));

    // the target record carries the assessment once, as the json document's target does.
    let target = &records[1];
    assert_eq!(target["path"], path_str(&tree));
    assert_eq!(target["kind"], "dir");
    assert_eq!(target["counts"]["files"], 3);
    assert!(target["verdict"]["level"].is_string(), "{target}");
    assert!(target["facts"].is_object(), "{target}");
    assert!(target["copies"].is_array(), "{target}");
    assert!(target["not_checked"].is_array(), "{target}");
    assert!(target["could_not_check"].is_array(), "{target}");
    assert!(target.get("result").is_none(), "{target}");

    let entries: Vec<_> = records
        .iter()
        .filter(|record| record["type"] == "entry")
        .collect();
    assert_eq!(entries.len(), 4);
    let files: Vec<_> = entries
        .iter()
        .filter(|entry| entry["kind"] == "file")
        .collect();
    assert_eq!(files.len(), 3);
    for file in files {
        assert_eq!(file["size"], 14);
        assert_eq!(file["result"], "erased");
        assert_eq!(file["overwritten"], true);
        assert_eq!(file["read_back"], Value::Null);
        assert_eq!(file["detail"], Value::Null);
        // per-entry assessments are gone: the target record has them.
        assert!(file.get("verdict").is_none() && file.get("facts").is_none());
        assert!(file.get("name_removal").is_none());
    }
    // a directory is logged after the entries inside it, removed without an overwrite.
    let last = &entries[3];
    assert_eq!(last["kind"], "dir");
    assert_eq!(last["result"], "removed");
    assert_eq!(last["overwritten"], false);

    let end = records.last().unwrap();
    assert_eq!(end["outcome"], "done");
    assert_eq!(end["exit_code"], 0);
    assert_eq!(
        [
            &end["erased"],
            &end["removed"],
            &end["kept"],
            &end["failed"]
        ],
        [3, 1, 0, 0]
    );
    for record in [start, &records[2], end] {
        let time = record["time"].as_str().unwrap();
        let shape: String = time
            .chars()
            .map(|ch| if ch.is_ascii_digit() { '0' } else { ch })
            .collect();
        assert_eq!(shape, "0000-00-00T00:00:00Z");
    }
}

#[cfg(unix)]
#[test]
fn recovery_names_the_open_directory_even_after_its_alias_is_erased() {
    crate::common::require_sudo!();
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("data");
    let alias = root.path().join("alias");
    let log = root.path().join("log");
    fs::create_dir(&dir).unwrap();
    std::os::unix::fs::symlink(&dir, &alias).unwrap();
    let file = write_file(&alias, "file");
    let out = run(
        &[
            "-y",
            "--log",
            path_str(&log),
            path_str(&alias),
            path_str(&file),
        ],
        "",
    );
    assert_exit(&out, 0);
    let records = log_records_of(&log, "started");
    assert_eq!(records.len(), 1);
    assert_eq!(records[0]["path"], path_str(&file));
    let hidden = PathBuf::from(records[0]["hidden"].as_str().unwrap());
    assert_eq!(hidden.parent().unwrap(), fs::canonicalize(dir).unwrap());
}

#[test]
fn every_run_has_its_own_id() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let mut ids = Vec::new();
    for name in ["a", "b"] {
        let file = write_file(dir.path(), name);
        let log = dir.path().join(format!("{name}.log"));
        assert_exit(
            &run(&["-y", "--log", path_str(&log), path_str(&file)], ""),
            0,
        );
        ids.push(log_records_of(&log, "start")[0]["run_id"].clone());
    }
    assert_ne!(ids[0], ids[1]);
}

#[test]
fn read_back_is_recorded_in_start_and_in_each_erased_file() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "a.txt");
    let log = dir.path().join("erase.log");

    let out = run(
        &[
            "-y",
            "--read-back",
            "--log",
            path_str(&log),
            path_str(&file),
        ],
        "",
    );

    assert_exit(&out, 0);
    assert_eq!(log_records_of(&log, "start")[0]["read_back"], true);
    let entries = log_records_of(&log, "entry");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["result"], "erased");
    assert_eq!(entries[0]["read_back"], "match");
}

#[test]
fn every_target_record_comes_before_its_entries() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let first = write_file(dir.path(), "first.txt");
    let tree = make_tree(dir.path(), "tree", 1);
    let log = dir.path().join("erase.log");

    let out = run(
        &[
            "-r",
            "-y",
            "--log",
            path_str(&log),
            path_str(&first),
            path_str(&tree),
        ],
        "",
    );

    assert_exit(&out, 0);
    let records = log_records(&log);
    let expected: &[&str] = if cfg!(unix) {
        &[
            "start", "target", "started", "entry", "target", "started", "entry", "entry", "end",
        ]
    } else {
        &[
            "start", "target", "entry", "target", "entry", "entry", "end",
        ]
    };
    assert_eq!(types(&records), expected);
    assert_eq!(records[1]["path"], path_str(&first));
    assert_eq!(records[1]["kind"], "file");
    let targets: Vec<_> = records
        .iter()
        .filter(|record| record["type"] == "target")
        .collect();
    assert_eq!(targets[1]["path"], path_str(&tree));
    assert_eq!(
        records[0]["paths"],
        serde_json::json!([path_str(&first), path_str(&tree)])
    );
}

#[test]
fn log_records_excluded_entries_as_skipped_and_their_directory_as_kept() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path().join("tree");
    fs::create_dir(&tree).unwrap();
    write_file(&tree, "a.log");
    write_file(&tree, "c.txt");
    let log = dir.path().join("erase.log");

    let out = run(
        &[
            "-r",
            "-y",
            "--exclude",
            "*.log",
            "--log",
            path_str(&log),
            path_str(&tree),
        ],
        "",
    );

    assert_exit(&out, 0);
    let entries = log_records_of(&log, "entry");
    assert_eq!(entries.len(), 3, "{entries:?}");
    let entry = |name: &str| {
        entries
            .iter()
            .find(|entry| entry["path"] == path_str(&tree.join(name)))
            .unwrap()
    };
    assert_eq!(entry("a.log")["kind"], "file");
    assert_eq!(entry("a.log")["result"], "skipped");
    assert_eq!(entry("a.log")["detail"], "excluded");
    assert_eq!(entry("a.log")["overwritten"], false);
    assert_eq!(entry("c.txt")["result"], "erased");
    let kept = entries.iter().find(|entry| entry["kind"] == "dir").unwrap();
    assert_eq!(kept["result"], "kept");
    assert_eq!(kept["detail"], "holds_excluded");
    let end = &log_records_of(&log, "end")[0];
    assert_eq!([&end["erased"], &end["kept"]], [1, 2]);
}

#[cfg(unix)]
#[test]
fn a_special_file_is_refused_and_the_run_ends_incomplete() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let tree = make_tree(dir.path(), "tree", 1);
    let fifo = tree.join("pipe");
    nix::unistd::mkfifo(&fifo, nix::sys::stat::Mode::S_IRUSR).unwrap();
    let log = dir.path().join("erase.log");

    let out = run(&["-r", "-y", "--log", path_str(&log), path_str(&tree)], "");

    assert_exit(&out, 4);
    let entries = log_records_of(&log, "entry");
    let pipe = entries
        .iter()
        .find(|entry| entry["path"] == path_str(&fifo))
        .unwrap();
    assert_eq!(pipe["kind"], "other");
    assert_eq!(pipe["result"], "refused");
    assert_eq!(pipe["detail"], "special_file");
    let tree_entry = entries
        .iter()
        .find(|entry| entry["path"] == path_str(&tree))
        .unwrap();
    // the directory had no error of its own: it is kept because of the pipe.
    assert_eq!(tree_entry["result"], "kept");
    assert_eq!(tree_entry["detail"], "holds_failed");
    let end = &log_records_of(&log, "end")[0];
    assert_eq!(end["outcome"], "incomplete");
    assert_eq!(end["exit_code"], 4);
    assert_eq!([&end["erased"], &end["kept"], &end["failed"]], [1, 1, 1]);
}

#[cfg(unix)]
#[test]
fn log_is_created_with_mode_0600() {
    crate::common::require_sudo!();
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "a.txt");
    let log = dir.path().join("erase.log");

    let out = run(&["-y", "--log", path_str(&log), path_str(&file)], "");

    assert_exit(&out, 0);
    let metadata = fs::metadata(&log).unwrap();
    assert_eq!(metadata.permissions().mode() & 0o777, 0o600);
    assert_eq!(metadata.uid(), fs::metadata(dir.path()).unwrap().uid());
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains("note: the log contains file names; it is created with mode 0600")
    );
}

#[cfg(unix)]
#[test]
fn log_escapes_quotes_and_backslashes_in_names() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), r#"a"b\c.txt"#);
    let log = dir.path().join("erase.log");

    let out = run(&["-y", "--log", path_str(&log), path_str(&file)], "");

    assert_exit(&out, 0);
    let text = fs::read_to_string(&log).unwrap();
    // start, target, started, entry and end.
    assert_eq!(text.lines().count(), 5, "{text}");
    assert!(text.contains(r#"a\"b\\c.txt"#), "{text}");
    let entries = log_records_of(&log, "entry");
    assert_eq!(entries[0]["path"], path_str(&file));
}

#[test]
fn existing_log_is_never_overwritten() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "a.txt");
    let log = write_file(dir.path(), "erase.log");

    let out = run(&["-y", "--log", path_str(&log), path_str(&file)], "");

    assert_exit(&out, 1);
    assert!(file.exists());
    assert_eq!(fs::read(&log).unwrap(), b"sensitive data");
}

#[test]
fn log_inside_the_erased_tree_is_refused_before_anything_is_erased() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let tree = make_tree(dir.path(), "tree", 1);
    let log = tree.join("erase.log");

    let out = run(&["-r", "-y", "--log", path_str(&log), path_str(&tree)], "");

    assert_exit(&out, 1);
    assert!(!log.exists());
    assert_eq!(fs::read_dir(&tree).unwrap().count(), 1);
}

#[test]
fn log_inside_the_erased_tree_is_refused_for_other_spellings() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let tree = make_tree(dir.path(), "tree", 1);
    let spellings = [
        PathBuf::from(format!("{}//./erase.log", path_str(&tree))),
        PathBuf::from(format!("{}/../tree/erase.log", path_str(&tree))),
    ];

    for log in &spellings {
        let out = run(&["-r", "-y", "--log", path_str(log), path_str(&tree)], "");

        assert_exit(&out, 1);
        assert!(!tree.join("erase.log").exists());
    }
    assert_eq!(fs::read_dir(&tree).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn log_write_failure_stops_the_erase_with_exit_four() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let tree = make_tree(dir.path(), "tree", 40);
    let log = dir.path().join("erase.log");

    // room for the start and target records and a few entries, not for all forty.
    let out = run_with_file_limit(
        4096,
        &["-r", "-y", "--log", path_str(&log), path_str(&tree)],
    );

    assert_exit(&out, 4);
    assert!(String::from_utf8_lossy(&out.stderr).contains("could not write the log"));
    let left = fs::read_dir(&tree).unwrap().count();
    assert!(left > 0 && left < 40, "{left} entries left");
    // the line that failed is cut off, so the log ends with a complete line. no `end` follows a
    // failed line.
    let text = fs::read_to_string(&log).unwrap();
    assert!(text.ends_with("}\n"), "{text}");
    let records = log_records(&log);
    assert_eq!(types(&records)[..2], ["start", "target"]);
    assert!(!types(&records).contains(&"end"), "{text}");
}

#[cfg(unix)]
#[test]
fn a_log_without_room_for_its_start_stops_with_nothing_erased() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("erase.log");
    // the start record lists every path: five long names make it longer than 1024 bytes, while
    // each path stays under the 1024 bytes macos allows for one path.
    let targets: Vec<PathBuf> = (0..5)
        .map(|index| write_file(dir.path(), &format!("{index}{}", "x".repeat(200))))
        .collect();
    let mut args = vec!["-y", "--log", path_str(&log)];
    args.extend(targets.iter().map(|target| path_str(target)));

    let out = run_with_file_limit(1024, &args);

    assert_exit(&out, 1);
    for target in &targets {
        assert_eq!(fs::read(target).unwrap(), b"sensitive data");
    }
    assert!(!log.exists());
    assert!(String::from_utf8_lossy(&out.stderr).contains("could not write the log"));
}

#[test]
fn dry_run_does_not_write_the_log() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "a.txt");
    let log = dir.path().join("erase.log");

    let out = run(&["--dry-run", "--log", path_str(&log), path_str(&file)], "");

    assert_exit(&out, 0);
    assert!(!log.exists());
    assert!(file.exists());
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("\n  --log is not written in a dry run\n"),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
}

#[test]
fn free_space_takes_a_log_that_a_dry_run_or_a_refusal_does_not_create() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("erase.log");

    let out = run(
        &[
            "free-space",
            "-n",
            "--log",
            path_str(&log),
            path_str(dir.path()),
        ],
        "",
    );
    assert_exit(&out, 0);
    assert!(!log.exists());

    // the log is created after the answer; a refused directory gets no answer.
    let file = write_file(dir.path(), "a.txt");
    let out = run(
        &["free-space", "-y", "--log", path_str(&log), path_str(&file)],
        "",
    );
    assert_exit(&out, 1);
    assert!(!log.exists());
}

// the macos ci filesystem rejects these byte names before the cli can inspect them.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn non_utf8_paths_stay_distinct_in_dry_run_and_log() {
    crate::common::require_sudo!();
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join(OsStr::from_bytes(b"a\xffb"));
    let second = dir.path().join(OsStr::from_bytes(b"a\xfeb"));
    let plain = write_file(dir.path(), "plain.txt");
    for path in [&first, &second] {
        fs::write(path, b"data").unwrap();
    }
    let hex = |path: &Path| {
        path.as_os_str()
            .as_bytes()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    };
    let first_hex = hex(&first);
    let second_hex = hex(&second);
    let dry = command()
        .args(["--dry-run", "--json"])
        .args([&plain, &first, &second])
        .output()
        .unwrap();
    assert_exit(&dry, 0);
    let document: Value = serde_json::from_slice(&dry.stdout).unwrap();
    let bytes: Vec<_> = document["targets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|target| target.get("path_bytes").cloned())
        .collect();
    assert_eq!(
        bytes,
        [
            None,
            Some(Value::from(first_hex.as_str())),
            Some(Value::from(second_hex.as_str()))
        ],
        "{document}"
    );
    assert!(first.exists() && second.exists());

    let log = dir.path().join("erase.log");
    let erased = command()
        .args(["-y", "--log"])
        .arg(&log)
        .args([&plain, &first, &second])
        .output()
        .unwrap();
    assert_exit(&erased, 0);
    for kind in ["target", "entry"] {
        let records = log_records_of(&log, kind);
        assert_eq!(records.len(), 3, "{kind}");
        assert!(records[0].get("path_bytes").is_none());
        for (record, expected) in records[1..].iter().zip([&first_hex, &second_hex]) {
            assert_eq!(record["path_bytes"], expected.as_str(), "{kind}");
        }
    }
    assert!(!first.exists() && !second.exists());
}
