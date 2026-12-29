// the card on each stream, the question after it, and machine-readable stream boundaries. the
// verdict and `not checked:` follow the storage of the test directory and are tested elsewhere.
mod common;

use common::*;
use std::fs;

/// the card of one file in the test directory, as `card_skeleton` leaves it.
fn file_card(file: &str) -> String {
    format!(
        "  {file}  14 bytes\n\
         \n\
         \x20 no copies of known kinds found (<ran>)\n\
         \x20 <verdict>\n\
         \x20 <not checked>\n"
    )
}

#[test]
fn a_dry_run_prints_the_card_on_stdout_and_says_that_nothing_was_erased() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "data");
    let out = run(&["--dry-run", path_str(&file)], "");
    assert_exit(&out, 0);
    let actual = card_skeleton(&String::from_utf8(out.stdout).unwrap());
    assert_eq!(
        actual,
        format!(
            "{}\ndry run: nothing was erased\n",
            file_card(path_str(&file))
        )
    );
    assert!(
        out.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(fs::read(file).unwrap(), b"sensitive data");
}

#[test]
fn yes_prints_the_card_on_stderr_then_erases() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "data");
    let out = run(&["-y", path_str(&file)], "");
    assert_exit(&out, 0);
    // the result repeats what the card's question would have asked, in the past tense.
    assert_eq!(
        card_skeleton(&String::from_utf8_lossy(&out.stderr)),
        format!("{}erased 1 file (14 bytes)\n", file_card(path_str(&file)))
    );
    assert!(out.stdout.is_empty());
    assert!(!file.exists());
}

#[test]
fn quiet_yes_prints_only_what_was_not_checked() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "data");
    let out = run(&["-yq", "--read-back", path_str(&file)], "");
    assert_exit(&out, 0);
    let stderr = String::from_utf8_lossy(&out.stderr);
    // the runner's volume may keep snapshots, which stay after the erase.
    let lines: Vec<&str> = stderr
        .lines()
        .filter(|line| !line.contains("local snapshot") && !line.contains("shadow cop"))
        .collect();
    assert_eq!(lines.len(), 1, "{stderr}");
    assert!(lines[0].starts_with("not checked: "), "{stderr}");
    assert!(stderr.contains("backup tools"), "{stderr}");
    assert!(!file.exists());
}

#[cfg(unix)]
#[test]
fn the_question_follows_the_card_and_names_the_action_and_size() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "data");
    let out = common::terminal::answer(&[path_str(&file)], &["n\n"]);
    assert_exit(&out, 3);
    let text = card_skeleton(&String::from_utf8_lossy(&out.stderr));
    assert_eq!(
        text,
        format!(
            "{}\nerase 1 file (14 bytes)? [y/N/?] n\nnothing was erased\n",
            file_card(path_str(&file))
        )
    );
    assert!(file.exists());
}

#[cfg(unix)]
#[test]
fn a_question_mark_prints_the_details_and_asks_again() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "data");
    let out = common::terminal::answer(&[path_str(&file)], &["?\n", "y\n"]);
    assert_exit(&out, 0);
    let text = String::from_utf8_lossy(&out.stderr);
    let (before, after) = text
        .split_once("erase 1 file (14 bytes)? [y/N/?] ?\n")
        .unwrap_or_else(|| panic!("{text}"));
    assert!(!before.contains("details"), "{text}");
    assert!(after.starts_with("  details\n"), "{text}");
    assert!(
        after.contains(&format!("    {}  14 bytes\n", file.display())),
        "{text}"
    );
    assert!(after.contains("    not checked: "), "{text}");
    assert!(
        after.contains("\nerase 1 file (14 bytes)? [y/N/?] y\n"),
        "{text}"
    );
    assert!(!file.exists());
}

#[test]
fn verbose_adds_the_details_to_the_dry_run() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "data");
    let out = run(&["-n", "-v", path_str(&file)], "");
    assert_exit(&out, 0);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("\n  details\n"), "{text}");
    assert!(
        text.contains(
            "sudo's log and shell history (the names you typed); attachments in mail and chat"
        ),
        "{text}"
    );
    assert!(text.ends_with("\ndry run: nothing was erased\n"), "{text}");
    assert!(file.exists());
}

#[test]
fn a_backup_erased_in_the_same_run_is_not_offered_as_a_copy() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "notes.txt");
    let backup = write_file(dir.path(), "notes.txt~");
    let alone = run(&["-n", path_str(&file)], "");
    assert_exit(&alone, 0);
    assert!(
        String::from_utf8_lossy(&alone.stdout).contains("    editor backup: "),
        "{}",
        String::from_utf8_lossy(&alone.stdout)
    );
    let both = run(&["-n", path_str(&file), path_str(&backup)], "");
    assert_exit(&both, 0);
    let text = String::from_utf8_lossy(&both.stdout);
    assert!(!text.contains("editor backup:"), "{text}");
    // the document still lists the backup as a copy of the file.
    let json = run(&["-n", "--json", path_str(&file), path_str(&backup)], "");
    assert!(
        String::from_utf8_lossy(&json.stdout).contains("\"kind\":\"editor_backup\""),
        "{}",
        String::from_utf8_lossy(&json.stdout)
    );
}

#[test]
fn excluded_entries_are_a_fact_and_a_place_not_checked() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let tree = make_tree(dir.path(), "tree", 2);
    let out = run(
        &["--dry-run", "-r", "--exclude", "f0.txt", path_str(&tree)],
        "",
    );
    assert_exit(&out, 0);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains(&format!(
            "  {}  1 file, 1 directory, 14 bytes\n    - kept by --exclude: f0.txt; tree itself stays\n",
            tree.display()
        )),
        "{text}"
    );
    assert!(text.contains("what --exclude keeps (1 entry)"), "{text}");
}

#[test]
fn a_tree_whose_every_entry_is_excluded_has_nothing_to_erase() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let tree = make_tree(dir.path(), "tree", 1);
    let out = run(
        &["--dry-run", "-r", "--exclude", "f0.txt", path_str(&tree)],
        "",
    );
    assert_exit(&out, 0);
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "nothing to erase: every entry under tree matches --exclude\n"
    );

    // -y shows the same screen instead of the card; the erase keeps the tree.
    let out = run(&["-y", "-r", "--exclude", "f0.txt", path_str(&tree)], "");
    assert_exit(&out, 0);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.starts_with("nothing to erase: every entry under tree matches --exclude\n"),
        "{stderr}"
    );
    assert!(!stderr.contains("not checked:"), "{stderr}");
    assert!(tree.join("f0.txt").exists());
}

#[test]
fn result_distinguishes_erased_and_excluded_targets() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let erased = write_file(dir.path(), "erase");
    let tree = make_tree(dir.path(), "tree", 1);
    let out = run(
        &[
            "-rf",
            "--exclude",
            "f0.txt",
            path_str(&erased),
            path_str(&tree),
        ],
        "",
    );
    assert_exit(&out, 0);
    let stderr = String::from_utf8_lossy(&out.stderr);
    let result = stderr
        .lines()
        .find(|line| line.starts_with("erased "))
        .unwrap_or_else(|| panic!("{stderr}"));
    // the kept tree is not erased, so the line counts entries: the file of the first target out of
    // the file and the tree.
    assert!(
        result.starts_with("erased 1 of 2 entries")
            && result.ends_with("; 1 directory kept because of --exclude"),
        "{stderr}"
    );
    assert!(!erased.exists());
    assert!(tree.join("f0.txt").exists());
}

#[test]
fn a_tree_kept_by_exclude_still_counts_what_was_erased_in_it() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path().join("tree");
    fs::create_dir(&tree).unwrap();
    let erased = write_file(&tree, "a.txt");
    let kept = write_file(&tree, "b.log");
    let out = run(&["-rf", "--exclude", "*.log", path_str(&tree)], "");
    assert_exit(&out, 0);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!stderr.contains("nothing was erased"), "{stderr}");
    let result = stderr
        .lines()
        .find(|line| line.starts_with("erased "))
        .unwrap_or_else(|| panic!("{stderr}"));
    assert!(
        result.starts_with("erased 1 of 2 entries")
            && result.ends_with("; 1 directory kept because of --exclude"),
        "{stderr}"
    );
    assert!(!erased.exists());
    assert!(kept.exists());
}

#[cfg(unix)]
#[test]
fn incomplete_tree_does_not_get_a_success_footer() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let tree = make_tree(dir.path(), "tree", 1);
    nix::unistd::mkfifo(&tree.join("pipe"), nix::sys::stat::Mode::S_IRUSR).unwrap();
    let out = run(&["-rf", path_str(&tree)], "");
    assert_exit(&out, 4);
    let text = String::from_utf8_lossy(&out.stderr);
    // one error for the fifo, then one summary for the run. the total counts the file, the fifo
    // and the directory, so the erased and kept counts add up to it.
    assert!(
        text.contains(
            "not finished: erased 1 of 3 entries; kept 1 entry and the directory that holds it\n"
        ),
        "{text}"
    );
    assert_eq!(text.matches("error: ").count(), 1, "{text}");
    assert!(
        !text.lines().any(|line| line.starts_with("erased ")),
        "{text}"
    );
    assert!(tree.join("pipe").exists());
}

#[test]
fn json_and_log_have_no_headings_or_ansi() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "data");
    let dry = run(&["--dry-run", "--json", path_str(&file)], "");
    assert_exit(&dry, 0);
    let text = String::from_utf8_lossy(&dry.stdout);
    assert_eq!(text.lines().count(), 1);
    assert!(text.starts_with('{'));
    assert!(!text.contains('\x1b'));
    let log = dir.path().join("erase.log");
    let out = run(&["-f", "--log", path_str(&log), path_str(&file)], "");
    assert_exit(&out, 0);
    let text = fs::read_to_string(log).unwrap();
    // start, target, started, entry and end, each one json object on its own line.
    let expected = if cfg!(unix) { 5 } else { 4 };
    assert_eq!(text.lines().count(), expected, "{text}");
    assert!(text.lines().all(|line| line.starts_with('{')), "{text}");
    assert!(!text.contains('\x1b'));
}

#[test]
fn color_always_paints_a_pipe_in_every_mode_and_json_stays_plain() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "data");
    let file = path_str(&file);
    // a copy gives the dry run and check a painted label wherever the test runs.
    write_file(dir.path(), "data~");
    // the erase error of a directory without -r is red with --color always, also in a pipe.
    let tree = make_tree(dir.path(), "tree", 1);
    let out = run(&["--color", "always", "-y", path_str(&tree)], "");
    assert_exit(&out, 1);
    assert!(String::from_utf8_lossy(&out.stderr).contains("\x1b[1;31merror:\x1b[0m"));
    // the dry run's `copies of known kinds:` and check's `found:` are yellow; json stays plain.
    for args in [
        vec!["--color", "always", "-n", file],
        vec!["check", "--color", "always", file],
    ] {
        let out = run(&args, "");
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains("\x1b[33m"), "{args:?}: {text}");
    }
    let out = run(&["--color", "always", "-n", "--json", file], "");
    assert!(!String::from_utf8_lossy(&out.stdout).contains('\x1b'));
    let out = run(&["--color", "never", "-n", file], "");
    assert!(!String::from_utf8_lossy(&out.stdout).contains('\x1b'));
    let out = run(&["--color", "sometimes", file], "");
    assert_exit(&out, 2);
}

#[cfg(unix)]
#[test]
fn control_characters_in_names_are_escaped_in_human_output() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "a\x1b[2Kb\nfake line");
    let out = run(&["--dry-run", path_str(&file)], "");
    assert_exit(&out, 0);
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains(r"a\u{1b}[2Kb\nfake line"));
    assert!(!stdout.contains('\x1b'));
    assert!(!stdout.contains("\nfake line"));
}
