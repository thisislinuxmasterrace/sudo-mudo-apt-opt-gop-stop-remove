// basic erase behaviour: dry run, -f, -r, symlinks, read-only files, repeated paths.
// run in the vm only (tests erase files): cargo test --locked --test erase_basic
mod common;

use std::fs;

use common::*;

#[test]
fn dry_run_lists_files_and_keeps_them() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "a.txt");

    let out = run(&["--dry-run", path_str(&file)], "");

    assert_exit(&out, 0);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.starts_with(&format!("  {}  14 bytes\n", file.display())),
        "{stdout}"
    );
    assert!(
        stdout.ends_with("\ndry run: nothing was erased\n"),
        "{stdout}"
    );
    assert!(file.exists());
}

#[test]
fn force_erases_without_prompt() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "a.txt");

    let out = run(&["-f", path_str(&file)], "");

    assert_exit(&out, 0);
    assert!(!file.exists());
}

#[test]
fn recursive_erases_directory_tree() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path().join("tree");
    fs::create_dir_all(tree.join("nested")).unwrap();
    write_file(&tree, "a.txt");
    write_file(&tree.join("nested"), "b.txt");

    let out = run(&["-r", "-f", path_str(&tree)], "");

    assert_exit(&out, 0);
    assert!(!tree.exists());
}

#[cfg(unix)]
#[test]
fn symlink_argument_removes_only_the_link() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let target = write_file(dir.path(), "target.txt");
    let link = dir.path().join("link.txt");
    std::os::unix::fs::symlink(&target, &link).unwrap();

    let out = run(&["-f", path_str(&link)], "");

    assert_exit(&out, 0);
    assert!(!link.exists());
    assert!(target.exists());
}

#[test]
fn read_only_file_is_erased() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "a.txt");
    let mut perms = fs::metadata(&file).unwrap().permissions();
    perms.set_readonly(true);
    fs::set_permissions(&file, perms).unwrap();

    let out = run(&["-f", path_str(&file)], "");

    assert_exit(&out, 0);
    assert!(!file.exists());
}

#[cfg(unix)]
#[test]
fn symlink_with_trailing_slash_is_not_followed() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("target");
    fs::create_dir(&target).unwrap();
    let kept = write_file(&target, "keep.txt");
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let with_slash = format!("{}/", path_str(&link));

    let out = run(&["-r", "-f", with_slash.as_str()], "");

    assert_exit(&out, 0);
    assert!(kept.exists());
    assert!(fs::symlink_metadata(&link).is_err());
}

#[test]
fn repeated_path_is_erased_once() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "a.txt");

    let dry = run(&["--dry-run", path_str(&file), path_str(&file)], "");
    assert_exit(&dry, 0);
    assert_eq!(
        String::from_utf8_lossy(&dry.stdout)
            .matches(path_str(&file))
            .count(),
        1
    );

    let out = run(&["-f", path_str(&file), path_str(&file)], "");

    assert_exit(&out, 0);
    assert!(!file.exists());

    let other = write_file(dir.path(), "b.txt");
    let out = run_in(Some(dir.path()), &["-f", "./b.txt", "b.txt"], "");

    assert_exit(&out, 0);
    assert!(!other.exists());
}

#[test]
fn yes_prints_the_card_once_and_no_general_note() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "a.txt");

    let dry = run(&["--dry-run", path_str(&file)], "");
    assert!(
        dry.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&dry.stderr)
    );

    let out = run(&["-f", path_str(&file)], "");
    assert_exit(&out, 0);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(stderr.matches("  not checked: ").count(), 1, "{stderr}");
    assert!(!stderr.contains("best effort"), "{stderr}");
    assert!(!stderr.contains("--explain"), "{stderr}");
}

#[test]
fn relative_path_sees_a_sync_folder_above_the_current_directory() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let sub = dir.path().join("Dropbox/work/sub");
    fs::create_dir_all(&sub).unwrap();
    let file = write_file(&sub, "secret.txt");

    let dry = run_in(Some(&sub), &["--dry-run", "--json", "secret.txt"], "");
    assert_exit(&dry, 0);
    let document: serde_json::Value = serde_json::from_slice(&dry.stdout).unwrap();
    let copy = &document["targets"][0]["copies"][0];
    assert_eq!(copy["kind"], "sync", "{document}");
    assert!(
        copy["root"]
            .as_str()
            .is_some_and(|root| root.ends_with("Dropbox")),
        "{document}"
    );

    let log = dir.path().join("erase.log");
    let erased = run_in(
        Some(&sub),
        &["-f", "--log", path_str(&log), "secret.txt"],
        "",
    );
    assert_exit(&erased, 0);
    assert!(!file.exists());
    // the log's target record finds the same sync folder from the relative path.
    let target = &log_records_of(&log, "target")[0];
    assert_eq!(target["copies"][0], *copy, "{target}");
}
