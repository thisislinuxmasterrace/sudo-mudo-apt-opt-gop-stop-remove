//! changes between the card and its answer must not expand the selected work.
#![cfg(unix)]

mod common;

use std::fs;

use common::terminal::{Step, run_on_terminal};
use common::*;

fn changed(args: &[&str], change: impl FnOnce()) {
    let mut cmd = command();
    cmd.env("TERM", "dumb").arg("--json").args(args);
    let out = run_on_terminal(cmd, vec![Step::Run(Box::new(change)), Step::Type("y\n")]);
    assert_exit(&out, 4);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("changed since the preview"), "{stderr}");
    assert!(stderr.contains("nothing was erased"), "{stderr}");
    let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["errors"][0]["code"], "selection_changed");
    for target in doc["targets"].as_array().unwrap() {
        assert!(target["result"].is_null(), "{doc}");
    }
}

#[test]
fn newly_added_entries_cannot_bypass_a_strict_question() {
    crate::common::require_sudo!();
    let root = tempfile::tempdir().unwrap();
    let first = write_file(root.path(), "first");
    let tree = root.path().join("tree");
    fs::create_dir(&tree).unwrap();
    let file = write_file(&tree, "selected");
    let log = root.path().join("audit");
    changed(
        &[
            "-r",
            "--log",
            path_str(&log),
            path_str(&first),
            path_str(&tree),
        ],
        || {
            for i in 0..1001 {
                std::os::unix::fs::symlink("missing", tree.join(i.to_string())).unwrap();
            }
        },
    );
    assert!(!log.exists());
    assert_eq!(fs::read(first).unwrap(), b"sensitive data");
    assert_eq!(fs::read(file).unwrap(), b"sensitive data");
    assert_eq!(fs::read_dir(tree).unwrap().count(), 1002);
}

#[test]
fn removed_and_renamed_children_stop_the_whole_selection() {
    crate::common::require_sudo!();
    for inside in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let tree = root.path().join("tree");
        fs::create_dir(&tree).unwrap();
        let file = write_file(&tree, "one");
        let sibling = write_file(&tree, "two");
        let moved = if inside { tree.as_path() } else { root.path() }.join("saved");
        changed(&["-r", path_str(&tree)], || {
            fs::rename(&file, &moved).unwrap()
        });
        assert_eq!(fs::read(sibling).unwrap(), b"sensitive data");
        assert_eq!(fs::read(moved).unwrap(), b"sensitive data");
    }
}

#[test]
fn a_changed_length_invalidates_a_named_file_and_a_tree() {
    crate::common::require_sudo!();
    for single in [false, true] {
        for bytes in [1, 65546] {
            let root = tempfile::tempdir().unwrap();
            let file = write_file(root.path(), "file");
            let target = if single { &file } else { root.path() };
            let data = vec![42; bytes];
            changed(&["-r", path_str(target)], || {
                fs::write(&file, &data).unwrap()
            });
            assert_eq!(fs::read(file).unwrap(), data);
        }
    }
}

#[test]
fn a_same_size_replacement_is_kept_for_every_argument_order_and_nul_lists() {
    crate::common::require_sudo!();
    for ordering in 0..4 {
        let root = tempfile::tempdir().unwrap();
        let tree = root.path().join("tree");
        fs::create_dir(&tree).unwrap();
        let file = write_bytes(&tree, "work", b"before");
        let replacement = write_bytes(root.path(), "save", b"after!");
        let list = root.path().join("list");
        fs::write(&list, format!("{}\0{}\0", file.display(), tree.display())).unwrap();
        let args = match ordering {
            0 => vec!["-r", path_str(&tree)],
            1 => vec!["-r", path_str(&file), path_str(&tree)],
            2 => vec!["-r", path_str(&tree), path_str(&file)],
            _ => vec!["-r", "-0", "--files-from", path_str(&list)],
        };
        changed(&args, || fs::rename(&replacement, &file).unwrap());
        assert_eq!(fs::read(file).unwrap(), b"after!");
    }
}

#[test]
fn a_file_cannot_turn_into_a_directory_after_the_question() {
    crate::common::require_sudo!();
    let root = tempfile::tempdir().unwrap();
    let file = write_file(root.path(), "work");
    let saved = root.path().join("saved");
    changed(&[path_str(&file)], || {
        fs::rename(&file, &saved).unwrap();
        fs::create_dir(&file).unwrap();
        write_file(&file, "new");
    });
    for item in [saved, file.join("new")] {
        assert_eq!(fs::read(item).unwrap(), b"sensitive data");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn paths_too_long_to_count_are_refused_before_any_changes() {
    use std::io::Read;
    crate::common::require_sudo!();
    let root = tempfile::tempdir().unwrap();
    let tree = root.path().join("tree");
    fs::create_dir(&tree).unwrap();
    let mut sentinel = fs::File::open(write_file(&tree, "data")).unwrap();
    let component = "x".repeat(230);
    let parent = root.path().join("outer");
    for _ in 0..19 {
        fs::create_dir(&parent).unwrap();
        fs::rename(&tree, parent.join(&component)).unwrap();
        fs::rename(&parent, &tree).unwrap();
    }
    let top = write_file(&tree, "top");
    for out in [
        common::terminal::answer(&["-r", path_str(&tree)], &["y\n"]),
        run(&["-ry", path_str(&tree)], ""),
    ] {
        assert_exit(&out, 1);
        let text = String::from_utf8_lossy(&out.stderr);
        assert!(text.contains("could not count"), "{text}");
        assert!(!text.contains("[y/N/?]"), "{text}");
        assert_eq!(fs::read(&top).unwrap(), b"sensitive data");
    }
    let mut contents = Vec::new();
    sentinel.read_to_end(&mut contents).unwrap();
    assert_eq!(contents, b"sensitive data");
    assert!(tree.exists());
}

#[test]
fn a_non_utf8_option_value_does_not_hide_a_misplaced_mode() {
    use std::os::unix::ffi::OsStrExt;
    let out = command()
        .arg(std::ffi::OsStr::from_bytes(b"--log=\xff"))
        .args(["-n", "check", "other"])
        .output()
        .unwrap();
    assert_exit(&out, 2);
    assert!(String::from_utf8_lossy(&out.stderr).contains("./check"));
}

#[test]
fn a_mode_after_options_needs_an_explicit_file_spelling() {
    crate::common::require_sudo!();
    let root = tempfile::tempdir().unwrap();
    let cwd = Some(root.path());
    let other = write_file(root.path(), "other");
    for word in ["check", "free-space", "vault"] {
        let file = write_file(root.path(), word);
        for args in [
            vec!["-y", word, "other"],
            vec!["--color", "never", "-qf", word, "other"],
            vec!["--json", "-y", "--log", "new", word, "--", "other"],
        ] {
            let out = run_in(cwd, &args, "");
            assert_exit(&out, 2);
            assert!(String::from_utf8_lossy(&out.stderr).contains(&format!("./{word}")));
            assert_eq!(fs::read(&other).unwrap(), b"sensitive data");
            assert_eq!(fs::read(&file).unwrap(), b"sensitive data");
            assert!(!root.path().join("new").exists());
        }
        for args in [
            vec!["-n", "--", word],
            vec!["-n", "other", word],
            vec!["-n", "--log", word, "--", word],
        ] {
            assert_exit(&run_in(cwd, &args, ""), 0);
        }
        assert_exit(&run_in(cwd, &["-n", &format!("./{word}")], ""), 0);
    }
}
