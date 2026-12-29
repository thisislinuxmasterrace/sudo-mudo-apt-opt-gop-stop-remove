// free-space argument handling and refusals; none of these tests fills a disk.
// run in the vm only: cargo test --locked --test wipe_free
mod common;

use std::fs;

use common::*;

#[test]
fn wipe_free_rejects_a_file() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "a.txt");

    let out = run(&["free-space", path_str(&file), "-f"], "");

    assert_exit(&out, 1);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.starts_with("error: "), "{stderr}");
    assert!(stderr.ends_with("\nnothing was erased\n"), "{stderr}");
    assert!(file.exists());
}

#[test]
fn free_space_takes_only_its_own_options() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let out = run(&["free-space", "--read-back", path_str(dir.path())], "");
    assert_exit(&out, 2);
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "error: --read-back works only when erasing files\n  help: sudo mudo apt opt gop stop remove free-space --help\n"
    );
    for flag in ["-r", "--i-know-what-i-am-doing", "--kill-holders"] {
        let out = run(&["free-space", flag, path_str(dir.path())], "");
        assert_exit(&out, 2);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.starts_with(&format!("error: {flag} works only")),
            "{stderr}"
        );
    }
    // the mode needs exactly one directory.
    assert_exit(&run(&["free-space", "-n"], ""), 2);
    assert_exit(
        &run(&["free-space", "-n", path_str(dir.path()), "x"], ""),
        2,
    );
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn a_mode_word_after_other_arguments_is_a_path() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "free-space");
    let out = run_in(Some(dir.path()), &["-n", "--", "free-space"], "");
    assert_exit(&out, 0);
    assert!(String::from_utf8_lossy(&out.stdout).contains("free-space"));
    // as the first word it is the mode, and the file with that name is pointed out.
    let out = run_in(
        Some(dir.path()),
        &["free-space", "-n", path_str(dir.path())],
        "",
    );
    assert_exit(&out, 0);
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains("note: ./free-space exists; to erase that file, write ./free-space\n")
    );
    assert_eq!(fs::read(&file).unwrap(), b"sensitive data");
}

#[test]
fn vault_is_reserved() {
    crate::common::require_sudo!();
    let out = run(&["vault", "create"], "");
    assert_exit(&out, 2);
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "error: vault is planned and not part of 0.5\n\
         \x20 help: encrypt files before the first save. see docs/keeping-secrets.md for options\n"
    );
}

#[test]
fn the_details_of_wipe_free_keep_the_refusals() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "a.txt");

    let out = run(&["free-space", "-n", "-v", path_str(&file)], "");
    assert_exit(&out, 1);
    assert!(String::from_utf8_lossy(&out.stderr).contains("not a directory"));
    assert!(out.stdout.is_empty());
    assert_eq!(fs::read(&file).unwrap(), b"sensitive data");

    let root = if cfg!(windows) { r"C:\" } else { "/" };
    let out = run(&["free-space", "-n", "-v", root], "");
    assert_exit(&out, 1);
    assert!(out.stdout.is_empty());
}

#[test]
fn the_suggested_free_space_preview_uses_the_terminal_directory() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "sample");
    let out = run_in(Some(dir.path()), &["free-space", "-n", "."], "");
    assert_exit(&out, 0);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("free space of "), "{text}");
    assert!(text.contains("dry run: nothing was erased"), "{text}");
    assert_eq!(fs::read(&file).unwrap(), b"sensitive data");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn wipe_free_dry_run_writes_nothing() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();

    let out = run(&["free-space", path_str(dir.path()), "--dry-run"], "");

    assert_exit(&out, 0);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.starts_with("  free space of "), "{stdout}");
    assert!(
        stdout.contains(" stays full while this runs: programs writing to it may fail\n"),
        "{stdout}"
    );
    assert!(
        stdout.contains("  not checked: blocks held by open files, backup tools, "),
        "{stdout}"
    );
    assert!(
        stdout.ends_with("\ndry run: nothing was erased\n"),
        "{stdout}"
    );
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn free_space_quiet_help_explains_the_dry_run_exception() {
    crate::common::require_sudo!();
    let out = run(&["free-space", "--help"], "");
    assert_exit(&out, 0);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains("hide the card too unless this is a dry run"),
        "{text}"
    );
    assert!(!text.contains("what was not checked still print"), "{text}");
}

#[test]
fn free_space_checks_the_log_before_asking_but_skips_it_in_a_preview() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let log = write_file(dir.path(), "existing.log");
    let path = path_str(dir.path());
    let log_path = path_str(&log);
    #[cfg(unix)]
    {
        let out =
            common::terminal::answer(&["free-space", "--log", log_path, "--json", path], &["n\n"]);
        assert_exit(&out, 1);
        let doc: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(doc["mode"], "free_space");
        assert_eq!(doc["outcome"], "refused");
        assert_eq!(doc["errors"][0]["code"], "log_exists");
        assert_eq!(doc["errors"][0]["path"], log_path);
        assert!(doc["targets"].as_array().unwrap().is_empty());
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(!stderr.contains("free space of"), "{stderr}");
    }

    let preview = run(&["free-space", "-nqy", "--log", log_path, path], "");
    assert_exit(&preview, 0);
    let text = String::from_utf8_lossy(&preview.stdout);
    assert!(text.contains("--log is not written in a dry run"), "{text}");
    assert!(text.contains("not checked:"), "{text}");
    assert_eq!(fs::read(&log).unwrap(), b"sensitive data");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn free_space_defers_creating_a_new_log_and_refuses_a_dangling_link() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let path = path_str(dir.path());
    let log = dir.path().join("fill.log");
    let args = ["free-space", "--log", path_str(&log), path];
    let declined = common::terminal::answer(&args, &["n\n"]);
    assert_exit(&declined, 3);
    assert!(!log.exists());

    std::os::unix::fs::symlink("missing", &log).unwrap();
    let refused = common::terminal::answer(&args, &["n\n"]);
    assert_exit(&refused, 1);
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(stderr.contains("log file already exists"), "{stderr}");
    assert!(!stderr.contains("[y/N/?]"), "{stderr}");
    assert!(log.is_symlink());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn wipe_free_dry_run_follows_a_link_to_a_directory() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("target");
    fs::create_dir(&target).unwrap();
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&target, &link).unwrap();

    let out = run(&["free-space", path_str(&link), "--dry-run"], "");

    assert_exit(&out, 0);
    // the card names the directory as given; the fill and its facts follow the link.
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.starts_with(&format!("  free space of {}  ", path_str(&link))),
        "{stdout}"
    );
    assert_eq!(fs::read_dir(&target).unwrap().count(), 0);
}

#[cfg(unix)]
#[test]
fn wipe_free_declined_exits_with_three() {
    crate::common::require_sudo!();
    use common::terminal::answer;

    let dir = tempfile::tempdir().unwrap();

    let declined = answer(&["free-space", path_str(dir.path())], &["n\n"]);
    assert_exit(&declined, 3);
    let stderr = String::from_utf8_lossy(&declined.stderr);
    assert!(
        stderr.contains(&format!(
            "erase the free space of {} (",
            path_str(dir.path())
        )),
        "{stderr}"
    );
    assert!(
        stderr.ends_with(")? [y/N/?] n\nnothing was erased\n"),
        "{stderr}"
    );

    // `?` prints the details and asks again.
    let depth = answer(&["free-space", path_str(dir.path())], &["?\n", "n\n"]);
    assert_exit(&depth, 3);
    let stderr = String::from_utf8_lossy(&depth.stderr);
    assert!(stderr.contains("\n  details\n"), "{stderr}");
    assert_eq!(stderr.matches("[y/N/?] ").count(), 2, "{stderr}");

    // no answer: the question gets end of input.
    let eof = answer(&["free-space", path_str(dir.path())], &[]);
    assert_exit(&eof, 3);
    assert!(String::from_utf8_lossy(&eof.stderr).ends_with("nothing was erased (no answer)\n"));

    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

/// a small tmpfs: the refusal comes before any write, so nothing is filled. needs root to mount;
/// without it the test is skipped locally and fails under CI (where the variable `CI` is set).
#[cfg(target_os = "linux")]
#[test]
fn wipe_free_refuses_a_memory_filesystem() {
    crate::common::require_sudo!(root);
    use std::path::PathBuf;
    use std::process::{Command, Stdio};

    // unmounts on drop, so a panic still lets `TempDir` remove the directory.
    struct Mounted(PathBuf);
    impl Drop for Mounted {
        fn drop(&mut self) {
            let unmounted = |extra: &[&str]| {
                Command::new("umount")
                    .args(extra)
                    .arg(&self.0)
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .is_ok_and(|status| status.success())
            };
            if !unmounted(&[]) {
                unmounted(&["-l"]);
            }
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let mount = dir.path().join("mnt");
    fs::create_dir(&mount).unwrap();
    let mounted = Command::new("mount")
        .args(["-t", "tmpfs", "-o", "size=1m", "tmpfs"])
        .arg(&mount)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    if !mounted {
        if std::env::var_os("CI").is_some() {
            panic!("a tmpfs could not be mounted: the refusal was not tested");
        }
        eprintln!("skipped: a tmpfs could not be mounted (not root?)");
        return;
    }
    let _mounted = Mounted(mount.clone());

    let out = run(&["free-space", path_str(&mount), "-f"], "");

    assert_exit(&out, 1);
    let refusal = format!(
        "error: {} is on tmpfs\n  note: it has no disk blocks to erase, and filling it uses ram and swap\nnothing was erased\n",
        mount.display()
    );
    assert_eq!(String::from_utf8_lossy(&out.stderr), refusal);
    assert_eq!(fs::read_dir(&mount).unwrap().count(), 0);

    // the refusals come before the card.
    let out = run(&["free-space", "-n", "-v", path_str(&mount)], "");
    assert_exit(&out, 1);
    assert_eq!(String::from_utf8_lossy(&out.stderr), refusal);
    assert!(out.stdout.is_empty());
    assert_eq!(fs::read_dir(&mount).unwrap().count(), 0);
}
