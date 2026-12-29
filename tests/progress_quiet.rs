// progress line and -q, without a terminal.
// run in the vm only (tests erase files): cargo test --locked --test progress_quiet
mod common;

use common::*;

/// smoke test only: this erase is shorter than ten seconds, so it would print no progress line even
/// without a terminal. the bar on a terminal is checked in `progress_terminal.rs`, the progress lines
/// in the unit tests of `progress/screen.rs` and `progress/render.rs`.
#[test]
fn piped_stderr_erase_has_no_progress_line_smoke() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_bytes(dir.path(), "big.bin", &vec![0x5A; 8 * 1024 * 1024]);

    let out = run(&["-f", path_str(&file)], "");

    assert_exit(&out, 0);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!stderr.contains('\r'));
    assert!(!stderr.contains("progress:"));
    assert!(!file.exists());
}

/// without a terminal nothing is drawn anyway, so this only checks that `-q` adds no output: with -y
/// there is no card, and stderr keeps notes, warnings about copies left and what was not checked.
#[test]
fn quiet_erase_prints_only_notes_warnings_and_what_was_not_checked() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_bytes(dir.path(), "big.bin", &vec![0x5A; 8 * 1024 * 1024]);

    let out = run(&["-q", "-f", path_str(&file)], "");

    assert_exit(&out, 0);
    assert!(!file.exists());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(stderr.matches("not checked: ").count(), 1, "{stderr}");
    for line in stderr.lines() {
        assert!(
            line.contains("note:")
                || line.contains("warning:")
                || line.starts_with("not checked: "),
            "unexpected line: {line}"
        );
    }
}
