// hard link rule and mount point refusals. unix only: no windows counterpart.
// run in the vm only (tests erase files): cargo test --locked --test hard_links_and_mounts
#![cfg(unix)]

mod common;

#[cfg(target_os = "linux")]
#[path = "hard_links_and_mounts/desktop.rs"]
mod desktop;

use std::fs;

use common::*;

#[cfg(unix)]
#[test]
fn protected_path_needs_the_override_flag() {
    crate::common::require_sudo!();
    let refused = run(&["--dry-run", "/usr/bin/env"], "");
    assert_exit(&refused, 1);
    assert!(String::from_utf8_lossy(&refused.stderr).contains("protected system path"));

    let allowed = run(
        &["--dry-run", "--i-know-what-i-am-doing", "/usr/bin/env"],
        "",
    );
    assert_exit(&allowed, 0);
    assert!(
        String::from_utf8_lossy(&allowed.stderr).contains("--i-know-what-i-am-doing was given")
    );
}

#[cfg(target_os = "linux")]
#[test]
fn user_data_directories_are_refused_as_erase_targets() {
    crate::common::require_sudo!();
    for root in ["/home", "/root", "/srv", "/mnt", "/media", "/run"] {
        if !std::path::Path::new(root).is_dir() {
            continue;
        }
        let refused = run(&["--dry-run", "-r", root], "");
        assert_exit(&refused, 1);
        assert!(
            String::from_utf8_lossy(&refused.stderr).contains("protected system path"),
            "{root}"
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn mount_point_target_is_refused_before_anything_is_erased() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "a.txt");

    let dry = run(
        &["--dry-run", "-r", "--i-know-what-i-am-doing", "/proc"],
        "",
    );
    assert_exit(&dry, 1);
    let stderr = String::from_utf8_lossy(&dry.stderr);
    assert!(
        stderr.contains("error: /proc is a mount point (another filesystem starts here)\n"),
        "{stderr}"
    );
    assert!(stderr.contains("free-space -n .\n"), "{stderr}");
    assert!(!stderr.contains("free-space /proc"), "{stderr}");
    assert!(stderr.ends_with("nothing was erased\n"), "{stderr}");
    assert!(dry.stdout.is_empty());

    let out = run(
        &[
            "-f",
            "-r",
            "--i-know-what-i-am-doing",
            path_str(&file),
            "/proc",
        ],
        "",
    );
    assert_exit(&out, 1);
    assert!(file.exists());

    let unflagged = run(&["-f", "-r", path_str(&file), "/proc"], "");
    assert_exit(&unflagged, 1);
    assert!(file.exists());
}

#[cfg(unix)]
#[test]
fn hard_linked_file_is_refused_under_sudo() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "a.txt");
    let other = dir.path().join("other.txt");
    fs::hard_link(&file, &other).unwrap();

    let out = run(&["-f", path_str(&file)], "");

    // the child runs as root even if the test process does not.
    assert_exit(&out, 1);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains(&format!(
            "error: {} has 1 other name (hard links)\n",
            file.display()
        )),
        "{stderr}"
    );
    assert!(
        stderr.contains("  help: add --i-know-what-i-am-doing to erase it anyway\n"),
        "{stderr}"
    );
    assert!(file.exists());

    let allowed = run(&["-f", "--i-know-what-i-am-doing", path_str(&file)], "");
    assert_exit(&allowed, 0);
    assert!(!file.exists());
    assert!(other.exists());
}

/// under root a hard-linked file found inside a tree is refused during the walk, not before it: the
/// tree is kept and the run ends with exit code 4.
#[cfg(unix)]
#[test]
fn hard_linked_file_inside_a_tree_under_root_exits_with_four() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let tree = make_tree(dir.path(), "tree", 0);
    let file = write_file(&tree, "a.txt");
    fs::hard_link(&file, dir.path().join("other.txt")).unwrap();

    let complete = |out: &std::process::Output| {
        let document: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        document["targets"][0]["coverage"]["complete"].clone()
    };
    let dry = run(&["-r", "--dry-run", "--json", path_str(&tree)], "");
    assert_exit(&dry, 0);
    assert_eq!(complete(&dry), false);
    let allowed = run(
        &[
            "-r",
            "--dry-run",
            "--json",
            "--i-know-what-i-am-doing",
            path_str(&tree),
        ],
        "",
    );
    assert_exit(&allowed, 0);
    assert_eq!(complete(&allowed), true);

    let out = run(&["-f", "-r", path_str(&tree)], "");

    assert_exit(&out, 4);
    assert!(String::from_utf8_lossy(&out.stderr).contains("hard-linked file under root"));
    assert!(file.exists());
    assert!(tree.exists());
}

#[test]
fn cargo_style_internal_hard_links_are_erased_recursively() {
    crate::common::require_sudo!();
    use std::io::Read;
    let dir = tempfile::tempdir().unwrap();
    let tree = make_tree(dir.path(), "project", 0);
    let deps = tree.join("target/debug/deps");
    fs::create_dir_all(&deps).unwrap();
    let file = write_file(&deps, "app-hash");
    fs::hard_link(&file, tree.join("target/debug/app")).unwrap();
    fs::hard_link(&file, deps.join("app-other-hash")).unwrap();
    let mut observer = fs::File::open(&file).unwrap();
    let log = dir.path().join("erase.log");
    let out = run(
        &[
            "-ry",
            "--read-back",
            "--log",
            path_str(&log),
            path_str(&tree),
        ],
        "",
    );
    assert_exit(&out, 0);
    assert!(!tree.exists());
    let mut contents = Vec::new();
    observer.read_to_end(&mut contents).unwrap();
    assert_eq!(contents.len(), b"sensitive data".len());
    assert_ne!(contents, b"sensitive data");
    let files: Vec<_> = log_records_of(&log, "entry")
        .into_iter()
        .filter(|entry| entry["kind"] == "file")
        .collect();
    let unlinked: Vec<_> = files
        .iter()
        .filter(|entry| entry["detail"] == "internal_hard_link")
        .collect();
    assert_eq!(unlinked.len(), 2, "{files:?}");
    for entry in unlinked {
        assert_eq!(entry["result"], "removed", "{entry}");
        assert_eq!(entry["overwritten"], false, "{entry}");
    }
    let written: Vec<_> = files
        .iter()
        .filter(|entry| entry["overwritten"] == true)
        .collect();
    assert_eq!(written.len(), 1, "{files:?}");
    assert_eq!(written[0]["result"], "erased");
    assert_eq!(written[0]["read_back"], "match");
}

#[test]
fn external_and_excluded_hard_links_keep_original_contents() {
    crate::common::require_sudo!();
    for excluded in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let tree = make_tree(dir.path(), "project", 0);
        let file = write_file(&tree, "app");
        let other = if excluded {
            tree.join("keep")
        } else {
            dir.path().join("outside")
        };
        fs::hard_link(&file, &other).unwrap();
        let mut args = vec!["-rf", path_str(&tree)];
        if excluded {
            args.extend(["--exclude", "keep"]);
        }
        let out = run(&args, "");
        assert_exit(&out, 4);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains(path_str(&file)), "{stderr}");
        assert!(stderr.contains("hard-linked file under root"), "{stderr}");
        assert_eq!(fs::read(&file).unwrap(), b"sensitive data");
        assert_eq!(fs::read(&other).unwrap(), b"sensitive data");
    }
}

/// a tmpfs mounted inside the tree: its content stays, the holding directory stays, the rest of the
/// tree is erased and the run ends with exit code 4. needs root to mount; without it the test is
/// skipped locally and fails under CI (where the variable `CI` is set).
#[cfg(target_os = "linux")]
#[test]
fn mount_point_inside_a_tree_is_skipped_and_its_content_kept() {
    crate::common::require_sudo!(root);
    let dir = tempfile::tempdir().unwrap();
    let tree = make_tree(dir.path(), "tree", 2);
    let mount = tree.join("mnt");
    let sub = tree.join("sub");
    fs::create_dir(&mount).unwrap();
    fs::create_dir(&sub).unwrap();
    write_file(&sub, "deep.txt");
    let Some(_mounted) = mounted::mount(&["-t", "tmpfs", "tmpfs"], &mount, "a tmpfs") else {
        return;
    };
    let inner = write_file(&mount, "inner.txt");

    let out = run(&["-r", "-f", path_str(&tree)], "");

    assert_exit(&out, 4);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("mount point or on another filesystem"),
        "{stderr}"
    );
    assert_eq!(fs::read(&inner).unwrap(), b"sensitive data");
    assert!(mount.is_dir() && tree.is_dir());
    assert!(!tree.join("f0.txt").exists() && !tree.join("f1.txt").exists());
    assert!(!sub.exists());
}

/// an overlay without `redirect_dir=on` cannot rename directories from a lower layer. the emptied
/// directories are removed by name instead: exit code 0, nothing stays in the merged view, and the
/// lower layer keeps its bytes. needs root to mount, like the tmpfs case above.
#[cfg(target_os = "linux")]
#[test]
fn nested_lower_overlay_tree_is_removed_from_the_merged_view() {
    crate::common::require_sudo!(root);
    let dir = tempfile::tempdir().unwrap();
    let [lower, upper, work, merged] =
        ["lower", "upper", "work", "merged"].map(|name| dir.path().join(name));
    let lower_tree = lower.join("tree");
    fs::create_dir_all(lower_tree.join("nested/deeper")).unwrap();
    fs::create_dir_all(lower_tree.join("other")).unwrap();
    write_file(&lower_tree, "top");
    write_file(&lower_tree.join("nested"), "payload");
    write_file(&lower_tree.join("nested/deeper"), "more");
    for empty in [&upper, &work, &merged] {
        fs::create_dir(empty).unwrap();
    }
    let options = format!(
        "lowerdir={},upperdir={},workdir={},redirect_dir=off",
        lower.display(),
        upper.display(),
        work.display()
    );
    let Some(_mounted) = mounted::mount(
        &["-t", "overlay", "overlay", "-o", &options],
        &merged,
        "an overlay",
    ) else {
        return;
    };
    let tree = merged.join("tree");
    // a directory created through the overlay lives only in the upper layer.
    fs::create_dir(tree.join("fresh")).unwrap();
    write_file(&tree.join("fresh"), "new");

    let out = run(&["-r", "-f", path_str(&tree)], "");

    assert_exit(&out, 0);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("overlay copies the file up; the lower layer is never written"),
        "{stderr}"
    );
    assert!(!stderr.contains("cross-device"), "{stderr}");
    assert!(!tree.exists());
    assert_eq!(fs::read_dir(&merged).unwrap().count(), 0);
    // the removal by name left a whiteout in the upper layer, and no hidden names stayed behind.
    {
        use std::os::unix::fs::{FileTypeExt, MetadataExt};
        let whiteout = fs::symlink_metadata(upper.join("tree")).unwrap();
        assert!(whiteout.file_type().is_char_device() && whiteout.rdev() == 0);
        assert_eq!(fs::read_dir(&upper).unwrap().count(), 1);
    }
    for file in ["top", "nested/payload", "nested/deeper/more"] {
        assert_eq!(fs::read(lower_tree.join(file)).unwrap(), b"sensitive data");
    }
    assert!(lower_tree.join("other").is_dir());
}

#[cfg(target_os = "linux")]
mod mounted {
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    /// unmounts on drop, so a panic still lets `TempDir` remove the tree.
    pub struct Mounted(PathBuf);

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

    /// mounts with `args` on `target`. without root the test is skipped locally (`None`); under CI
    /// (where the variable `CI` is set) it fails instead.
    pub fn mount(args: &[&str], target: &Path, what: &str) -> Option<Mounted> {
        let mounted = Command::new("mount")
            .args(args)
            .arg(target)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
        if !mounted {
            if std::env::var_os("CI").is_some() {
                panic!("{what} could not be mounted: the case was not tested");
            }
            eprintln!("skipped: {what} could not be mounted (not root?)");
            return None;
        }
        Some(Mounted(target.to_path_buf()))
    }
}
