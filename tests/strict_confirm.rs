// strict confirmation for big -r runs: type the directory name instead of y. the questions are asked
// on a terminal only, so the answers are typed there.
// run in the vm only (tests erase files): cargo test --locked --test strict_confirm
#![cfg(unix)]

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::terminal::answer;
use common::*;

/// like `make_tree`, `entries` children plus the directory itself. the limit counts files and
/// directories alike, and each erased file costs an fsync, so all but ten children are empty
/// directories. `large_recursive_erase_needs_the_directory_name` keeps a tree of files only.
fn make_light_tree(root: &Path, name: &str, entries: usize) -> PathBuf {
    let tree = make_tree(root, name, entries.min(10));
    for index in 10..entries {
        fs::create_dir(tree.join(format!("d{index}"))).unwrap();
    }
    tree
}

#[test]
fn large_recursive_erase_needs_the_directory_name() {
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path().join("tree");
    fs::create_dir(&tree).unwrap();
    for index in 0..1001 {
        write_file(&tree, &format!("f{index}.txt"));
    }

    let answered_yes = answer(&["-r", path_str(&tree)], &["y\n"]);

    assert_exit(&answered_yes, 3);
    let stderr = String::from_utf8_lossy(&answered_yes.stderr);
    assert!(stderr.contains("this is a large erase (1002 objects"));
    assert!(stderr.contains("type the name of the directory (tree)"));
    assert!(stderr.ends_with("to continue: y\nthe name did not match; nothing was erased\n"));
    assert_eq!(fs::read_dir(&tree).unwrap().count(), 1001);

    let answered_name = answer(&["-r", path_str(&tree)], &["tree\n"]);

    assert_exit(&answered_name, 0);
    assert!(!tree.exists());
}

#[test]
fn confirmation_lists_the_first_twenty_paths_and_counts_the_rest() {
    let dir = tempfile::tempdir().unwrap();
    let files: Vec<_> = (0..23)
        .map(|index| write_file(dir.path(), &format!("f{index:02}.txt")))
        .collect();
    let args: Vec<&str> = files.iter().map(|file| path_str(file)).collect();

    let out = answer(&args, &["n\n"]);

    assert_exit(&out, 3);
    let stderr = String::from_utf8_lossy(&out.stderr);
    // storage warnings may name every path later, so only the target list is checked.
    let list = stderr
        .split_once("targets, erased permanently")
        .and_then(|(_, rest)| rest.split_once("... and 3 more"))
        .map(|(list, _)| list)
        .unwrap_or_else(|| panic!("{stderr}"));
    for file in &files[..20] {
        assert!(list.contains(path_str(file)), "{stderr}");
    }
    for file in &files[20..] {
        assert!(!list.contains(path_str(file)), "{stderr}");
    }
    assert!(
        stderr.ends_with("[y/N] n\nnothing was erased\n"),
        "{stderr}"
    );
    assert!(files.iter().all(|file| file.exists()));
}

#[test]
fn one_thousand_objects_take_yes() {
    let dir = tempfile::tempdir().unwrap();
    let tree = make_light_tree(dir.path(), "tree", 999);

    let out = answer(&["-r", path_str(&tree)], &["y\n"]);

    assert_exit(&out, 0);
    assert!(!tree.exists());
}

#[test]
fn one_thousand_one_objects_need_the_name() {
    let dir = tempfile::tempdir().unwrap();
    let tree = make_light_tree(dir.path(), "tree", 1000);

    let answered_yes = answer(&["-r", path_str(&tree)], &["y\n"]);

    assert_exit(&answered_yes, 3);
    assert!(String::from_utf8_lossy(&answered_yes.stderr).contains("(1001 objects"));
    assert_eq!(fs::read_dir(&tree).unwrap().count(), 1000);

    let answered_name = answer(&["-r", path_str(&tree)], &["tree\n"]);

    assert_exit(&answered_name, 0);
    assert!(!tree.exists());
}

#[test]
fn mixed_run_asks_continue_after_the_large_name() {
    let dir = tempfile::tempdir().unwrap();
    let big = make_light_tree(dir.path(), "big", 1001);
    let small = make_tree(dir.path(), "small", 2);

    // the second question gets end of input.
    let without_continue = answer(&["-r", path_str(&big), path_str(&small)], &["big\n"]);

    assert_exit(&without_continue, 3);
    assert!(
        String::from_utf8_lossy(&without_continue.stderr)
            .ends_with("continue? [y/N] \nnothing was erased (no answer)\n")
    );
    assert_eq!(fs::read_dir(&big).unwrap().count(), 1001);
    assert_eq!(fs::read_dir(&small).unwrap().count(), 2);

    let with_continue = answer(&["-r", path_str(&big), path_str(&small)], &["big\n", "y\n"]);

    assert_exit(&with_continue, 0);
    assert!(!big.exists());
    assert!(!small.exists());
}

#[test]
fn total_over_the_limit_asks_the_name_of_the_largest_path() {
    let dir = tempfile::tempdir().unwrap();
    // each path is under the limit (602 and 501 objects), the run is over it (1103).
    let big = make_light_tree(dir.path(), "big", 601);
    let small = make_light_tree(dir.path(), "small", 500);
    let args = ["-r", path_str(&big), path_str(&small)];

    // a wrong name ends the run at once: the second answer is never asked for.
    let wrong_name = answer(&args, &["small\n", "y\n"]);

    assert_exit(&wrong_name, 3);
    assert!(!String::from_utf8_lossy(&wrong_name.stderr).contains("continue?"));
    assert_eq!(fs::read_dir(&big).unwrap().count(), 601);
    assert_eq!(fs::read_dir(&small).unwrap().count(), 500);

    let right_name = answer(&args, &["big\n", "y\n"]);

    assert_exit(&right_name, 0);
    assert!(!big.exists());
    assert!(!small.exists());
}

#[test]
fn small_recursive_erase_still_takes_yes() {
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path().join("tree");
    fs::create_dir(&tree).unwrap();
    write_file(&tree, "a.txt");

    let out = answer(&["-r", path_str(&tree)], &["y\n"]);

    assert_exit(&out, 0);
    assert!(!tree.exists());
}
