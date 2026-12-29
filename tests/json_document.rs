// the --json document: one line on stdout for every exit but help and a second signal.
// run in the vm only (tests erase files): cargo test --locked --test json_document
mod common;

use std::process::{Command, Output};

use common::*;
use serde_json::{Value, json};

/// the only line on stdout, as a document of schema version 2 whose exit code is the process's.
fn parsed(out: &Output) -> Value {
    let text = String::from_utf8(out.stdout.clone()).unwrap();
    assert_eq!(text.lines().count(), 1, "stdout: {text}");
    assert!(text.ends_with("}\n"), "{text}");
    let document: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(document["schema_version"], 2, "{text}");
    assert_eq!(
        document["tool_version"],
        env!("CARGO_PKG_VERSION"),
        "{text}"
    );
    assert_eq!(
        document["exit_code"].as_i64(),
        out.status.code().map(i64::from),
        "{text}"
    );
    document
}

fn error_codes(document: &Value) -> Vec<String> {
    document["errors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|error| error["code"].as_str().unwrap().to_owned())
        .collect()
}

#[cfg(unix)]
#[test]
fn removing_only_a_symlink_makes_no_cache_request() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "kept");
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&file, &link).unwrap();
    let out = run(&["-y", "--read-back", "--json", path_str(&link)], "");
    assert_exit(&out, 0);
    assert_eq!(
        parsed(&out)["targets"][0]["result"]["read_back"],
        json!({"match": 0, "mismatch": 0, "cache_dropped": false})
    );
    assert!(link.symlink_metadata().is_err());
    assert_eq!(std::fs::read(file).unwrap(), b"sensitive data");
}

#[test]
fn a_dry_run_describes_each_target_and_changes_nothing() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let tree = make_tree(dir.path(), "tree", 2);
    let file = write_file(dir.path(), "a.txt");

    let out = run(
        &[
            "-r",
            "--dry-run",
            "--json",
            path_str(&tree),
            path_str(&file),
        ],
        "",
    );

    assert_exit(&out, 0);
    let document = parsed(&out);
    assert_eq!(document["mode"], "erase");
    assert_eq!(document["dry_run"], true);
    assert_eq!(document["outcome"], "previewed");
    assert_eq!(document["errors"], json!([]));
    let tree_target = &document["targets"][0];
    assert_eq!(tree_target["path"], path_str(&tree));
    assert_eq!(tree_target["kind"], "dir");
    assert_eq!(
        tree_target["counts"],
        json!({"files": 2, "dirs": 1, "links": 0, "other": 0, "bytes": 28})
    );
    assert_eq!(tree_target["coverage"]["complete"], true);
    assert_eq!(tree_target["result"], Value::Null);
    assert!(tree_target["verdict"]["level"].is_string(), "{document}");
    assert!(tree_target["facts"].is_object(), "{document}");
    assert!(
        tree_target["not_checked"]
            .as_array()
            .unwrap()
            .contains(&Value::from("backup_tools")),
        "{document}"
    );
    assert_eq!(document["targets"][1]["kind"], "file");
    assert_eq!(
        document["totals"],
        json!({"targets": 2, "files": 3, "dirs": 1, "links": 0, "bytes": 42})
    );
    // with --dry-run, stderr keeps only errors and stdout only the document.
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
    assert!(tree.exists() && file.exists());
}

#[test]
fn a_real_run_adds_what_happened_to_each_target() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let tree = make_tree(dir.path(), "tree", 2);
    write_file(&tree, "keep.txt");

    let out = run(
        &[
            "-ry",
            "--json",
            "--read-back",
            "--exclude",
            "keep.txt",
            path_str(&tree),
        ],
        "",
    );

    assert_exit(&out, 0);
    let document = parsed(&out);
    assert_eq!(document["dry_run"], false);
    assert_eq!(document["outcome"], "done");
    // the excluded file and the directory that holds it stay.
    assert_eq!(
        document["targets"][0]["result"],
        json!({
            "erased": 2,
            "removed": 0,
            "kept": 2,
            "failed": 0,
            "names_at_reboot": 0,
            "read_back": {"match": 2, "mismatch": 0, "cache_dropped": cfg!(target_os = "linux")}
        })
    );
    // with -f, the notes, the result line and the progress are the document's.
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
    assert!(tree.join("keep.txt").exists());
    assert!(!tree.join("f0.txt").exists());
}

#[cfg(target_os = "linux")]
#[test]
fn a_refused_path_is_a_document_with_its_error_and_no_targets() {
    crate::common::require_sudo!();
    let out = run(&["--dry-run", "--json", "/etc/passwd"], "");

    assert_exit(&out, 1);
    let document = parsed(&out);
    assert_eq!(document["outcome"], "refused");
    assert_eq!(document["targets"], json!([]));
    assert_eq!(document["totals"], Value::Null);
    let error = &document["errors"][0];
    assert_eq!(error["code"], "protected_path", "{document}");
    assert_eq!(error["path"], "/etc/passwd");
    assert_eq!(
        error["help"],
        "add --i-know-what-i-am-doing to erase it anyway"
    );
    assert_eq!(
        error["message"], "/etc/passwd is a protected system path",
        "{document}"
    );
    // the human error is printed as without --json; stderr keeps only errors, so the line that
    // nothing was erased is left to the document.
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "error: /etc/passwd is a protected system path\n  help: add --i-know-what-i-am-doing to erase it anyway\n"
    );
}

#[test]
fn every_refused_path_is_listed() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing");
    let out = run(
        &[
            "--dry-run",
            "--json",
            path_str(&missing),
            path_str(dir.path()),
        ],
        "",
    );

    assert_exit(&out, 1);
    let document = parsed(&out);
    assert_eq!(error_codes(&document), ["not_found", "is_directory"]);
    assert_eq!(document["errors"][0]["path"], path_str(&missing));
}

#[test]
fn a_usage_error_is_a_document_before_the_mode_is_known() {
    crate::common::require_sudo!();
    let out = run(&["--json", "--no-such-flag", "x"], "");

    assert_exit(&out, 2);
    let document = parsed(&out);
    assert_eq!(document["mode"], "none");
    assert_eq!(document["outcome"], "usage_error");
    assert_eq!(error_codes(&document), ["usage"]);
    assert_eq!(
        document["errors"][0]["message"],
        "unexpected argument '--no-such-flag' found"
    );
    assert!(String::from_utf8_lossy(&out.stderr).contains("error: unexpected argument"));
}

#[test]
fn wrong_words_and_a_question_without_a_terminal_are_documents_too() {
    crate::common::require_sudo!();
    let words = Command::new("sudo")
        .args(["-n", BIN, "apt", "opt", "remove", "--json", "x"])
        .output()
        .unwrap();
    assert_exit(&words, 2);
    let document = parsed(&words);
    assert_eq!(error_codes(&document), ["wrong_words"]);
    assert_eq!(
        document["errors"][0]["help"],
        "sudo mudo apt opt gop stop remove --help"
    );

    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "a.txt");
    let asked = run(&["--json", path_str(&file)], "y\n");
    assert_exit(&asked, 2);
    let document = parsed(&asked);
    assert_eq!(document["mode"], "erase");
    assert_eq!(error_codes(&document), ["needs_terminal"]);
    assert!(file.exists());
}

#[cfg(unix)]
#[test]
fn without_sudo_the_refusal_is_a_document() {
    let output = Command::new(BIN)
        .env_remove("SUDO_UID")
        .env_remove("SUDO_GID")
        .env_remove("SUDO_USER")
        .args(["apt", "opt", "gop", "stop", "remove", "--json", "x"])
        .output()
        .unwrap();

    assert_exit(&output, 1);
    let document = parsed(&output);
    assert_eq!(document["mode"], "none");
    assert_eq!(document["outcome"], "refused");
    assert_eq!(error_codes(&document), ["not_sudo"]);
}

#[test]
fn version_is_a_document_and_help_stays_text() {
    crate::common::require_sudo!();
    let version = run(&["--json", "--version"], "");
    assert_exit(&version, 0);
    let document = parsed(&version);
    assert_eq!(document["mode"], "version");
    assert_eq!(document["outcome"], "done");

    let help = run(&["--json", "--help"], "");
    assert_exit(&help, 0);
    let text = String::from_utf8_lossy(&help.stdout);
    assert!(text.starts_with("when you really want to nuke"), "{text}");
}

#[cfg(unix)]
#[test]
fn a_declined_question_is_shown_on_the_terminal_and_the_document_follows() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "a.txt");

    let out = common::terminal::answer(&["--json", path_str(&file)], &["n\n"]);

    assert_exit(&out, 3);
    let document = parsed(&out);
    assert_eq!(document["outcome"], "declined");
    assert_eq!(document["targets"][0]["result"], Value::Null);
    let screen = String::from_utf8_lossy(&out.stderr);
    assert!(screen.contains("  not checked: "), "{screen}");
    assert!(
        screen.contains("erase 1 file (14 bytes)? [y/N/?] n"),
        "{screen}"
    );
    assert!(screen.contains("nothing was erased"), "{screen}");
    assert!(file.exists());
}

#[cfg(unix)]
#[test]
fn an_answered_question_erases_and_the_document_comes_after_the_work() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "a.txt");

    let out = common::terminal::answer(&["--json", path_str(&file)], &["y\n"]);

    assert_exit(&out, 0);
    let document = parsed(&out);
    assert_eq!(document["outcome"], "done");
    assert_eq!(document["targets"][0]["result"]["erased"], 1);
    assert!(String::from_utf8_lossy(&out.stderr).contains("erased "));
    assert!(!file.exists());
}

#[cfg(unix)]
#[test]
fn an_entry_that_is_kept_makes_the_run_incomplete() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let tree = make_tree(dir.path(), "tree", 1);
    let pipe = tree.join("pipe");
    nix::unistd::mkfifo(&pipe, nix::sys::stat::Mode::S_IRWXU).unwrap();

    let out = run(&["-rf", "--json", path_str(&tree)], "");

    assert_exit(&out, 4);
    let document = parsed(&out);
    assert_eq!(document["outcome"], "incomplete");
    let result = &document["targets"][0]["result"];
    // the fifo is refused, and the directory that holds it is kept.
    assert_eq!(result["erased"], 1, "{document}");
    assert_eq!(result["failed"], 1, "{document}");
    assert_eq!(result["kept"], 1, "{document}");
    assert_eq!(error_codes(&document), ["special_file"]);
    assert_eq!(document["errors"][0]["path"], path_str(&pipe), "{document}");
    // the error lines are still printed; the rest of stderr is the document's.
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains(path_str(&pipe)), "{stderr}");
    assert!(pipe.exists());
}

#[cfg(unix)]
#[test]
fn a_log_that_cannot_be_written_is_an_error_of_the_document() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let tree = make_tree(dir.path(), "tree", 40);
    let log = dir.path().join("erase.log");

    // room for the start and target records and a few entries, not for all forty.
    let out = run_with_file_limit(
        4096,
        &["-rf", "--json", "--log", path_str(&log), path_str(&tree)],
    );

    assert_exit(&out, 4);
    let document = parsed(&out);
    assert_eq!(document["outcome"], "incomplete");
    assert!(
        error_codes(&document).contains(&"log_write_failed".to_owned()),
        "{document}"
    );
}

/// a log that takes its start but not the first target record stops before anything is erased.
#[cfg(unix)]
#[test]
fn a_log_that_cannot_take_the_first_target_stops_with_nothing_changed() {
    crate::common::require_sudo!();
    use std::fs;

    let dir = tempfile::tempdir().unwrap();
    // a long name makes the target record too long for what the start record leaves of 1024 bytes:
    // each record holds the path once, the target record adds its facts.
    let tree = make_tree(dir.path(), &"t".repeat(250), 3);
    let log = dir.path().join("erase.log");

    let out = run_with_file_limit(
        1024,
        &["-rf", "--json", "--log", path_str(&log), path_str(&tree)],
    );

    assert_exit(&out, 1);
    assert_eq!(fs::read_dir(&tree).unwrap().count(), 3);
    let document = parsed(&out);
    assert_eq!(document["outcome"], "refused");
    assert!(
        error_codes(&document).contains(&"log_write_failed".to_owned()),
        "{document}"
    );
    // stderr keeps only errors with --json; that nothing was erased is left to the document.
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("error: the log could not be written"),
        "{stderr}"
    );
    // the start record stays, the cut target record does not.
    let text = fs::read_to_string(&log).unwrap();
    assert_eq!(text.lines().count(), 1, "{text}");
    assert!(text.contains("\"type\":\"start\""), "{text}");
}

#[test]
fn a_log_in_a_missing_directory_is_refused_without_the_os_error_number() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.txt");
    std::fs::write(&file, b"secret").unwrap();
    let log = dir.path().join("missing").join("erase.log");

    let out = run(
        &["-y", "--json", "--log", path_str(&log), path_str(&file)],
        "",
    );

    assert_exit(&out, 1);
    let document = parsed(&out);
    assert_eq!(error_codes(&document), ["log_create_failed"], "{document}");
    let message = document["errors"][0]["message"].as_str().unwrap();
    assert!(!message.contains("(os error"), "{message}");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.starts_with("error: "), "{stderr}");
    assert!(!stderr.contains("(os error"), "{stderr}");
    assert!(file.exists());
}

#[test]
fn the_free_space_dry_run_names_its_directory() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();

    let out = run(
        &["free-space", path_str(dir.path()), "--dry-run", "--json"],
        "",
    );

    assert_exit(&out, 0);
    let document = parsed(&out);
    assert_eq!(document["mode"], "free_space");
    assert_eq!(document["outcome"], "previewed");
    assert_eq!(document["targets"][0]["kind"], "free_space");
    assert_eq!(document["targets"][0]["path"], path_str(dir.path()));
    assert!(document["targets"][0]["free_bytes"].is_u64(), "{document}");
}

#[test]
fn a_free_space_refusal_has_its_code() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "a.txt");

    let out = run(&["free-space", path_str(&file), "--dry-run", "--json"], "");

    assert_exit(&out, 1);
    let document = parsed(&out);
    assert_eq!(error_codes(&document), ["not_a_directory"]);
}

/// the name avoids the word the vm profile filters out: nothing here writes to a disk. /dev/null is
/// a character special file, which the disk run refuses before it looks any further.
#[cfg(target_os = "linux")]
#[test]
fn a_disk_path_gets_the_disk_mode_and_its_refusal_codes() {
    crate::common::require_sudo!();
    let out = run(&["--dry-run", "--json", "/dev/null"], "");

    assert_exit(&out, 1);
    let refused = parsed(&out);
    assert_eq!(refused["mode"], "device");
    assert_eq!(error_codes(&refused), ["device"]);
    assert_eq!(refused["errors"][0]["path"], "/dev/null");

    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "a.txt");
    let mixed = run(&["--dry-run", "--json", "/dev/null", path_str(&file)], "");
    assert_exit(&mixed, 1);
    assert_eq!(error_codes(&parsed(&mixed)), ["devices_mixed"]);
    assert_eq!(std::fs::read(&file).unwrap(), b"sensitive data");
}
