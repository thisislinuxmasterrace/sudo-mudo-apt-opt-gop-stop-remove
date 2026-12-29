// the git copies of the json document, from real repositories: a bare remote, its clones, commits,
// a fetch, a staged file, a tree and a whole work tree.
// run in the vm only (tests erase files): cargo test --locked --test git_copies
#![cfg(unix)]

mod common;

use common::*;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};

/// the only target of a dry run's document.
fn target_of(args: &[&str]) -> Value {
    let out = run(args, "");
    assert_exit(&out, 0);
    let text = String::from_utf8(out.stdout).unwrap();
    let document: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(document["targets"].as_array().unwrap().len(), 1, "{text}");
    document["targets"][0].clone()
}

fn file_target(path: &Path) -> Value {
    target_of(&["--dry-run", "--json", path_str(path)])
}

fn tree_target(path: &Path, extra: &[&str]) -> Value {
    let mut args = vec!["-r", "--dry-run", "--json"];
    args.extend_from_slice(extra);
    args.push(path_str(path));
    target_of(&args)
}

/// the git entries of a target, without `kind`.
fn git_copies(target: &Value) -> Vec<Value> {
    target["copies"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|copy| copy["kind"] == "git")
        .map(|copy| {
            let mut copy = copy.clone();
            copy.as_object_mut().unwrap().remove("kind");
            copy
        })
        .collect()
}

fn could_not_check(target: &Value) -> Vec<&str> {
    target["could_not_check"]
        .as_array()
        .unwrap()
        .iter()
        .map(|code| code.as_str().unwrap())
        .collect()
}

/// a temporary directory and its real path: the document names work trees by their real path,
/// and the macos temporary directory is reached through a link.
fn real_tempdir() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let real = fs::canonicalize(dir.path()).unwrap();
    (dir, real)
}

/// a bare remote with one pushed commit that holds `.env`, and a clone of it.
struct Repositories {
    _dir: tempfile::TempDir,
    remote: PathBuf,
    clone: PathBuf,
}

fn repositories() -> Repositories {
    let (dir, base) = real_tempdir();
    let remote = base.join("remote.git");
    let first = base.join("first");
    let clone = base.join("clone");
    git(&base, &["init", "-q", "--bare", path_str(&remote)]);
    git(&base, &["clone", "-q", path_str(&remote), path_str(&first)]);
    write_file(&first, ".env");
    git(&first, &["add", ".env"]);
    git(&first, &["commit", "-q", "-m", "env"]);
    git(&first, &["push", "-q", "origin", "main"]);
    // a local clone normally shares its objects with the source. the root hard-link
    // refusal would then keep some of the history in tests that need a complete walk.
    git(
        &base,
        &[
            "clone",
            "-q",
            "--no-hardlinks",
            path_str(&remote),
            path_str(&clone),
        ],
    );
    Repositories {
        _dir: dir,
        remote,
        clone,
    }
}

#[test]
fn a_file_on_a_fetched_remote_is_seen_and_a_local_commit_is_not() {
    crate::common::require_sudo!();
    let repos = repositories();
    let clone = &repos.clone;
    let root = path_str(clone);
    let env = file_target(&clone.join(".env"));
    assert_eq!(
        git_copies(&env),
        [
            json!({"root": root, "tracked": true, "staged": false, "in_history": true,
                "erased_with_target": false, "remote": "seen", "fails": true})
        ],
        "{env}"
    );
    assert!(could_not_check(&env).is_empty(), "{env}");
    assert!(
        env["not_checked"]
            .as_array()
            .unwrap()
            .contains(&json!("git_clones_and_forks"))
    );

    write_file(clone, "notes.txt");
    git(clone, &["add", "notes.txt"]);
    git(clone, &["commit", "-q", "-m", "notes"]);
    let notes = file_target(&clone.join("notes.txt"));
    assert_eq!(git_copies(&notes)[0]["remote"], "not_seen", "{notes}");
    assert_eq!(git_copies(&notes)[0]["in_history"], true, "{notes}");

    // another clone pushes a file; after a fetch it is on a remote branch here too.
    let other = repos.remote.with_file_name("other");
    git(
        clone.parent().unwrap(),
        &["clone", "-q", path_str(&repos.remote), path_str(&other)],
    );
    write_file(&other, "later.txt");
    git(&other, &["add", "later.txt"]);
    git(&other, &["commit", "-q", "-m", "later"]);
    git(&other, &["push", "-q", "origin", "main"]);
    git(clone, &["fetch", "-q", "origin"]);
    git(clone, &["checkout", "origin/main", "--", "later.txt"]);
    let later = file_target(&clone.join("later.txt"));
    assert_eq!(git_copies(&later)[0]["remote"], "seen", "{later}");
}

#[test]
fn a_file_only_in_the_index_is_staged_and_an_untracked_file_is_no_copy() {
    crate::common::require_sudo!();
    let repos = repositories();
    let clone = &repos.clone;
    write_file(clone, "staged.txt");
    git(clone, &["add", "staged.txt"]);
    let staged = file_target(&clone.join("staged.txt"));
    assert_eq!(
        git_copies(&staged),
        [
            json!({"root": path_str(clone), "tracked": true, "staged": true, "in_history": false,
                "erased_with_target": false, "remote": "not_seen", "fails": true})
        ],
        "{staged}"
    );

    let scratch = write_file(clone, "scratch.txt");
    let untracked = file_target(&scratch);
    assert!(git_copies(&untracked).is_empty(), "{untracked}");
    assert!(could_not_check(&untracked).is_empty(), "{untracked}");
    assert!(
        !untracked["not_checked"]
            .as_array()
            .unwrap()
            .contains(&json!("git_clones_and_forks")),
        "{untracked}"
    );
}

#[test]
fn a_tree_counts_its_distinct_paths_in_the_index_or_the_history() {
    crate::common::require_sudo!();
    let repos = repositories();
    let clone = &repos.clone;
    let conf = clone.join("conf");
    fs::create_dir(&conf).unwrap();
    for name in ["a", "b"] {
        write_file(&conf, name);
    }
    git(clone, &["add", "conf"]);
    git(clone, &["commit", "-q", "-m", "conf"]);
    // `b` is only in the history, `c` only in the index, `d` in neither; `a` is in both.
    git(clone, &["rm", "-q", "conf/b"]);
    fs::write(conf.join("a"), b"changed").unwrap();
    git(clone, &["commit", "-q", "-a", "-m", "change a, drop b"]);
    write_file(&conf, "c");
    git(clone, &["add", "conf/c"]);
    write_file(&conf, "d");
    let tree = tree_target(&conf, &[]);
    assert_eq!(
        git_copies(&tree),
        [
            json!({"root": path_str(clone), "tracked": true, "staged": true, "in_history": true,
                "erased_with_target": false, "files": 3, "remote": "not_seen", "fails": true})
        ],
        "{tree}"
    );

    // a directory with nothing tracked or committed is no copy.
    let empty = clone.join("build");
    fs::create_dir(&empty).unwrap();
    write_file(&empty, "out.o");
    let plain = tree_target(&empty, &[]);
    assert!(git_copies(&plain).is_empty(), "{plain}");
}

#[test]
fn the_work_tree_root_is_erased_with_its_history_unless_its_git_is_kept() {
    crate::common::require_sudo!();
    let repos = repositories();
    let clone = &repos.clone;
    let root = path_str(clone);
    let whole = tree_target(clone, &[]);
    assert_eq!(
        git_copies(&whole),
        [
            json!({"root": root, "tracked": null, "staged": null, "in_history": null,
                "erased_with_target": true, "files": null, "remote": "unknown", "fails": false})
        ],
        "{whole}"
    );
    let dot_git = tree_target(&clone.join(".git"), &[]);
    assert_eq!(git_copies(&dot_git)[0]["erased_with_target"], true);
    assert_eq!(git_copies(&dot_git)[0]["root"], root);

    // with `.git` kept, the files of the work tree are copies in a history that stays.
    let kept = tree_target(clone, &["--exclude", ".git"]);
    assert_eq!(
        git_copies(&kept),
        [
            json!({"root": root, "tracked": true, "staged": false, "in_history": true,
                "erased_with_target": false, "files": 1, "remote": "seen", "fails": true})
        ],
        "{kept}"
    );
}

#[test]
fn a_refused_hard_link_inside_git_prevents_full_history_coverage() {
    crate::common::require_sudo!(root);
    let (dir, root) = real_tempdir();
    let repo = root.join("repo");
    fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    write_file(&repo, "secret");
    git(&repo, &["add", "secret"]);
    let dot_git = repo.join(".git");
    fs::hard_link(dot_git.join("index"), dir.path().join("another-name")).unwrap();
    for path in [&repo, &dot_git] {
        let target = tree_target(path, &[]);
        let git = &git_copies(&target)[0];
        assert_eq!(git["erased_with_target"], false, "{target}");
        assert_eq!(git["tracked"], true, "{target}");
        assert_eq!(git["fails"], true, "{target}");
        let allowed = tree_target(path, &["--i-know-what-i-am-doing"]);
        assert_eq!(git_copies(&allowed)[0]["erased_with_target"], true);
        let out = run(&["check", "--json", "--fail-on", "git", path_str(path)], "");
        assert_exit(&out, 5);
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(
            git_copies(&doc["targets"][0])[0]["erased_with_target"],
            false,
            "{doc}"
        );
    }
}

#[test]
fn a_file_added_and_removed_on_a_merged_branch_is_in_the_history() {
    crate::common::require_sudo!();
    let repos = repositories();
    let clone = &repos.clone;
    git(clone, &["checkout", "-q", "-b", "side"]);
    write_file(clone, "secret.txt");
    git(clone, &["add", "secret.txt"]);
    git(clone, &["commit", "-q", "-m", "add"]);
    git(clone, &["rm", "-q", "secret.txt"]);
    git(clone, &["commit", "-q", "-m", "remove"]);
    git(clone, &["checkout", "-q", "main"]);
    write_file(clone, "other.txt");
    git(clone, &["add", "other.txt"]);
    git(clone, &["commit", "-q", "-m", "other"]);
    git(clone, &["merge", "-q", "--no-edit", "side"]);
    git(clone, &["branch", "-q", "-D", "side"]);
    // the main line is the same as the merge for this path, so only the full history has it.
    let secret = write_file(clone, "secret.txt");
    let file = file_target(&secret);
    assert_eq!(
        git_copies(&file),
        [
            json!({"root": path_str(clone), "tracked": false, "staged": false, "in_history": true,
                "erased_with_target": false, "remote": "not_seen", "fails": true})
        ],
        "{file}"
    );
    // a tree counts it among its paths: `.env`, `other.txt` and `secret.txt`.
    let kept = tree_target(clone, &["--exclude", ".git"]);
    assert_eq!(git_copies(&kept)[0]["files"], 3, "{kept}");
}

#[test]
fn an_amended_commit_and_an_older_stash_entry_are_in_the_history() {
    crate::common::require_sudo!();
    let repos = repositories();
    let clone = &repos.clone;
    // committed, then taken out by an amend: only the reflog of main still reaches it.
    write_file(clone, "amended.txt");
    git(clone, &["add", "amended.txt"]);
    git(clone, &["commit", "-q", "-m", "add"]);
    git(clone, &["rm", "-q", "--cached", "amended.txt"]);
    git(
        clone,
        &["commit", "-q", "--amend", "--allow-empty", "-m", "without"],
    );
    // stashed under a newer stash: only the stash reflog reaches the older entry.
    write_file(clone, "stashed.txt");
    git(clone, &["add", "stashed.txt"]);
    git(clone, &["stash", "push", "-q"]);
    write_file(clone, "newer.txt");
    git(clone, &["add", "newer.txt"]);
    git(clone, &["stash", "push", "-q"]);
    for name in ["amended.txt", "stashed.txt"] {
        let path = clone.join(name);
        if !path.exists() {
            write_file(clone, name);
        }
        let file = file_target(&path);
        let copies = git_copies(&file);
        assert_eq!(copies[0]["in_history"], true, "{name}: {file}");
        assert_eq!(copies[0]["tracked"], false, "{name}: {file}");
    }
}

#[test]
fn a_linked_work_tree_inside_the_tree_goes_with_its_repository() {
    crate::common::require_sudo!();
    let repos = repositories();
    let clone = &repos.clone;
    fs::write(clone.join(".git/info/exclude"), b"wt\n").unwrap();
    git(clone, &["worktree", "add", "-q", "wt"]);
    let whole = tree_target(clone, &[]);
    let roots: Vec<_> = git_copies(&whole)
        .iter()
        .map(|copy| (copy["root"].clone(), copy["erased_with_target"].clone()))
        .collect();
    assert_eq!(
        roots,
        [
            (json!(path_str(clone)), json!(true)),
            (json!(path_str(&clone.join("wt"))), json!(true)),
        ],
        "{whole}"
    );
    assert!(could_not_check(&whole).is_empty(), "{whole}");
    let kept = tree_target(clone, &["--exclude", ".git/objects"]);
    let entries = git_copies(&kept);
    assert_eq!(entries.len(), 2, "{kept}");
    for entry in entries {
        assert_eq!(entry["erased_with_target"], false, "{kept}");
        assert_eq!(entry["in_history"], true, "{kept}");
    }
    // erased alone, the linked work tree leaves the history of its repository in place.
    let linked = tree_target(&clone.join("wt"), &[]);
    let copy = &git_copies(&linked)[0];
    assert_eq!(copy["erased_with_target"], false, "{linked}");
    assert_eq!(copy["fails"], true, "{linked}");
}

#[test]
fn a_repository_git_may_not_read_is_a_check_that_could_not_run() {
    crate::common::require_sudo!(root);
    let repos = repositories();
    let clone = &repos.clone;
    // git refuses a repository that another user owns; the document must not read as none found.
    let nobody = nix::unistd::User::from_name("nobody").unwrap().unwrap();
    chown_tree(clone, nobody.uid.as_raw());
    let env = file_target(&clone.join(".env"));
    assert!(git_copies(&env).is_empty(), "{env}");
    assert_eq!(could_not_check(&env), ["git_unavailable"], "{env}");
}

fn chown_tree(path: &Path, uid: u32) {
    std::os::unix::fs::lchown(path, Some(uid), None).unwrap();
    if fs::symlink_metadata(path).unwrap().is_dir() {
        for entry in fs::read_dir(path).unwrap() {
            chown_tree(&entry.unwrap().path(), uid);
        }
    }
}

#[test]
fn a_file_reached_through_a_linked_directory_is_found_in_its_work_tree() {
    crate::common::require_sudo!();
    let repos = repositories();
    let clone = &repos.clone;
    let link = clone.with_file_name("link");
    std::os::unix::fs::symlink(clone, &link).unwrap();
    for path in [link.join(".env"), clone.join("../clone/.env")] {
        let env = file_target(&path);
        let copies = git_copies(&env);
        assert_eq!(copies.len(), 1, "{env}");
        assert_eq!(copies[0]["root"], path_str(clone), "{env}");
        assert_eq!(copies[0]["in_history"], true, "{env}");
    }
}

#[test]
fn a_repository_inside_a_tree_goes_with_it() {
    crate::common::require_sudo!();
    let (_dir, base) = real_tempdir();
    let project = base.join("projects/tool");
    fs::create_dir_all(&project).unwrap();
    git(&project, &["init", "-q"]);
    write_file(&project, "main.rs");
    git(&project, &["add", "main.rs"]);
    git(&project, &["commit", "-q", "-m", "main"]);
    let tree = tree_target(&base.join("projects"), &[]);
    assert_eq!(
        git_copies(&tree),
        [
            json!({"root": path_str(&project), "tracked": null, "staged": null, "in_history": null,
                "erased_with_target": true, "files": null, "remote": "unknown", "fails": false})
        ],
        "{tree}"
    );
}

#[test]
fn a_shallow_clone_cannot_check_the_whole_history() {
    crate::common::require_sudo!();
    let repos = repositories();
    let shallow = repos.clone.with_file_name("shallow");
    let url = format!("file://{}", path_str(&repos.remote));
    git(
        repos.clone.parent().unwrap(),
        &["clone", "-q", "--depth", "1", &url, path_str(&shallow)],
    );
    let env = file_target(&shallow.join(".env"));
    assert_eq!(could_not_check(&env), ["git_history_shallow"], "{env}");
    let copy = &git_copies(&env)[0];
    assert_eq!(copy["tracked"], true, "{env}");
    // the commit that is there has the file; a missing path could not be told apart.
    assert_eq!(copy["in_history"], true, "{env}");
    assert_eq!(copy["fails"], true, "{env}");

    let untracked = write_file(&shallow, "new.txt");
    let new = file_target(&untracked);
    assert!(git_copies(&new).is_empty(), "{new}");
    assert_eq!(could_not_check(&new), ["git_history_shallow"], "{new}");
}
