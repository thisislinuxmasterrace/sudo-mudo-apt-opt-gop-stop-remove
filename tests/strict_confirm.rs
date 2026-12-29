// the question of a large run: above 1000 entries or 10 gib for the whole run, the name of the one
// target or the entry count is typed instead of y, with one try. the card names three targets and
// counts the rest. the questions are asked on a terminal only, so the answers are typed there.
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
fn ordinary_answers_never_confirm_a_large_tree_with_the_same_name() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let mut tree = make_light_tree(dir.path(), "tree", 1000);
    for name in ["n", "no", "y", "yes", "N", "No", "Y", "yEs"] {
        let target = dir.path().join(name);
        fs::rename(&tree, &target).unwrap();
        tree = target;
        let out = answer(&["-r", path_str(&tree)], &[&format!("{name}\n")]);
        assert_exit(&out, 3);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("type 1,001 to confirm"), "{stderr}");
        assert_eq!(fs::read_dir(&tree).unwrap().count(), 1000);
    }
}

#[test]
fn large_recursive_erase_needs_the_directory_name() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path().join("tree");
    fs::create_dir(&tree).unwrap();
    for index in 0..1001 {
        write_file(&tree, &format!("f{index}.txt"));
    }

    let answered_yes = answer(&["-r", path_str(&tree)], &["y\n"]);

    assert_exit(&answered_yes, 3);
    let stderr = String::from_utf8_lossy(&answered_yes.stderr);
    assert!(
        stderr.ends_with(
            "erase 1 directory (1,002 entries, 13.7 kib)? type tree to confirm [?]: y\nthe name did not match; nothing was erased\n"
        ),
        "{stderr}"
    );
    assert_eq!(fs::read_dir(&tree).unwrap().count(), 1001);

    let answered_name = answer(&["-r", path_str(&tree)], &["tree\n"]);

    assert_exit(&answered_name, 0);
    assert!(!tree.exists());
}

#[test]
fn the_card_names_three_targets_and_the_details_list_them_all() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let files: Vec<_> = (0..23)
        .map(|index| write_file(dir.path(), &format!("f{index:02}.txt")))
        .collect();
    let args: Vec<&str> = files.iter().map(|file| path_str(file)).collect();

    let out = answer(&args, &["?\n", "n\n"]);

    assert_exit(&out, 3);
    let stderr = String::from_utf8_lossy(&out.stderr);
    let (card, details) = stderr
        .split_once("erase 23 files (322 bytes)? [y/N/?] ?\n")
        .unwrap_or_else(|| panic!("{stderr}"));
    for file in &files[..3] {
        assert!(
            card.contains(&format!("  {}  14 bytes\n", file.display())),
            "{stderr}"
        );
    }
    assert!(card.contains("  and 20 more (? lists them)\n"), "{stderr}");
    for file in &files[3..] {
        assert!(!card.contains(path_str(file)), "{stderr}");
        assert!(
            details.contains(&format!("    {}  14 bytes\n", file.display())),
            "{stderr}"
        );
    }
    assert!(
        stderr.ends_with("erase 23 files (322 bytes)? [y/N/?] n\nnothing was erased\n"),
        "{stderr}"
    );
    assert!(files.iter().all(|file| file.exists()));
}

#[test]
fn one_thousand_objects_take_yes() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let tree = make_light_tree(dir.path(), "tree", 999);

    let out = answer(&["-r", path_str(&tree)], &["y\n"]);

    assert_exit(&out, 0);
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("(1,000 entries, 140 bytes)? [y/N/?] y\n")
    );
    assert!(!tree.exists());
}

#[test]
fn one_thousand_one_objects_need_the_name() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let tree = make_light_tree(dir.path(), "tree", 1000);

    let answered_yes = answer(&["-r", path_str(&tree)], &["y\n"]);

    assert_exit(&answered_yes, 3);
    assert!(
        String::from_utf8_lossy(&answered_yes.stderr)
            .contains("(1,001 entries, 140 bytes)? type tree to confirm [?]: y\n")
    );
    assert_eq!(fs::read_dir(&tree).unwrap().count(), 1000);

    let answered_name = answer(&["-r", path_str(&tree)], &["tree\n"]);

    assert_exit(&answered_name, 0);
    assert!(!tree.exists());
}

#[test]
fn several_targets_are_confirmed_by_the_entry_count_of_the_whole_run() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    // each path is under the limit (602 and 501 entries), the run is over it (1103).
    let big = make_light_tree(dir.path(), "big", 601);
    let small = make_light_tree(dir.path(), "small", 500);
    let args = ["-r", path_str(&big), path_str(&small)];

    // no target is confirmed by its own name, and the one try is over.
    let wrong = answer(&args, &["big\n", "1103\n"]);

    assert_exit(&wrong, 3);
    let stderr = String::from_utf8_lossy(&wrong.stderr);
    assert!(
        stderr.ends_with(
            "erase 2 directories (1,103 entries, 280 bytes)? type 1,103 to confirm [?]: big\nthe number did not match; nothing was erased\n"
        ),
        "{stderr}"
    );
    assert_eq!(fs::read_dir(&big).unwrap().count(), 601);
    assert_eq!(fs::read_dir(&small).unwrap().count(), 500);

    // the count may be typed without its comma, and confirms the whole run at once.
    let right = answer(&args, &["1103\n"]);

    assert_exit(&right, 0);
    assert!(!big.exists());
    assert!(!small.exists());
}

#[test]
fn the_size_limit_holds_for_a_file_without_r() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    // sparse: the size is counted, nothing is written before the question.
    let file = dir.path().join("disk.img");
    fs::File::create(&file)
        .unwrap()
        .set_len(10 * 1024 * 1024 * 1024 + 1)
        .unwrap();
    let small = write_file(dir.path(), "small");

    let out = answer(&[path_str(&file)], &["y\n"]);

    assert_exit(&out, 3);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.ends_with(
            "erase 1 file (10.0 gib)? type disk.img to confirm [?]: y\nthe name did not match; nothing was erased\n"
        ),
        "{stderr}"
    );
    assert!(file.exists());

    // with a second target the whole run is confirmed by its entry count.
    let both = answer(&[path_str(&file), path_str(&small)], &["disk.img\n"]);
    assert_exit(&both, 3);
    assert!(
        String::from_utf8_lossy(&both.stderr).contains("? type 2 to confirm [?]: disk.img\n"),
        "{}",
        String::from_utf8_lossy(&both.stderr)
    );
    assert!(file.exists() && small.exists());
}

#[test]
fn a_question_mark_at_the_typed_question_shows_the_details_and_asks_again() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let tree = make_light_tree(dir.path(), "tree", 1000);

    let out = answer(&["-r", path_str(&tree)], &["?\n", "tree\n"]);

    assert_exit(&out, 0);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("type tree to confirm [?]: ?\n  details\n"),
        "{stderr}"
    );
    assert!(
        stderr.contains("type tree to confirm [?]: tree\n"),
        "{stderr}"
    );
    assert!(!tree.exists());
}

#[test]
fn small_recursive_erase_still_takes_yes() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path().join("tree");
    fs::create_dir(&tree).unwrap();
    write_file(&tree, "a.txt");

    let out = answer(&["-r", path_str(&tree)], &["y\n"]);

    assert_exit(&out, 0);
    assert!(!tree.exists());
}
