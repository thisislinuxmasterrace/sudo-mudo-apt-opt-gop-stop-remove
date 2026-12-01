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
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "data");
    let out = run(&["-y", path_str(&file)], "");
    assert_exit(&out, 0);
    let action = if cfg!(windows) { "processed" } else { "erased" };
    assert_eq!(
        card_skeleton(&String::from_utf8_lossy(&out.stderr)),
        format!(
            "{}{action} {}\n",
            file_card(path_str(&file)),
            file.display()
        )
    );
    assert!(out.stdout.is_empty());
    assert!(!file.exists());
}

#[test]
fn quiet_yes_prints_only_what_was_not_checked() {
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
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "data");
    let out = run(&["-n", "-v", path_str(&file)], "");
    assert_exit(&out, 0);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("\n  details\n"), "{text}");
    assert!(
        text.contains("shell history; attachments in mail and chat"),
        "{text}"
    );
    assert!(text.ends_with("\ndry run: nothing was erased\n"), "{text}");
    assert!(file.exists());
}

#[test]
fn a_backup_erased_in_the_same_run_is_not_offered_as_a_copy() {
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
    let action = if cfg!(windows) { "processed" } else { "erased" };
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains(&format!("{action} 1 target; 1 kept because of --exclude"))
    );
    assert!(!erased.exists());
    assert!(tree.join("f0.txt").exists());
}

#[cfg(unix)]
#[test]
fn incomplete_tree_does_not_get_a_success_footer() {
    let dir = tempfile::tempdir().unwrap();
    let tree = make_tree(dir.path(), "tree", 1);
    nix::unistd::mkfifo(&tree.join("pipe"), nix::sys::stat::Mode::S_IRUSR).unwrap();
    let out = run(&["-rf", path_str(&tree)], "");
    assert_exit(&out, 4);
    let text = String::from_utf8_lossy(&out.stderr);
    assert!(
        text.contains("incomplete: 0 of 1 target erased, see the errors above"),
        "{text}"
    );
    assert!(
        !text.contains(&format!("erased {}", tree.display())),
        "{text}"
    );
    assert!(tree.join("pipe").exists());
}

#[test]
fn json_and_log_have_no_headings_or_ansi() {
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
    // start, target, entry and end, each one json object on its own line.
    assert_eq!(text.lines().count(), 4, "{text}");
    assert!(text.lines().all(|line| line.starts_with('{')), "{text}");
    assert!(!text.contains('\x1b'));
}

#[cfg(unix)]
#[test]
fn control_characters_in_names_are_escaped_in_human_output() {
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "a\x1b[2Kb\nfake line");
    let out = run(&["--dry-run", path_str(&file)], "");
    assert_exit(&out, 0);
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains(r"a\u{1b}[2Kb\nfake line"));
    assert!(!stdout.contains('\x1b'));
    assert!(!stdout.contains("\nfake line"));
}
