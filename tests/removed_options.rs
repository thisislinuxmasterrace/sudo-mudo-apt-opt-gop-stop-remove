// the options that 0.5 removed or renamed, and the new names: messages, exit codes and the order of
// the checks.
// run in the vm only (tests erase files): cargo test --locked --test removed_options
mod common;

use std::process::Output;

use common::*;
use serde_json::Value;

const PASSES: &str = "error: --passes was removed in 0.5\n  \
                      note: one pass of random data is written; more passes reach nothing it misses\n";
const ZERO: &str = "error: --zero was removed in 0.5\n  note: the final bytes are random\n";
const VERIFY: &str = "error: --verify was renamed in 0.5\n  help: --read-back\n";
const EXPLAIN: &str = "error: --explain was removed in 0.5: every preview shows the verdict and copies\n  \
                       help: sudo mudo apt opt gop stop remove -n -v <paths>\n";
const N_NOTE: &str = "  note: -n now means --dry-run; --passes was removed in 0.5\n";

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn each_removed_option_is_a_usage_error_with_its_message() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "a.txt");
    let file = path_str(&file);
    for (args, expected) in [
        (vec!["-y", "--passes", "3", file], PASSES),
        (vec!["-y", "--passes=3", file], PASSES),
        (vec!["-y", file, "--passes"], PASSES),
        (vec!["-y", "--zero", file], ZERO),
        (vec!["-y", "--verify", file], VERIFY),
        (vec!["-n", "--verify", file], VERIFY),
        (vec!["--explain", file], EXPLAIN),
        (vec!["-r", "--explain", file], EXPLAIN),
        (vec!["--explain", "--wipe-free", file], EXPLAIN),
        // the first removed option is the one reported.
        (vec!["--zero", "--verify", "-y", file], ZERO),
    ] {
        let out = run_in(Some(dir.path()), &args, "");
        assert_exit(&out, 2);
        assert_eq!(stderr(&out), expected, "{args:?}");
        assert_eq!(stdout(&out), "", "{args:?}");
        assert_eq!(std::fs::read(file).unwrap(), b"sensitive data", "{args:?}");
    }
}

#[test]
fn a_removed_option_comes_before_missing_paths_and_other_usage_errors() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing");
    for (args, expected) in [
        // a missing path would be exit code 1; the removed option is found first.
        (vec!["-y", "--zero", path_str(&missing)], ZERO),
        // no path at all would be clap's error.
        (vec!["--passes", "3"], PASSES),
        (vec!["--zero"], ZERO),
        // an unknown option, a conflict or a missing terminal come later.
        (vec!["--no-such-flag", "--verify", "x"], VERIFY),
        (
            vec!["--zero", "--wipe-free", path_str(dir.path()), "x"],
            ZERO,
        ),
        (vec!["--zero", path_str(&missing)], ZERO),
    ] {
        let out = run_in(Some(dir.path()), &args, "");
        assert_exit(&out, 2);
        assert_eq!(stderr(&out), expected, "{args:?}");
    }
}

#[test]
fn after_the_end_of_the_options_a_removed_name_is_a_path() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let out = run_in(Some(dir.path()), &["-y", "--", "--zero"], "");
    assert_exit(&out, 1);
    assert!(stderr(&out).contains("--zero: no such file or directory"));

    let file = write_file(dir.path(), "--verify");
    let out = run_in(Some(dir.path()), &["-y", "--", "--verify"], "");
    assert_exit(&out, 0);
    assert!(!file.exists());
}

#[test]
fn the_json_document_names_the_removed_option() {
    crate::common::require_sudo!();
    for (flag, message, help) in [
        ("--passes", "--passes was removed in 0.5", Value::Null),
        ("--zero", "--zero was removed in 0.5", Value::Null),
        (
            "--verify",
            "--verify was renamed in 0.5",
            Value::from("--read-back"),
        ),
        (
            "--explain",
            "--explain was removed in 0.5: every preview shows the verdict and copies",
            Value::from("sudo mudo apt opt gop stop remove -n -v <paths>"),
        ),
    ] {
        let out = run(&["--json", flag, "x"], "");
        assert_exit(&out, 2);
        let text = stdout(&out);
        assert_eq!(text.lines().count(), 1, "{text}");
        let document: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(document["schema_version"], 2, "{text}");
        assert_eq!(document["outcome"], "usage_error", "{text}");
        assert_eq!(document["exit_code"], 2, "{text}");
        assert!(!text.contains("passes\":"), "{text}");
        let errors = document["errors"].as_array().unwrap();
        assert_eq!(errors.len(), 1, "{text}");
        assert_eq!(errors[0]["code"], "removed_option", "{text}");
        assert_eq!(errors[0]["message"], message, "{text}");
        assert_eq!(errors[0]["help"], help, "{text}");
    }
}

#[test]
fn n_is_the_dry_run_and_wins_over_y() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "a.txt");
    for args in [
        vec!["-n", path_str(&file)],
        vec!["-n", "-y", path_str(&file)],
        vec!["-y", "-n", path_str(&file)],
        vec!["-ny", path_str(&file)],
        vec!["-fn", path_str(&file)],
        vec!["--dry-run", "--yes", path_str(&file)],
    ] {
        let out = run(&args, "");
        assert_exit(&out, 0);
        assert!(
            stdout(&out).starts_with(&format!("  {}  14 bytes\n", file.display())),
            "{args:?}"
        );
        assert!(
            stdout(&out).ends_with("\ndry run: nothing was erased\n"),
            "{args:?}"
        );
        assert_eq!(std::fs::read(&file).unwrap(), b"sensitive data", "{args:?}");
    }
}

#[test]
fn a_missing_number_after_n_says_what_n_means_now() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "a.txt");
    for args in [
        vec!["-n", "3", "a.txt"],
        vec!["-rn", "3", "a.txt"],
        vec!["-y", "-n", "3", "a.txt"],
    ] {
        let out = run_in(Some(dir.path()), &args, "");
        assert_exit(&out, 1);
        let text = stderr(&out);
        assert!(text.contains("3: no such file or directory\n"), "{text}");
        // the note belongs to the error; the line that nothing was erased ends the run.
        assert!(
            text.ends_with(&format!("{N_NOTE}nothing was erased\n")),
            "{text}"
        );
        assert_eq!(text.matches("note:").count(), 1, "{text}");
        assert_eq!(std::fs::read(&file).unwrap(), b"sensitive data");
    }

    // a missing path that is not the number after -n gets no note.
    for args in [
        vec!["-n", "b.txt", "a.txt"],
        vec!["-y", "3"],
        vec!["-n", "a.txt", "3"],
    ] {
        let out = run_in(Some(dir.path()), &args, "");
        assert_exit(&out, 1);
        assert!(!stderr(&out).contains("-n now means"), "{args:?}");
    }

    // a file named like the number is just a path of the dry run.
    write_file(dir.path(), "3");
    let out = run_in(Some(dir.path()), &["-n", "3", "a.txt"], "");
    assert_exit(&out, 0);
    assert!(!stderr(&out).contains("note: -n"));
    assert!(dir.path().join("3").exists());
}

// the 0.2.1 docs showed `-n 3 /dev/sdb`; /dev/null stands in for the disk and is refused the same way.
#[cfg(target_os = "linux")]
#[test]
fn a_missing_number_after_n_beside_a_disk_says_what_n_means_now() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let out = run_in(Some(dir.path()), &["-n", "3", "/dev/null"], "");
    assert_exit(&out, 1);
    let text = stderr(&out);
    assert!(
        text.starts_with(&format!(
            "error: devices cannot be mixed with files\n{N_NOTE}  help: erase the devices and the files in separate runs\n"
        )),
        "{text}"
    );
    assert!(text.ends_with("nothing was erased\n"), "{text}");

    write_file(dir.path(), "3");
    let out = run_in(Some(dir.path()), &["-n", "3", "/dev/null"], "");
    assert_exit(&out, 1);
    assert!(!stderr(&out).contains("-n now means"), "{}", stderr(&out));
}

#[test]
fn a_number_after_n_in_free_space_says_what_n_means_now() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    // the number takes the place of the directory, which is then one argument too many.
    let out = run_in(
        Some(dir.path()),
        &["free-space", "-n", "3", path_str(dir.path())],
        "",
    );
    assert_exit(&out, 2);
    let text = stderr(&out);
    let expected = format!(
        "error: unexpected argument '{}' found\n{N_NOTE}\n",
        path_str(dir.path())
    );
    assert!(text.starts_with(&expected), "{text}");
    assert_eq!(text.matches("note:").count(), 1, "{text}");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);

    // the same error without the number gets no note.
    let out = run_in(
        Some(dir.path()),
        &["free-space", path_str(dir.path()), "x"],
        "",
    );
    assert_exit(&out, 2);
    assert!(!stderr(&out).contains("note:"), "{}", stderr(&out));
}

#[test]
fn the_old_compact_pass_count_is_a_usage_error() {
    crate::common::require_sudo!();
    // `-n3` is `-n` and an unknown `-3`: nothing is looked at.
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "a.txt");
    let out = run(&["-y", "-n3", path_str(&file)], "");
    assert_exit(&out, 2);
    assert_eq!(std::fs::read(&file).unwrap(), b"sensitive data");
}

#[test]
fn a_free_space_dry_run_with_y_writes_nothing() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let out = run(&["free-space", path_str(dir.path()), "-n", "-y"], "");
    assert_exit(&out, 0);
    assert!(
        stdout(&out).ends_with("\ndry run: nothing was erased\n"),
        "{}",
        stdout(&out)
    );
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn y_yes_f_and_force_erase_without_the_question() {
    crate::common::require_sudo!();
    for flag in ["-y", "--yes", "-f", "--force"] {
        let dir = tempfile::tempdir().unwrap();
        let file = write_file(dir.path(), "a.txt");
        let out = run(&[flag, path_str(&file)], "");
        assert_exit(&out, 0);
        assert!(!file.exists(), "{flag}");
        assert!(!stderr(&out).contains("continue?"), "{flag}");
    }
}

#[test]
fn read_back_checks_the_written_file() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "a.txt");
    let out = run(&["-y", "--read-back", path_str(&file)], "");
    assert_exit(&out, 0);
    assert!(!file.exists());
    // a match proves what the filesystem returns now; the help says so, and no line claims more.
    let text = stderr(&out);
    for claim in ["verified", "unrecoverable", "old copies are gone"] {
        assert!(!text.contains(claim), "{claim}: {text}");
    }
    let help = run(&["--help"], "");
    assert!(
        stdout(&help).contains(
            "a match shows what the filesystem returns now, not that old copies are gone"
        ),
        "{}",
        stdout(&help)
    );
}

#[test]
fn help_shows_the_new_names_and_hides_the_removed_ones() {
    crate::common::require_sudo!();
    for flag in ["-h", "--help"] {
        let out = run(&[flag], "");
        assert_exit(&out, 0);
        let text = stdout(&out);
        assert!(text.contains("-y, --yes"), "{text}");
        assert!(text.contains("erase without the question; refusals still apply"));
        assert!(text.contains("-f, --force"), "{text}");
        assert!(text.contains("same as -y"), "{text}");
        assert!(text.contains("-n, --dry-run"), "{text}");
        assert!(text.contains("show the same screen as the question; change nothing"));
        assert!(text.contains("--read-back"), "{text}");
        for gone in ["--passes", "--zero", "--verify", "--explain"] {
            assert!(!text.contains(gone), "{gone}: {text}");
        }
    }
}

#[test]
fn the_messages_about_a_missing_terminal_name_y_and_n() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "a.txt");
    let out = run(&[path_str(&file)], "");
    assert_exit(&out, 2);
    assert!(
        stderr(&out).contains("help: add -y to erase without a question, or -n to only look"),
        "{}",
        stderr(&out)
    );

    let out = run(&["--files-from", "-", path_str(&file)], "");
    assert_exit(&out, 2);
    assert!(
        stderr(&out).contains("reading the list from stdin needs -y or -n"),
        "{}",
        stderr(&out)
    );
    assert!(file.exists());
}
