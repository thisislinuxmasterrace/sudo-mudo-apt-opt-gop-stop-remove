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
