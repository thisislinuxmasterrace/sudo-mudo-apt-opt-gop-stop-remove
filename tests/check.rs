// the `check` mode: it reports the copies of known kinds and erases nothing. its exit codes, its
// quiet lines and json document, and the options of erasing that it refuses, so a sudoers line for
// `check` never leads to an erase.
// run in the vm only: cargo test --locked --test check
mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use common::*;
use serde_json::Value;

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn check(cwd: &Path, args: &[&str]) -> Output {
    let mut all = vec!["check"];
    all.extend_from_slice(args);
    run_in(Some(cwd), &all, "")
}

fn last_line(text: &str) -> &str {
    text.lines().last().unwrap_or_default()
}

/// a temporary directory and its real path: the report names paths by their real absolute path,
/// and the macos temporary directory is reached through a link.
fn real_tempdir() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let real = fs::canonicalize(dir.path()).unwrap();
    (dir, real)
}

#[test]
fn a_file_with_no_copies_is_none_found_and_exit_0() {
    crate::common::require_sudo!();
    let (_dir, root) = real_tempdir();
    let key = write_file(&root, "prod.key");
    let out = check(&root, &["prod.key"]);
    assert_exit(&out, 0);
    let text = stdout(&out);
    assert!(
        text.starts_with(&format!(
            "{}\n  no copies of known kinds found",
            key.display()
        )),
        "{text}"
    );
    assert!(text.contains("\nnot checked: "), "{text}");
    assert_eq!(
        last_line(&text),
        "none found: no copies of known kinds for 1 path"
    );
    assert_eq!(stderr(&out), "");
    assert_eq!(fs::read(&key).unwrap(), b"sensitive data");
}

#[test]
fn an_editor_backup_is_found_and_exit_5_and_nothing_is_erased() {
    crate::common::require_sudo!();
    let (_dir, root) = real_tempdir();
    let env = write_file(&root, ".env");
    let backup = write_file(&root, ".env~");
    let key = write_file(&root, "prod.key");
    let out = check(&root, &[".env", "prod.key"]);
    assert_exit(&out, 5);
    let text = stdout(&out);
    assert!(
        text.contains(&format!("\n  editor backup: {}\n", backup.display())),
        "{text}"
    );
    assert_eq!(
        last_line(&text),
        "found: copies of known kinds for 1 of 2 paths"
    );
    for path in [&env, &backup, &key] {
        assert_eq!(fs::read(path).unwrap(), b"sensitive data");
    }

    // -q: one line per copy that counts, and `not checked:` last.
    let out = check(&root, &["-q", ".env", "prod.key"]);
    assert_exit(&out, 5);
    let text = stdout(&out);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines[0],
        format!("{}: editor backup: {}", env.display(), backup.display())
    );
    assert_eq!(lines.len(), 2, "{text}");
    assert!(lines[1].starts_with("not checked: "), "{text}");

    // -v: the command erases the backup alone; check keeps the file it was asked about.
    let out = check(&root, &["-v", ".env"]);
    assert_exit(&out, 5);
    let text = stdout(&out);
    assert!(
        text.contains("\n    -> to erase it:\n      sudo mudo apt opt gop stop remove '.env~'\n"),
        "{text}"
    );

    // a kind that is not named does not count, and the result line says so while the copy is
    // still listed above it.
    let out = check(&root, &["--fail-on", "git,sync", ".env"]);
    assert_exit(&out, 0);
    let text = stdout(&out);
    assert!(text.contains("  editor backup: "), "{text}");
    assert_eq!(
        last_line(&text),
        "none found: no copies of the kinds in --fail-on for 1 path"
    );
    let out = check(&root, &["-q", "--fail-on", "git", ".env"]);
    assert_exit(&out, 0);
    let text = stdout(&out);
    assert_eq!(text.lines().count(), 1, "{text}");
}

#[test]
fn the_json_document_has_the_mode_the_outcome_and_what_counts() {
    crate::common::require_sudo!();
    let (_dir, root) = real_tempdir();
    write_file(&root, ".env");
    write_file(&root, ".env~");
    let out = check(
        &root,
        &["--json", "--fail-on", "sync,editor_backup", ".env"],
    );
    assert_exit(&out, 5);
    assert_eq!(stderr(&out), "");
    let document: Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(document["mode"], "check");
    assert_eq!(document["outcome"], "found");
    assert_eq!(document["exit_code"], 5);
    assert_eq!(
        document["fail_on"],
        serde_json::json!(["sync", "editor_backup"])
    );
    let target = &document["targets"][0];
    assert!(target["verdict"]["level"].is_string(), "{target}");
    let backup = target["copies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|copy| copy["kind"] == "editor_backup")
        .unwrap();
    assert_eq!(backup["fails"], true);

    let out = check(&root, &["--json", "--fail-on", "git", ".env"]);
    assert_exit(&out, 0);
    let document: Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(document["outcome"], "none_found");
    let copies = document["targets"][0]["copies"].as_array().unwrap().clone();
    assert!(
        copies.iter().all(|copy| copy["fails"] == false),
        "{copies:?}"
    );
}

#[test]
fn a_missing_path_stops_before_anything_is_checked() {
    crate::common::require_sudo!();
    let (_dir, root) = real_tempdir();
    write_file(&root, "here.txt");
    let out = check(&root, &["here.txt", "missing.txt"]);
    assert_exit(&out, 1);
    assert_eq!(stdout(&out), "");
    assert_eq!(
        stderr(&out),
        "error: missing.txt: no such file or directory\n"
    );
    let out = check(&root, &["--json", "missing.txt"]);
    assert_exit(&out, 1);
    let document: Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(document["mode"], "check");
    assert_eq!(document["outcome"], "refused");
    assert_eq!(document["errors"][0]["code"], "not_found");
}

#[test]
fn the_options_of_erasing_are_refused_so_a_sudoers_line_cannot_erase() {
    crate::common::require_sudo!();
    let (_dir, root) = real_tempdir();
    let file = write_file(&root, "secret.txt");
    for (args, flag) in [
        (vec!["-y", "secret.txt"], "-y"),
        (vec!["secret.txt", "--yes"], "--yes"),
        (vec!["-f", "secret.txt"], "-f"),
        (vec!["--force", "secret.txt"], "--force"),
        (vec!["-vy", "secret.txt"], "-y"),
        (vec!["-n", "secret.txt"], "-n"),
        (vec!["--log", "x.jsonl", "secret.txt"], "--log"),
        (vec!["--log=x.jsonl", "secret.txt"], "--log"),
        (vec!["--read-back", "secret.txt"], "--read-back"),
        (
            vec!["--i-know-what-i-am-doing", "secret.txt"],
            "--i-know-what-i-am-doing",
        ),
        (vec!["--kill-holders", "secret.txt"], "--kill-holders"),
        // renamed to --read-back, which check refuses too.
        (vec!["--verify", "secret.txt"], "--verify"),
    ] {
        let out = check(&root, &args);
        assert_exit(&out, 2);
        assert_eq!(
            stderr(&out),
            format!(
                "error: {flag} does not work with check, which erases nothing\n  \
                 help: sudo mudo apt opt gop stop remove check --help\n"
            ),
            "{args:?}"
        );
        assert_eq!(stdout(&out), "", "{args:?}");
        assert_eq!(fs::read(&file).unwrap(), b"sensitive data", "{args:?}");
        assert!(!root.join("x.jsonl").exists(), "{args:?}");
    }
    // after `--` they are paths.
    let out = check(&root, &["--", "-y"]);
    assert_exit(&out, 1);
    assert_eq!(stderr(&out), "error: -y: no such file or directory\n");
}

#[test]
fn a_mode_word_run_together_with_more_words_is_refused() {
    crate::common::require_sudo!();
    // sudoers joins the arguments with spaces and its `*` matches spaces, so `'check x'` passes a
    // rule for `... remove check *`; as a path it would start an erase.
    let (_dir, root) = real_tempdir();
    let file = write_file(&root, "secret.txt");
    for first in ["check x", "check\tx", "free-space x"] {
        let out = run_in(Some(&root), &[first, "-y", "secret.txt"], "");
        assert_exit(&out, 2);
        assert_eq!(
            stderr(&out),
            format!(
                "error: '{}' is one argument: a mode word must be an argument of its own\n  \
                 note: a path named like this is written with ./ or after --\n  \
                 help: sudo mudo apt opt gop stop remove --help\n",
                // the message shows a tab as a space, like any other whitespace.
                first.replace('\t', " ")
            ),
            "{first:?}"
        );
        assert_eq!(fs::read(&file).unwrap(), b"sensitive data", "{first:?}");
    }
}

#[test]
fn a_list_file_is_refused_since_it_would_be_read_as_root() {
    crate::common::require_sudo!();
    let (_dir, root) = real_tempdir();
    let list = write_file(&root, "list");
    for args in [
        vec!["--files-from", "list", "x"],
        vec!["--files-from=list", "x"],
        vec!["-0", "--files-from", "list"],
    ] {
        let out = check(&root, &args);
        assert_exit(&out, 2);
        assert_eq!(
            stderr(&out),
            "error: check reads --files-from only from stdin (--files-from -)\n  \
             note: a list file would be read with root rights, and lines that are no paths are printed\n  \
             help: sudo mudo apt opt gop stop remove check --help\n",
            "{args:?}"
        );
        assert_eq!(stdout(&out), "", "{args:?}");
    }
    assert_eq!(fs::read(&list).unwrap(), b"sensitive data");
}

#[test]
fn an_unknown_kind_is_a_usage_error_with_the_help_of_check() {
    crate::common::require_sudo!();
    let (_dir, root) = real_tempdir();
    write_file(&root, "a.txt");
    let out = check(&root, &["--fail-on", "git,trash", "a.txt"]);
    assert_exit(&out, 2);
    let text = stderr(&out);
    assert!(
        text.starts_with("error: invalid value 'trash' for '--fail-on <KINDS>'"),
        "{text}"
    );
    assert!(
        text.ends_with("help: `sudo mudo apt opt gop stop remove check --help`\n"),
        "{text}"
    );
}

#[test]
fn the_list_comes_from_stdin_without_a_terminal_and_trees_are_walked() {
    crate::common::require_sudo!();
    let (_dir, root) = real_tempdir();
    let tree = root.join("private");
    fs::create_dir(&tree).unwrap();
    write_file(&tree, "a.key");
    write_file(&root, "b.key");
    let out = run_in(
        Some(&root),
        &["check", "--files-from", "-", "private"],
        "b.key\n",
    );
    assert_exit(&out, 0);
    assert_eq!(stderr(&out), "note: 1 path read from stdin\n");
    let text = stdout(&out);
    assert_eq!(
        last_line(&text),
        "none found: no copies of known kinds for 2 paths"
    );
    let document: Value = serde_json::from_str(&stdout(&run_in(
        Some(&root),
        &["check", "--json", "-r", "private"],
        "",
    )))
    .unwrap();
    assert_eq!(document["targets"][0]["counts"]["files"], 1);
}

#[test]
fn editor_backups_inside_a_tree_are_found_from_its_listing() {
    crate::common::require_sudo!();
    let (_dir, root) = real_tempdir();
    let tree = root.join("private");
    let sub = tree.join("sub");
    fs::create_dir_all(&sub).unwrap();
    write_file(&tree, ".env");
    let env_backup = write_file(&tree, ".env~");
    write_file(&sub, "k.pem");
    let swap = write_file(&sub, ".k.pem.swp");
    // no copy: an empty backup, a backup name without its file, an excluded backup.
    write_file(&sub, "a");
    fs::write(sub.join("a.bak"), b"").unwrap();
    write_file(&tree, "lone~");
    write_file(&tree, "b");
    write_file(&tree, "b.orig");

    let out = check(&root, &["--exclude", "b.orig", "private"]);
    assert_exit(&out, 5);
    let text = stdout(&out);
    assert!(
        text.contains(&format!(
            "\n  editor backups: {}, {}\n",
            env_backup.display(),
            swap.display()
        )),
        "{text}"
    );
    assert_eq!(last_line(&text), "found: copies of known kinds for 1 path");

    let out = check(&root, &["--json", "--exclude", "b.orig", "private"]);
    let document: Value = serde_json::from_str(&stdout(&out)).unwrap();
    let backups: Vec<&str> = document["targets"][0]["copies"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|copy| copy["kind"] == "editor_backup")
        .map(|copy| copy["path"].as_str().unwrap())
        .collect();
    assert_eq!(
        backups,
        [env_backup.to_str().unwrap(), swap.to_str().unwrap()]
    );

    // an erase of the tree takes the backups along: its card does not list them.
    let out = run_in(Some(&root), &["-n", "-r", "private"], "");
    assert_exit(&out, 0);
    assert!(!stderr(&out).contains("editor backup"), "{}", stderr(&out));
}

#[test]
fn a_file_named_check_gets_the_note() {
    crate::common::require_sudo!();
    let (_dir, root) = real_tempdir();
    write_file(&root, "check");
    write_file(&root, "a.key");
    let out = check(&root, &["a.key"]);
    assert_exit(&out, 0);
    assert_eq!(
        stderr(&out),
        "note: ./check exists; to erase that file, write ./check\n"
    );
    assert_eq!(fs::read(root.join("check")).unwrap(), b"sensitive data");
}

#[cfg(unix)]
mod git {
    use super::*;

    fn repository(root: &Path) -> PathBuf {
        let repo = root.join("proj");
        fs::create_dir(&repo).unwrap();
        git(&repo, &["init", "-q"]);
        write_file(&repo, ".env");
        git(&repo, &["add", ".env"]);
        git(&repo, &["commit", "-q", "-m", "first"]);
        repo
    }

    #[test]
    fn a_file_in_the_history_counts_unless_git_is_left_out() {
        crate::common::require_sudo!();
        let (_dir, root) = real_tempdir();
        let repo = repository(&root);
        write_file(&repo, "prod.key");
        let out = check(&repo, &[".env", "prod.key"]);
        assert_exit(&out, 5);
        let text = stdout(&out);
        assert!(
            text.contains(&format!(
                "\n  git: tracked and in the history of {}; not seen on fetched remotes\n",
                repo.display()
            )),
            "{text}"
        );
        assert!(text.contains("other clones and forks"), "{text}");
        assert_eq!(
            last_line(&text),
            "found: copies of known kinds for 1 of 2 paths"
        );
        let out = check(&repo, &["--fail-on", "editor_backup,sync,cloud", ".env"]);
        assert_exit(&out, 0);
    }

    #[test]
    fn a_shallow_clone_is_not_fully_checked_unless_git_is_left_out() {
        crate::common::require_sudo!();
        let (_dir, root) = real_tempdir();
        let repo = repository(&root);
        let url = format!("file://{}", repo.display());
        git(&root, &["clone", "-q", "--depth", "1", &url, "shallow"]);
        let shallow = root.join("shallow");
        write_file(&shallow, "new.key");
        let out = check(&shallow, &["new.key"]);
        assert_exit(&out, 6);
        let text = stdout(&out);
        assert_eq!(
            last_line(&text),
            "not fully checked: git history (shallow clone); nothing else found"
        );
        let out = check(&shallow, &["-q", "new.key"]);
        assert_exit(&out, 6);
        let text = stdout(&out);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines[0],
            "not fully checked: git history (shallow clone); nothing else found"
        );
        assert!(lines[1].starts_with("not checked: git history (shallow clone)"));
        let out = check(&shallow, &["--json", "new.key"]);
        assert_exit(&out, 6);
        let document: Value = serde_json::from_str(&stdout(&out)).unwrap();
        assert_eq!(document["outcome"], "not_fully_checked");
        let out = check(&shallow, &["--fail-on", "editor_backup", "new.key"]);
        assert_exit(&out, 0);
        let out = check(&shallow, &["--fail-on", "git", "new.key"]);
        assert_exit(&out, 6);
        assert_eq!(
            last_line(&stdout(&out)),
            "not fully checked: git history (shallow clone); no copies of the kinds in --fail-on found"
        );
        // a copy that counts wins over a check that gave no answer.
        let out = check(&shallow, &[".env"]);
        assert_exit(&out, 5);
    }

    #[test]
    fn a_tree_reports_its_tracked_files_and_the_work_tree_does_not_count() {
        crate::common::require_sudo!();
        let (_dir, root) = real_tempdir();
        let repo = repository(&root);
        let private = repo.join("private");
        fs::create_dir(&private).unwrap();
        write_file(&private, "a.key");
        git(&repo, &["add", "private/a.key"]);
        git(&repo, &["commit", "-q", "-m", "key"]);
        let out = check(&repo, &["private"]);
        assert_exit(&out, 5);
        let text = stdout(&out);
        assert!(
            text.contains(&format!(
                "\n  git: 1 file here is tracked or in the history of {}\n",
                repo.display()
            )),
            "{text}"
        );
        // the whole work tree holds its repository: an erase would take the history with it.
        let out = check(&root, &["proj"]);
        assert_exit(&out, 0);
        assert!(
            stdout(&out).contains(&format!(
                "  git: the repository {} is part of this path; erasing it takes the history, clones and remotes keep theirs\n",
                repo.display()
            )),
            "{}",
            stdout(&out)
        );
    }
}
