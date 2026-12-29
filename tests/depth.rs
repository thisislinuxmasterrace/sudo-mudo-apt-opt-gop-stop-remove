// resource-limited traversal must stop safely, preserving entries beyond the limit.
#![cfg(target_os = "linux")]
mod common;

use common::*;
use std::fs;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};

fn limited(args: &[&str], descriptors: u64) -> std::process::Output {
    let mut command = Command::new(BIN);
    command
        .args(["apt", "opt", "gop", "stop", "remove"])
        .args(args)
        .stdin(Stdio::null());
    // safety: the child only calls async-signal-safe setrlimit before exec; no shared state is touched.
    unsafe {
        command.pre_exec(move || {
            for (resource, limit) in [
                // a debug build needs more than 256 kib for the 64 levels of the walk.
                (libc::RLIMIT_STACK, 512 * 1024),
                (libc::RLIMIT_NOFILE, descriptors),
                (libc::RLIMIT_CORE, 0),
            ] {
                let limits = libc::rlimit {
                    rlim_cur: limit,
                    rlim_max: limit,
                };
                if libc::setrlimit(resource, &limits) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    command.output().unwrap()
}

#[test]
fn deep_tree_with_small_stack_is_kept_instead_of_aborting() {
    crate::common::require_sudo!(runner);
    let root = tempfile::tempdir().unwrap();
    let tree = root.path().join("tree");
    let mut deepest = tree.clone();
    for _ in 0..160 {
        deepest.push("x");
    }
    fs::create_dir_all(&deepest).unwrap();
    let sentinel = write_file(&deepest, "data");
    let preview = limited(&["-r", "--dry-run", "-v", path_str(&tree)], 256);
    assert_exit(&preview, 0);
    let text = String::from_utf8_lossy(&preview.stdout);
    assert!(
        text.contains("directory nesting exceeds 64 levels; deeper entries are kept"),
        "{text}"
    );
    assert!(text.contains("1 unreadable entry"), "{text}");
    let erased = limited(&["-rf", path_str(&tree)], 256);
    assert_exit(&erased, 4);
    assert!(
        String::from_utf8_lossy(&erased.stderr).contains("directory nesting exceeds 64 levels")
    );
    assert_eq!(fs::read(sentinel).unwrap(), b"sensitive data");
}

/// under root the hard-link inventory leaves deep entries out like the walk, so the entries above the
/// limit are still erased and only the deep part is kept.
#[test]
fn deep_tree_under_root_erases_the_entries_above_the_limit() {
    crate::common::require_sudo!();
    let root = tempfile::tempdir().unwrap();
    let tree = root.path().join("tree");
    let mut deepest = tree.clone();
    for _ in 0..66 {
        deepest.push("d");
    }
    fs::create_dir_all(&deepest).unwrap();
    let top = write_file(&tree, "top");
    let sentinel = write_file(&deepest, "data");

    let erased = run_in(Some(root.path()), &["-rf", "tree"], "");

    assert_exit(&erased, 4);
    let stderr = String::from_utf8_lossy(&erased.stderr);
    assert!(
        stderr.contains("tree/d/d/") && stderr.contains("directory nesting exceeds 64 levels"),
        "{stderr}"
    );
    // the card names the target by its absolute path; the entry's error names it as given.
    let error = stderr
        .lines()
        .find(|line| line.contains("nesting exceeds"))
        .unwrap_or_default();
    assert!(!error.contains(path_str(root.path())), "{stderr}");
    assert!(!top.exists());
    assert_eq!(fs::read(sentinel).unwrap(), b"sensitive data");
}

#[test]
fn descriptor_exhaustion_preserves_deeper_contents() {
    crate::common::require_sudo!(runner);
    let root = tempfile::tempdir().unwrap();
    let tree = root.path().join("tree");
    let mut deepest = tree.clone();
    for _ in 0..40 {
        deepest.push("x");
    }
    fs::create_dir_all(&deepest).unwrap();
    let sentinel = write_file(&deepest, "data");
    let erased = limited(&["-rf", path_str(&tree)], 24);
    assert_exit(&erased, 1);
    assert!(
        String::from_utf8_lossy(&erased.stderr).contains("could not count every selected entry")
    );
    assert_eq!(fs::read(sentinel).unwrap(), b"sensitive data");
}
