// the progress bar on a terminal: drawn during a long erase, cleared before other lines, replaced by
// the result, and left out with -q and TERM=dumb.
// run in the vm only (tests erase files): cargo test --locked --test progress_terminal
#![cfg(unix)]

mod common;

use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::process::Command;

use common::terminal::{read_pid, run_on_terminal, run_watching};
use common::*;

/// large enough that one pass of random data takes well over the half second before the first
/// drawing in a test build, where the random generator is not optimized.
const BIG_FILE: u64 = 128 * 1024 * 1024;

fn create_big_file(path: &Path) {
    let mut file = File::create(path).unwrap();
    // written data, not holes: a sparse file would finish without writes.
    let data = vec![0x55; 1024 * 1024];
    for _ in 0..BIG_FILE / data.len() as u64 {
        file.write_all(&data).unwrap();
    }
    file.sync_all().unwrap();
}

/// runs the binary with stdin and stderr on a terminal, with `env` set after sudo has reset the
/// environment, and gives its exit code and what the terminal showed.
fn erase_on_terminal(env: &[&str], args: &[&str]) -> (Option<i32>, String) {
    let mut command = Command::new("sudo");
    command
        .args(["-n", "env", "LC_ALL=C"])
        .args(env)
        .arg(BIN)
        .args(["apt", "opt", "gop", "stop", "remove"])
        .args(args);
    let out = run_on_terminal(command, Vec::new());
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// the text right before `at` is the blank line that clears the bar: `\r`, spaces, `\r`.
fn cleared_before(text: &str, at: usize) -> bool {
    let before = &text[..at];
    let Some(body) = before.strip_suffix('\r') else {
        return false;
    };
    let start = body.rfind('\r').map_or(0, |start| start + 1);
    let blank = &body[start..];
    !blank.is_empty() && blank.bytes().all(|byte| byte == b' ')
}

#[test]
fn the_bar_is_drawn_then_replaced_by_the_result() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("big.bin");
    create_big_file(&file);

    let (code, text) = erase_on_terminal(&["TERM=xterm"], &["-y", path_str(&file)]);

    assert_eq!(code, Some(0), "{text}");
    assert!(!file.exists());
    // ascii under LC_ALL=C: the bar is drawn with brackets, the name comes last.
    let bar = text
        .find("\rerasing  [")
        .unwrap_or_else(|| panic!("{text:?}"));
    assert!(text[bar..].contains("  big.bin"), "{text:?}");
    let result = text
        .find("\x1b[32merased\x1b[0m 1 file (128.0 mib)")
        .unwrap_or_else(|| panic!("{text:?}"));
    assert!(bar < result, "{text:?}");
    assert!(cleared_before(&text, result), "{text:?}");
    // nothing is drawn after the result.
    assert!(!text[result..].contains('\r'), "{text:?}");
}

#[test]
fn no_color_keeps_the_bar_without_escape_sequences() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("big.bin");
    create_big_file(&file);

    let (code, text) = erase_on_terminal(&["TERM=xterm", "NO_COLOR=1"], &["-y", path_str(&file)]);

    assert_eq!(code, Some(0), "{text}");
    assert!(text.contains("\rerasing  ["), "{text:?}");
    assert!(!text.contains('\x1b'), "{text:?}");
    let result = text
        .find("erased 1 file (128.0 mib)")
        .unwrap_or_else(|| panic!("{text:?}"));
    assert!(cleared_before(&text, result), "{text:?}");
}

#[test]
fn quiet_and_a_dumb_terminal_draw_nothing() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let quiet = dir.path().join("quiet.bin");
    let dumb = dir.path().join("dumb.bin");
    create_big_file(&quiet);
    create_big_file(&dumb);

    let (code, text) = erase_on_terminal(&["TERM=xterm"], &["-q", "-y", path_str(&quiet)]);
    assert_eq!(code, Some(0), "{text}");
    assert!(!quiet.exists());
    assert!(!text.contains('\r'), "{text:?}");
    assert!(!text.contains("erasing"), "{text:?}");
    assert!(!text.contains("erased 1 file"), "{text:?}");

    // without animation and under ten seconds, no progress line either; the result stays. a slow
    // machine can take longer than ten seconds, and then progress lines may appear.
    let started = std::time::Instant::now();
    let (code, text) = erase_on_terminal(&["TERM=dumb"], &["-y", path_str(&dumb)]);
    let quick = started.elapsed() < std::time::Duration::from_secs(10);
    assert_eq!(code, Some(0), "{text}");
    assert!(!dumb.exists());
    assert!(!text.contains('\r'), "{text:?}");
    if quick {
        assert!(!text.contains("progress:"), "{text:?}");
    }
    assert!(text.contains("\nerased 1 file (128.0 mib)"), "{text:?}");
}

/// true when the text at `at` starts a line of its own: after a newline, or on the line the bar was
/// cleared from.
fn at_line_start(text: &str, at: usize) -> bool {
    text[..at].ends_with('\n') || cleared_before(text, at)
}

#[test]
fn verbose_lines_go_above_the_bar() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path().join("tree");
    let sub = tree.join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    let big = tree.join("big.bin");
    create_big_file(&big);
    let small = write_file(&sub, "small.txt");

    let (code, text) = erase_on_terminal(
        &["TERM=xterm", "NO_COLOR=1"],
        &["-v", "-y", "-r", path_str(&tree)],
    );

    assert_eq!(code, Some(0), "{text}");
    assert!(!tree.exists());
    let bar = text
        .find("\rerasing  [")
        .unwrap_or_else(|| panic!("{text:?}"));
    // the big file is written under the bar, so its line takes the bar's place.
    let big_line = text
        .find(&format!("erased {} (128.0 mib)\n", big.display()))
        .unwrap_or_else(|| panic!("{text:?}"));
    assert!(bar < big_line, "{text:?}");
    assert!(cleared_before(&text, big_line), "{text:?}");
    // every entry is named on a line of its own, never in the middle of the bar.
    let lines = [
        format!("erased {} (14 bytes)\n", small.display()),
        format!("removed {}\n", sub.display()),
        format!("removed {}\n", tree.display()),
    ];
    for line in &lines {
        let at = text
            .find(line)
            .unwrap_or_else(|| panic!("{line:?}: {text:?}"));
        assert!(at_line_start(&text, at), "{line:?}: {text:?}");
    }
    let result = text
        .find("\nerased 1 directory (")
        .unwrap_or_else(|| panic!("{text:?}"));
    assert!(!text[result..].contains('\r'), "{text:?}");
}

/// the first signal clears the bar before `stopping:`, and nothing is drawn after it.
#[test]
fn a_signal_clears_the_bar_for_good() {
    crate::common::require_sudo!(root);
    use nix::sys::signal::{Signal, kill};

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("big.bin");
    create_big_file(&file);
    let pid_file = dir.path().join("pid");
    let mut command = Command::new("sudo");
    // the shell writes its pid and execs the binary, so the signal reaches the binary, not sudo.
    command
        .args(["-n", "env", "LC_ALL=C", "TERM=xterm", "NO_COLOR=1"])
        .args(["sh", "-c", "printf '%s' \"$$\" > \"$0\" && exec \"$@\""])
        .arg(&pid_file)
        .arg(BIN)
        .args(["apt", "opt", "gop", "stop", "remove", "-y"])
        .arg(&file);

    let out = run_watching(command, "\rerasing  [", || {
        kill(read_pid(&pid_file), Signal::SIGINT).unwrap();
    });

    let text = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(4), "{text:?}");
    assert!(file.exists());
    let stopping = text
        .find("stopping: the current file may be partly overwritten")
        .unwrap_or_else(|| panic!("{text:?}"));
    assert!(cleared_before(&text, stopping), "{text:?}");
    assert!(!text[stopping..].contains('\r'), "{text:?}");
    assert!(
        text[stopping..].contains(
            "\ninterrupted: erased 0 of 1 entry; big.bin may be partly overwritten and is kept\n"
        ),
        "{text:?}"
    );
}

/// an entry that fails after the bar was drawn: the error starts on a cleared line, and the run
/// ends with one `not finished:` line. root ignores directory modes, so the directory is made
/// immutable (`chattr +i`, linux filesystems with attribute support such as ext4); without that the
/// test is skipped locally and fails under CI.
#[cfg(target_os = "linux")]
#[test]
fn an_error_clears_the_bar_first() {
    crate::common::require_sudo!(root);
    use std::path::PathBuf;
    use std::process::Stdio;

    fn chattr(flag: &str, path: &Path) -> bool {
        Command::new("chattr")
            .arg(flag)
            .arg(path)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }

    // clears the flag on drop, so a panic still lets `TempDir` remove the directory.
    struct Mutable(PathBuf);
    impl Drop for Mutable {
        fn drop(&mut self) {
            chattr("-i", &self.0);
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let big = dir.path().join("big.bin");
    create_big_file(&big);
    let locked = dir.path().join("locked");
    std::fs::create_dir(&locked).unwrap();
    let kept = write_file(&locked, "a.txt");
    let _mutable = Mutable(locked.clone());
    if !chattr("+i", &locked) || std::fs::write(locked.join("probe"), b"").is_ok() {
        assert!(
            std::env::var_os("CI").is_none(),
            "chattr +i is not available or not enforced: the cleared bar was not tested"
        );
        eprintln!("skipped: chattr +i is not available or not enforced");
        return;
    }

    let (code, text) = erase_on_terminal(
        &["TERM=xterm", "NO_COLOR=1"],
        &["-y", path_str(&big), path_str(&kept)],
    );

    assert_eq!(code, Some(4), "{text}");
    assert!(!big.exists());
    assert_eq!(std::fs::read(&kept).unwrap(), b"sensitive data");
    let bar = text
        .find("\rerasing  [")
        .unwrap_or_else(|| panic!("{text:?}"));
    let error = text
        .find(&format!("error: {}: ", kept.display()))
        .unwrap_or_else(|| panic!("{text:?}"));
    assert!(bar < error, "{text:?}");
    assert!(cleared_before(&text, error), "{text:?}");
    assert!(
        text.contains("not finished: erased 1 of 2 entries; kept 1 file\n"),
        "{text:?}"
    );
    assert!(!text.contains("erased 2 files"), "{text:?}");
}
