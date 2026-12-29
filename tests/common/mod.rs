//! helpers shared by the integration tests. each test file includes this module with `mod common;`
//! and uses only the part it needs, so unused items are allowed here.
#![allow(dead_code)]

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

#[cfg(unix)]
pub mod privileges;
#[cfg(unix)]
pub mod terminal;

pub const BIN: &str = env!("CARGO_BIN_EXE_mudo");

// return from this test before creating fixtures. other tests in the same binary may need no sudo.
macro_rules! require_sudo {
    () => {
        $crate::common::require_sudo!(sudo);
    };
    ($need:ident) => {
        #[cfg(unix)]
        if !$crate::common::privileges::$need() {
            return;
        }
    };
}
pub(crate) use require_sudo;

pub fn command() -> Command {
    let mut command = Command::new("sudo");
    #[cfg(unix)]
    command.arg("-n");
    command
        .arg(BIN)
        .args(["apt", "opt", "gop", "stop", "remove"]);
    command
}

/// runs the binary with `stdin` as its input (empty means EOF).
pub fn run(args: &[&str], stdin: &str) -> Output {
    run_in(None, args, stdin)
}

/// like `run`, but from `cwd` when given, so relative paths resolve there.
pub fn run_in(cwd: Option<&Path>, args: &[&str], stdin: &str) -> Output {
    let mut command = command();
    command
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    capture(&mut command, stdin)
}

pub fn capture(command: &mut Command, stdin: &str) -> Output {
    let mut child = command.spawn().expect("failed to start binary");
    // a binary that rejects its arguments may exit before it reads stdin; the write then fails with a broken pipe.
    match child.stdin.take().unwrap().write_all(stdin.as_bytes()) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::BrokenPipe => {}
        Err(err) => panic!("failed to write stdin: {err}"),
    }
    child.wait_with_output().expect("failed to wait for binary")
}

pub fn write_file(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, b"sensitive data").unwrap();
    path
}

pub fn write_bytes(dir: &Path, name: &str, contents: &[u8]) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, contents).unwrap();
    path
}

pub fn path_str(path: &Path) -> &str {
    path.to_str().unwrap()
}

pub fn assert_exit(out: &Output, expected: i32) {
    assert_eq!(
        out.status.code(),
        Some(expected),
        "stderr:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// the card with the lines that follow the storage of the test directory replaced, since it may be
/// ext4, tmpfs, apfs or ntfs: the verdict becomes `  <verdict>`, `not checked:` becomes
/// `  <not checked>` and the detectors that ran become `(<ran>)`. the snapshots of the runner's
/// volume are left out, as if there were none. the text must not wrap.
pub fn card_skeleton(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = String::new();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        index += 1;
        if line == "  copies of known kinds:" {
            let block = lines[index..]
                .iter()
                .take_while(|line| line.starts_with("    "))
                .count();
            if lines[index..index + block]
                .iter()
                .all(|line| line.starts_with("    snapshots: "))
            {
                index += block;
                out.push_str("  no copies of known kinds found (<ran>)\n");
                continue;
            }
        }
        let snapshots = ["local snapshot", "shadow cop"];
        if line.strip_prefix("still there: ").is_some_and(|items| {
            items
                .split(", ")
                .all(|item| snapshots.iter().any(|kind| item.contains(kind)))
        }) {
            continue;
        }
        let verdict = ["  ! ", "  ? ", "  · ", "  - "]
            .iter()
            .any(|glyph| line.starts_with(glyph))
            && (line.contains(" overwrite ") || line.contains(" removes the "));
        let line = if verdict {
            "  <verdict>"
        } else if line.starts_with("  not checked: ") {
            "  <not checked>"
        } else if line.starts_with("  no copies of known kinds found") {
            "  no copies of known kinds found (<ran>)"
        } else {
            line
        };
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// a tree of `files` small files plus the directory itself: `files + 1` objects.
pub fn make_tree(root: &Path, name: &str, files: usize) -> PathBuf {
    let tree = root.join(name);
    fs::create_dir(&tree).unwrap();
    for index in 0..files {
        write_file(&tree, &format!("f{index}.txt"));
    }
    tree
}

/// runs git in `dir` with no system or user configuration and a fixed identity, and checks that it
/// worked. the binary asks git as the user who invoked sudo; the tests create their repositories
/// as that user, so its ownership check passes.
pub fn git(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
        .current_dir(dir)
        .env(
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args(["-c", "user.name=test", "-c", "user.email=test@example.com"])
        .args([
            "-c",
            "init.defaultBranch=main",
            "-c",
            "commit.gpgSign=false",
        ])
        .args(args)
        .output()
        .expect("failed to start git");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// the records of a `--log` file in order, each parsed as one json object.
pub fn log_records(path: &Path) -> Vec<serde_json::Value> {
    fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// the records of one `type` (`start`, `target`, `entry`, `end`) of a `--log` file.
pub fn log_records_of(path: &Path, kind: &str) -> Vec<serde_json::Value> {
    log_records(path)
        .into_iter()
        .filter(|record| record["type"] == kind)
        .collect()
}

/// runs the binary with a file size limit of `bytes`, a multiple of 1024, so a log that grows past it
/// cannot be written. SIGXFSZ is ignored first, so the failed write is an error and does not end the
/// process. the block of `ulimit -f` is 512 bytes in dash and 1024 in the `sh` of macos, so the shell
/// first measures its own block by writing past one.
#[cfg(unix)]
pub fn run_with_file_limit(bytes: u32, args: &[&str]) -> Output {
    assert!(
        bytes.is_multiple_of(1024),
        "{bytes} is not a multiple of 1024"
    );
    let probe = tempfile::tempdir().unwrap();
    Command::new("sudo")
        .args(["-n", "sh"])
        .arg("-c")
        .arg(format!(
            "trap '' XFSZ; probe=$1; shift; \
             (ulimit -f 1; head -c 2048 /dev/zero > \"$probe\") 2>/dev/null; \
             block=$(wc -c < \"$probe\"); \
             ulimit -f $(({bytes} / block)) && exec \"$0\" apt opt gop stop remove \"$@\""
        ))
        .arg(BIN)
        .arg(probe.path().join("block"))
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("failed to start sh")
}
