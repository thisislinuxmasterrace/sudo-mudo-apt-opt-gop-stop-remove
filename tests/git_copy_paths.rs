//! exact paths and partial coverage in the git check.
#![cfg(unix)]

mod common;

use common::*;
use serde_json::Value;
use std::fs;
use std::path::Path;

fn check(path: &Path, kind: &str, extra: &[&str], expected: i32) -> Value {
    let out = command()
        .args(["check", "--json", "--fail-on", kind])
        .args(extra)
        .arg("--")
        .arg(path)
        .output()
        .unwrap();
    assert_exit(&out, expected);
    let document: Value = serde_json::from_slice(&out.stdout).unwrap();
    document["targets"][0].clone()
}

fn git_entries(target: &Value) -> Vec<&Value> {
    target["copies"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["kind"] == "git")
        .collect()
}

#[test]
fn keeping_part_of_git_keeps_the_index_finding() {
    require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    write_file(root, "secret");
    git(root, &["add", "secret"]);
    let dot_git = root.join(".git");
    for (path, pattern) in [
        (root, ".git/objects"),
        (root, ".git/*"),
        (dot_git.as_path(), "objects"),
        (dot_git.as_path(), "*"),
    ] {
        let target = check(path, "git", &["--exclude", pattern], 5);
        let entries = git_entries(&target);
        assert_eq!(entries.len(), 1, "{target}");
        assert_eq!(entries[0]["erased_with_target"], false, "{target}");
        assert_eq!(entries[0]["tracked"], true, "{target}");
        assert_eq!(entries[0]["fails"], true, "{target}");
    }
    let target = check(root, "git", &["--exclude", "secret"], 0);
    assert_eq!(git_entries(&target)[0]["erased_with_target"], true);
}

#[test]
fn removing_a_link_to_git_objects_does_not_remove_the_object_store() {
    require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    write_file(&repo, "secret");
    git(&repo, &["add", "secret"]);
    let dot_git = repo.join(".git");
    let objects = dir.path().join("objects");
    fs::rename(dot_git.join("objects"), &objects).unwrap();
    std::os::unix::fs::symlink(&objects, dot_git.join("objects")).unwrap();
    for path in [&repo, &dot_git] {
        let target = check(path, "git", &[], 5);
        let entry = git_entries(&target)[0];
        assert_eq!(entry["erased_with_target"], false, "{target}");
        assert_eq!(entry["tracked"], true, "{target}");
    }
}

#[test]
fn a_named_file_finds_git_and_sync_above_sixty_four_ancestors() {
    require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Dropbox");
    fs::create_dir(&root).unwrap();
    git(&root, &["init", "-q"]);
    for depth in [63, 64, 65] {
        let parent = root.join("a/".repeat(depth));
        fs::create_dir_all(&parent).unwrap();
        let path = write_file(&parent, "secret");
        git(&root, &["add", "."]);
        for kind in ["git", "sync"] {
            let target = check(&path, kind, &[], 5);
            assert!(
                target["copies"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|entry| entry["kind"] == kind && entry["fails"] == true),
                "{target}"
            );
        }
    }
}

#[test]
fn whitespace_is_part_of_a_git_path_in_the_index_and_history() {
    require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    let files = [" ", " \t", "  \n", "\\", ":(glob)*"].map(|name| write_file(root, name));
    git(root, &["add", "."]);
    for file in &files {
        let target = check(file, "git", &[], 5);
        let entry = git_entries(&target)[0];
        assert_eq!(entry["tracked"], true, "{target}");
        assert_eq!(entry["staged"], true, "{target}");
    }
    git(root, &["commit", "-q", "-m", "paths"]);
    for file in &files {
        let target = check(file, "git", &[], 5);
        assert_eq!(git_entries(&target)[0]["in_history"], true, "{target}");
    }
}

#[test]
#[cfg(target_os = "linux")]
fn git_compares_non_utf8_names_without_replacing_bytes() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    let path = root.join(OsStr::from_bytes(b"key\xff"));
    fs::write(&path, b"secret").unwrap();
    git(root, &["add", "."]);
    let target = check(&path, "git", &[], 5);
    assert_eq!(git_entries(&target)[0]["staged"], true, "{target}");
    let other = write_file(root, "key\u{fffd}");
    assert!(git_entries(&check(&other, "git", &[], 0)).is_empty());
}

#[test]
fn a_file_does_not_match_children_of_a_former_directory() {
    require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    let path = root.join("private");
    fs::create_dir(&path).unwrap();
    write_file(&path, "key");
    git(root, &["add", "."]);
    fs::rename(&path, root.join("elsewhere")).unwrap();
    write_file(root, "private");
    let target = check(&path, "git", &[], 0);
    assert!(git_entries(&target).is_empty(), "{target}");
    git(root, &["commit", "-q", "-m", "child"]);
    git(root, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    let target = check(&path, "git", &[], 0);
    assert!(git_entries(&target).is_empty(), "{target}");
    git(root, &["add", "private"]);
    let target = check(&path, "git", &[], 5);
    let entry = git_entries(&target)[0];
    assert_eq!(entry["tracked"], true, "{target}");
    assert_eq!(entry["in_history"], false, "{target}");
    assert_eq!(entry["staged"], true, "{target}");
    git(root, &["commit", "-q", "-m", "file"]);
    let target = check(&path, "git", &[], 5);
    let entry = git_entries(&target)[0];
    assert_eq!(entry["in_history"], true, "{target}");
    assert_eq!(entry["remote"], "not_seen", "{target}");
}

#[test]
fn a_directory_does_not_match_a_former_file_at_the_same_path() {
    require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    let path = write_file(root, "private");
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", "file"]);
    fs::rename(&path, root.join("elsewhere")).unwrap();
    fs::create_dir(&path).unwrap();
    let child = write_file(&path, "key");
    let target = check(&path, "git", &[], 0);
    assert!(git_entries(&target).is_empty(), "{target}");
    git(root, &["add", "private"]);
    git(root, &["commit", "-q", "-m", "child"]);
    fs::write(&child, b"changed").unwrap();
    git(root, &["commit", "-qam", "another change to the child"]);
    fs::rename(&child, root.join("child")).unwrap();
    fs::remove_dir(&path).unwrap();
    fs::rename(root.join("elsewhere"), &path).unwrap();
    let target = check(&path, "git", &[], 5);
    let entry = git_entries(&target)[0];
    assert_eq!(entry["tracked"], false, "{target}");
    assert_eq!(entry["in_history"], true, "{target}");
}

#[test]
fn a_hidden_root_diff_cannot_hide_a_file_in_the_first_commit() {
    require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    let path = write_file(root, "first");
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", "file"]);
    git(root, &["rm", "-q", "--cached", "first"]);
    git(root, &["config", "log.showRoot", "false"]);
    let target = check(&path, "git", &[], 5);
    let entry = git_entries(&target)[0];
    assert_eq!(entry["tracked"], false, "{target}");
    assert_eq!(entry["in_history"], true, "{target}");
}

#[test]
fn intent_to_add_tracks_a_path_without_staging_the_file() {
    require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    let tree = root.join("work");
    fs::create_dir(&tree).unwrap();
    let path = write_file(&tree, "new");
    git(root, &["add", "-N", "work/new"]);
    for item in [&path, &tree] {
        let target = check(item, "git", &[], 5);
        let entry = git_entries(&target)[0];
        assert_eq!(entry["tracked"], true, "{target}");
        assert_eq!(entry["in_history"], false, "{target}");
        assert_eq!(entry["staged"], false, "{target}");
    }
    let empty = write_bytes(&tree, "empty", b"");
    git(root, &["add", "work/empty"]);
    for item in [&empty, &tree] {
        let target = check(item, "git", &[], 5);
        assert_eq!(git_entries(&target)[0]["staged"], true, "{target}");
    }
}

#[test]
fn the_fifth_nested_query_is_a_limit_and_findings_still_count() {
    require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for n in 0..5 {
        let repo = root.join(n.to_string());
        fs::create_dir(&repo).unwrap();
        git(&repo, &["init", "-q"]);
    }
    let extra = ["--exclude", ".git"];
    let target = check(root, "git", &extra, 6);
    assert!(git_entries(&target).is_empty(), "{target}");
    check(root, "sync", &extra, 0);
    for n in 0..5 {
        let repo = root.join(n.to_string());
        write_file(&repo, "secret");
        git(&repo, &["add", "."]);
    }
    let target = check(root, "git", &extra, 5);
    assert_eq!(git_entries(&target).len(), 4, "{target}");
    let gaps = target["could_not_check"].as_array().unwrap();
    assert!(
        gaps.iter().any(|gap| gap == "git_repository_limit"),
        "{target}"
    );
    assert!(!gaps.iter().any(|gap| gap == "git"), "{target}");
}
