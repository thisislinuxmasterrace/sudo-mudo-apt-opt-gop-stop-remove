use super::*;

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
