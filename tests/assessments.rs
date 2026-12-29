// the per-target verdict and copies of the json document, and the same target in the log.
mod common;

use common::*;
use serde_json::Value;
use std::fs;

/// the one document on stdout of a dry run, and its only target.
fn dry_run_target(args: &[&str]) -> Value {
    let dry = run(args, "");
    assert_exit(&dry, 0);
    let text = String::from_utf8(dry.stdout).unwrap();
    assert_eq!(text.lines().count(), 1, "{text}");
    let document: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(document["schema_version"], 2, "{text}");
    assert_eq!(document["targets"].as_array().unwrap().len(), 1, "{text}");
    document["targets"][0].clone()
}

/// the copies next to the target. the volume's own snapshots are left out: on macos and windows a
/// time machine snapshot or a shadow copy can appear on the test volume at any time.
fn nearby_copies(target: &Value) -> Vec<&Value> {
    target["copies"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|copy| copy["kind"] != "snapshots")
        .collect()
}

fn copy_kinds(target: &Value) -> Vec<&str> {
    nearby_copies(target)
        .into_iter()
        .map(|copy| copy["kind"].as_str().unwrap())
        .collect()
}

#[test]
fn dry_run_and_completed_log_keep_the_same_file_facts() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "data");
    let log = dir.path().join("erase.log");
    let target = dry_run_target(&["--dry-run", "--json", path_str(&file)]);
    assert_eq!(fs::read(&file).unwrap(), b"sensitive data");
    let level = target["verdict"]["level"].as_str().unwrap();
    // no level says that the old data is gone.
    assert!(
        [
            "in_place",
            "may_miss",
            "will_not_reach",
            "unknown",
            "link_only",
            "name_only"
        ]
        .contains(&level),
        "{target}"
    );
    assert!(!target["verdict"]["causes"].as_array().unwrap().is_empty());

    let erased = run(&["-f", "--log", path_str(&log), path_str(&file)], "");
    assert_exit(&erased, 0);
    assert!(!file.exists());
    let entries = log_records_of(&log, "entry");
    assert_eq!(entries[0]["result"], "erased", "{entries:?}");
    // the log's target record is the json document's target, from the same engine.
    let record = &log_records_of(&log, "target")[0];
    assert_eq!(record["verdict"], target["verdict"], "{record}");
    for fact in ["filesystem", "medium", "compression", "encryption"] {
        assert_eq!(
            record["facts"][fact], target["facts"][fact],
            "{fact}: dry {target}\nlog {record}"
        );
    }
    assert!(!String::from_utf8_lossy(&erased.stderr).contains("note: assessment:"));
}

#[test]
fn other_copies_are_reported_in_dry_run_and_log_and_never_change_the_verdict() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    git(dir.path(), &["init", "-q"]);
    let file = write_file(dir.path(), "data");
    git(dir.path(), &["add", "data"]);
    let backup = dir
        .path()
        .join(format!("{}~", file.file_name().unwrap().to_string_lossy()));
    fs::write(&backup, b"older").unwrap();
    // an empty swap file and an emacs lock hold no older content: they are not copies.
    fs::write(dir.path().join(".data.swp"), b"").unwrap();
    fs::write(dir.path().join(".#data"), b"ann@host.1:2").unwrap();
    let target = dry_run_target(&["--dry-run", "--json", path_str(&file)]);
    assert_eq!(copy_kinds(&target), ["git", "editor_backup"], "{target}");
    let copies = nearby_copies(&target);
    assert!(copies.iter().all(|copy| copy["fails"] == true), "{target}");
    let found_backup = copies
        .iter()
        .find(|copy| copy["kind"] == "editor_backup")
        .unwrap();
    assert_eq!(found_backup["path"], path_str(&backup), "{target}");
    assert!(
        target["not_checked"]
            .as_array()
            .unwrap()
            .contains(&Value::from("git_clones_and_forks")),
        "{target}"
    );
    let plain = tempfile::tempdir().unwrap();
    let alone = write_file(plain.path(), "data");
    let without = dry_run_target(&["--dry-run", "--json", path_str(&alone)]);
    assert_eq!(
        target["verdict"], without["verdict"],
        "copies are not physics"
    );
    assert!(backup.exists());

    let log = dir.path().join("erase.log");
    let erased = run(&["-f", "--log", path_str(&log), path_str(&file)], "");
    assert_exit(&erased, 0);
    let record = &log_records_of(&log, "target")[0];
    assert_eq!(copy_kinds(record), ["git", "editor_backup"], "{record}");
    assert!(!String::from_utf8_lossy(&erased.stderr).contains("note: assessment:"));
    assert!(backup.exists(), "a found copy is reported, never erased");
}

#[test]
fn recursive_output_does_not_grow_with_successful_entries() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let tree = make_tree(dir.path(), "tree", 1000);
    let out = run(&["-rf", path_str(&tree)], "");
    assert_exit(&out, 0);
    assert!(!tree.exists());
    let stderr = String::from_utf8_lossy(&out.stderr);
    // one card for the whole tree.
    assert_eq!(stderr.matches("  not checked: ").count(), 1, "{stderr}");
    assert!(!stderr.contains("note: assessment:"), "{stderr}");
    // a run past ten seconds without a terminal adds up to nine `progress:` lines, one per tenth,
    // however many entries there are; a loaded machine gets there.
    let lines = stderr
        .lines()
        .filter(|line| !line.starts_with("progress: "))
        .count();
    assert!(lines < 10, "{stderr}");
}

#[cfg(unix)]
#[test]
fn dangling_link_removes_the_link_only_and_does_not_need_target_facts() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(dir.path().join("missing"), &link).unwrap();
    let target = dry_run_target(&["--dry-run", "--json", path_str(&link)]);
    assert_eq!(target["kind"], "link");
    assert_eq!(target["verdict"]["level"], "link_only", "{target}");
    assert_eq!(target["verdict"]["causes"], serde_json::json!(["link"]));
    assert_eq!(target["facts"]["filesystem"], Value::Null, "{target}");
    assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
    let log = dir.path().join("erase.log");
    let erased = run(&["-f", "--log", path_str(&log), path_str(&link)], "");
    assert_exit(&erased, 0);
    let record = &log_records_of(&log, "target")[0];
    assert_eq!(record["verdict"]["level"], "link_only", "{record}");
    let entry = &log_records_of(&log, "entry")[0];
    assert_eq!(entry["kind"], "link");
    assert_eq!(entry["result"], "removed");
    assert_eq!(entry["overwritten"], false);
}

#[test]
fn excluded_tree_has_explicitly_incomplete_coverage() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let tree = make_tree(dir.path(), "tree", 2);
    let target = dry_run_target(&[
        "-r",
        "--dry-run",
        "--json",
        "--exclude",
        "f0.txt",
        path_str(&tree),
    ]);
    assert_eq!(target["coverage"]["complete"], false, "{target}");
    assert_eq!(target["coverage"]["excluded"], 1, "{target}");
    assert_eq!(target["coverage"]["kept_dirs"], 1, "{target}");
    assert_eq!(target["counts"]["files"], 1, "{target}");
    assert_eq!(target["not_checked"][0], "excluded_entries", "{target}");
    assert_eq!(fs::read_dir(tree).unwrap().count(), 2);
}
