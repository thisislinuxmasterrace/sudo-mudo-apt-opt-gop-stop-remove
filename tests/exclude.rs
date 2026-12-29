// --exclude globs with -r.
// run in the vm only (tests erase files): cargo test --locked --test exclude
mod common;

use std::fs;

use common::*;

#[test]
fn exclude_keeps_matching_entries_and_their_directory() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path().join("tree");
    fs::create_dir_all(tree.join("skip")).unwrap();
    let log = write_file(&tree, "a.log");
    let skipped = write_file(&tree.join("skip"), "b.txt");
    let erased = write_file(&tree, "c.txt");
    let args = ["-r", "--exclude", "*.log", "--exclude", "skip"];

    let mut dry_args = args.to_vec();
    dry_args.extend(["--dry-run", path_str(&tree)]);
    let dry = run(&dry_args, "");
    assert_exit(&dry, 0);
    let dry_stdout = String::from_utf8_lossy(&dry.stdout);
    assert!(
        dry_stdout.contains("    - kept by --exclude: *.log, skip; tree itself stays\n"),
        "{dry_stdout}"
    );
    assert!(
        dry_stdout.contains("what --exclude keeps (2 entries)"),
        "{dry_stdout}"
    );
    assert!(erased.exists());

    let mut erase_args = args.to_vec();
    erase_args.extend(["-f", path_str(&tree)]);
    let out = run(&erase_args, "");

    assert_exit(&out, 0);
    assert!(String::from_utf8_lossy(&out.stderr).contains("2 entries excluded by --exclude"));
    assert!(log.exists());
    assert!(skipped.exists());
    assert!(!erased.exists());
    assert!(tree.exists());
}

/// a tree that fails still names its excluded entries, before the line that says it was kept.
#[cfg(unix)]
#[test]
fn failed_tree_still_reports_its_excluded_entries() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path().join("tree");
    fs::create_dir(&tree).unwrap();
    let kept = write_file(&tree, "keep.log");
    let erased = write_file(&tree, "gone.txt");
    let pipe = tree.join("pipe");
    nix::unistd::mkfifo(&pipe, nix::sys::stat::Mode::S_IRUSR).unwrap();

    let out = run(&["-r", "-f", "--exclude", "keep.log", path_str(&tree)], "");

    assert_exit(&out, 4);
    let stderr = String::from_utf8_lossy(&out.stderr);
    let warning = format!("kept {}: 1 entry excluded by --exclude", path_str(&tree));
    // the fifo has its own error; the run ends with one summary instead of a line for the tree. the
    // total counts the fifo too, so the erased file, the fifo and the tree add up to it.
    let failure =
        "not finished: erased 1 of 3 entries; kept 1 entry and the directory that holds it\n";
    let warning_at = stderr.find(&warning).unwrap_or_else(|| panic!("{stderr}"));
    let failure_at = stderr.find(failure).unwrap_or_else(|| panic!("{stderr}"));
    assert!(warning_at < failure_at, "{stderr}");
    assert!(kept.exists() && pipe.exists() && tree.exists());
    assert!(!erased.exists());
}

#[cfg(unix)]
#[test]
fn an_exclusion_does_not_hide_a_refused_entry() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path().join("tree");
    fs::create_dir(&tree).unwrap();
    let kept = write_file(&tree, "keep");
    let pipe = tree.join("pipe");
    nix::unistd::mkfifo(&pipe, nix::sys::stat::Mode::S_IRUSR).unwrap();
    for out in [
        common::terminal::answer(&["-r", "--exclude", "keep", path_str(&tree)], &["y\n"]),
        run(&["-ry", "--exclude", "keep", path_str(&tree)], ""),
    ] {
        assert_exit(&out, 4);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(!stderr.contains("nothing to erase"), "{stderr}");
        assert!(stderr.contains("not a regular file"), "{stderr}");
        assert!(pipe.exists() && kept.exists());
    }
}

#[test]
fn exclude_trailing_slash_means_the_name_at_any_depth() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path().join("tree");
    fs::create_dir_all(tree.join("build")).unwrap();
    fs::create_dir_all(tree.join("sub/build")).unwrap();
    let top = write_file(&tree.join("build"), "top.txt");
    let nested = write_file(&tree.join("sub/build"), "nested.txt");
    let erased = write_file(&tree, "c.txt");

    let out = run(&["-r", "-f", "--exclude", "build/", path_str(&tree)], "");

    assert_exit(&out, 0);
    assert!(top.exists());
    assert!(nested.exists());
    assert!(!erased.exists());
    assert!(fs::symlink_metadata(tree.join("sub")).is_ok());
}

#[test]
fn exclude_refuses_an_absolute_pattern() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path().join("tree");
    fs::create_dir(&tree).unwrap();
    let file = write_file(&tree, "a.txt");

    let out = run(
        &["-r", "-f", "--exclude", "/tree/a.txt", path_str(&tree)],
        "",
    );

    assert_exit(&out, 2);
    assert!(file.exists());
}

#[test]
fn exclude_never_applies_to_the_argument() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path().join("tree");
    fs::create_dir(&tree).unwrap();
    write_file(&tree, "a.txt");

    let out = run(&["-r", "-f", "--exclude", "tree", path_str(&tree)], "");

    assert_exit(&out, 0);
    assert!(!tree.exists());
}

#[test]
fn exclude_without_recursive_is_an_argument_error() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "a.txt");

    let out = run(&["-f", "--exclude", "*.log", path_str(&file)], "");

    assert_exit(&out, 2);
    assert!(file.exists());
}
