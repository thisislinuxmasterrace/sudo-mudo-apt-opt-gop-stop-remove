// the details that -v and `?` add to the card, which took the place of --explain: every copy with
// its command, the facts of each volume and what reaches the old blocks. nothing is changed.
mod common;

use common::*;
use std::fs;

fn details(args: &[&str]) -> String {
    let mut all = vec!["-n", "-v"];
    all.extend(args);
    let out = run(&all, "");
    assert_exit(&out, 0);
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("\n  details\n"), "{text}");
    assert!(text.ends_with("\ndry run: nothing was erased\n"), "{text}");
    text
}

#[test]
fn verbose_names_every_copy_with_its_command_and_erases_nothing() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "secret.txt");
    let backup = dir.path().join("secret.txt~");
    fs::write(&backup, b"older").unwrap();
    let text = details(&[path_str(&file)]);
    assert!(
        text.contains(&format!("    editor backup: {}\n", backup.display())),
        "{text}"
    );
    assert!(text.contains("      -> to erase it too:\n"), "{text}");
    // the card says it once, the details again with every place that is never checked.
    assert_eq!(text.matches("editor backup: ").count(), 2, "{text}");
    assert!(text.contains("; hibernation\n"), "{text}");
    for banned in ["unrecoverable", "guarantee", "securely", "hard disk"] {
        assert!(!text.contains(banned), "{banned}: {text}");
    }
    assert_eq!(fs::read(&file).unwrap(), b"sensitive data");
    assert!(backup.exists());
}

/// macos and windows name their own tools; the linux ones never appear there.
#[cfg(any(target_os = "macos", windows))]
#[test]
fn verbose_uses_the_platform_tools() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "a.txt");
    let text = details(&[path_str(&file)]);
    for linux in ["lsblk", "fstrim", "btrfs", "zfs list"] {
        assert!(!text.contains(linux), "{linux}: {text}");
    }
    let encryption = if cfg!(windows) {
        "bitlocker"
    } else {
        "filevault"
    };
    assert!(
        text.contains(&format!("{encryption} o")) || text.contains("encryption: not reported"),
        "{text}"
    );
    assert_eq!(fs::read(&file).unwrap(), b"sensitive data");
}

#[test]
fn a_tree_that_holds_its_repository_says_the_history_goes_with_it_once() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let tree = make_tree(dir.path(), "tree", 3);
    fs::create_dir(tree.join(".git")).unwrap();
    let text = details(&["-r", path_str(&tree)]);
    // once in the card, once in the details.
    assert_eq!(
        text.matches(" is erased with its history; clones and remotes keep theirs")
            .count(),
        2,
        "{text}"
    );
    assert!(!text.contains("revoke tokens"), "{text}");
    assert_eq!(fs::read_dir(&tree).unwrap().count(), 4);
}

#[test]
fn a_repository_kept_by_exclude_is_not_erased_with_the_tree() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let tree = make_tree(dir.path(), "tree", 1);
    fs::create_dir(tree.join(".git")).unwrap();
    let kept = details(&["-r", "--exclude", ".git", path_str(&tree)]);
    assert!(!kept.contains("is erased with its history"), "{kept}");
    assert!(kept.contains("kept by --exclude: .git"), "{kept}");

    // a pattern that only matches inside `.git` still walks into it.
    let walked = details(&["-r", "--exclude", "*.pack", path_str(&tree)]);
    assert!(walked.contains("is erased with its history"), "{walked}");
}

#[cfg(unix)]
#[test]
fn a_link_is_not_its_target() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let target = write_file(dir.path(), "target");
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let text = details(&[path_str(&link)]);
    assert!(
        text.contains(&format!(
            "  - removes the link only; {} is not touched\n",
            target.display()
        )),
        "{text}"
    );
    assert!(
        text.contains(&format!("  {}  link\n", link.display())),
        "{text}"
    );
    assert!(target.exists() && fs::symlink_metadata(&link).is_ok());
}

/// a file on tmpfs: the card says that old pages may sit in swap, and the details what reaches them.
/// needs root to mount; without it the test is skipped locally and fails under CI.
#[cfg(target_os = "linux")]
#[test]
fn a_file_in_memory_gets_the_swap_verdict() {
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
    let mount = dir.path().join("mem");
    fs::create_dir(&mount).unwrap();
    let mounted = Command::new("mount")
        .args(["-t", "tmpfs", "tmpfs"])
        .arg(&mount)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    if !mounted {
        if std::env::var_os("CI").is_some() {
            panic!("a tmpfs could not be mounted: the memory filesystem case was not tested");
        }
        eprintln!("skipped: a tmpfs could not be mounted (not root?)");
        return;
    }
    let _mounted = Mounted(mount.clone());
    let file = write_file(&mount, "secret.txt");

    let text = details(&[path_str(&file)]);

    assert!(
        text.contains(
            "  ! overwrite may miss old copies: tmpfs lives in ram; old pages may be in swap\n"
        ),
        "{text}"
    );
    assert!(text.contains("    -> what reaches old pages: "), "{text}");
    assert!(
        text.contains("  not checked: backup tools, swap\n"),
        "{text}"
    );
    assert_eq!(fs::read(&file).unwrap(), b"sensitive data");
}

#[test]
fn wipe_free_with_n_and_v_describes_the_volume_and_writes_nothing() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    // a question would read this answer and start the fill.
    let out = run(&["free-space", "-n", "-v", path_str(dir.path())], "y\n");
    assert_exit(&out, 0);
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("\n  details\n"), "{text}");
    // the facts of the volume, the verdict about the fill and everything not checked.
    assert!(
        text.lines()
            .any(|line| line.starts_with("    ") && line.contains(" the fill ")),
        "{text}"
    );
    assert!(
        text.contains("; names and metadata of deleted files; the filesystem journal; "),
        "{text}"
    );
    for banned in ["unrecoverable", "hard disk", "advice"] {
        assert!(!text.contains(banned), "{banned}: {text}");
    }
    assert!(text.ends_with("\ndry run: nothing was erased\n"), "{text}");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);

    // without -v the card has no details.
    let plain = run(&["free-space", "-n", path_str(dir.path())], "");
    assert_exit(&plain, 0);
    assert!(!String::from_utf8_lossy(&plain.stdout).contains("details"));
}

#[test]
fn wipe_free_with_n_v_and_y_still_writes_nothing() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let out = run(&["free-space", "-n", "-v", "-y", path_str(dir.path())], "");
    assert_exit(&out, 0);
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("\n  details\n"), "{text}");
    assert!(text.ends_with("\ndry run: nothing was erased\n"), "{text}");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}
