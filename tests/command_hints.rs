//! parse the actual hints from dry runs and checks. the shell records arguments only.
#![cfg(unix)]

mod common;

use std::ffi::OsStr;
use std::fs;
#[cfg(target_os = "linux")]
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::Command;

const NAME: &str = "sudo mudo apt opt gop stop remove";

fn backup(dir: &Path, name: &OsStr) {
    let mut copy = name.to_owned();
    copy.push("~");
    fs::write(dir.join(name), b"new").unwrap();
    fs::write(dir.join(copy), b"old").unwrap();
}

fn hints(dir: &Path, names: &[&OsStr], check: bool) -> Vec<String> {
    let mut cmd = common::command();
    if check {
        cmd.args(["check", "-v"]);
    } else {
        cmd.arg("-nv");
    }
    let out = cmd.current_dir(dir).arg("--").args(names).output().unwrap();
    common::assert_exit(&out, if check { 5 } else { 0 });
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("editor backup"), "{text}");
    text.lines()
        .map(str::trim_start)
        .filter(|line| line.starts_with(NAME))
        .map(str::to_owned)
        .collect()
}

fn assert_arguments(hint: &str, arguments: &[&str]) {
    // even a broken hint cannot invoke sudo. all its words are arguments to a builtin.
    let out = Command::new("/bin/sh")
        .env_clear()
        .env("PATH", "/nonexistent")
        .args(["-c", &format!(r"printf '%s\0' {hint}")])
        .output()
        .unwrap();
    assert!(out.status.success(), "{hint}");
    let expected: Vec<u8> = NAME
        .split(' ')
        .chain(arguments.iter().copied())
        .flat_map(|arg| arg.bytes().chain([0]))
        .collect();
    assert_eq!(out.stdout, expected, "{hint}");
    if Path::new("/usr/bin/fish").exists() {
        let out = Command::new("/usr/bin/fish")
            .env_clear()
            .env("PATH", "/nonexistent")
            .args(["--no-config", "-c", &format!(r"printf '%s\0' {hint}")])
            .output()
            .unwrap();
        assert!(out.status.success(), "{hint}");
        assert_eq!(out.stdout, expected, "{hint}");
    }
}

#[test]
fn backup_hints_preserve_each_argument_after_the_option_terminator() {
    common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    for name in [
        "check",
        "free-space",
        "vault",
        "-n",
        "--",
        r"line\nbreak",
        r"adjacent\\backslashes",
        r"before\'quote",
        r"trail\",
        "  ann's  résumé $(printf changed) * [a] ;  ",
    ] {
        let file = OsStr::new(name);
        backup(dir.path(), file);
        let copy = format!("{name}~");
        let preview = hints(dir.path(), &[file], false);
        assert_eq!(preview.len(), 2, "{preview:?}");
        for hint in preview {
            assert_arguments(&hint, &["--", name, &copy]);
        }
        let check = hints(dir.path(), &[file], true);
        assert_eq!(check.len(), 1, "{check:?}");
        assert_arguments(&check[0], &["--", &copy]);
    }
}

#[test]
fn escaped_paths_are_reported_without_a_command() {
    common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    for name in [
        OsStr::new("line\nbreak"),
        OsStr::new("contains\ttab"),
        OsStr::new("control\x1b"),
        OsStr::new("bidi\u{202e}"),
        #[cfg(target_os = "linux")]
        OsStr::from_bytes(b"bad\xff"),
    ] {
        backup(dir.path(), name);
        for check in [false, true] {
            let commands = hints(dir.path(), &[name], check);
            assert!(commands.is_empty(), "{commands:?}");
        }
    }
}

#[test]
fn one_unsafe_name_suppresses_the_group_command_but_keeps_safe_details() {
    common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let names = [OsStr::new("safe"), OsStr::new("unsafe\nname")];
    for name in names {
        backup(dir.path(), name);
    }
    let preview = hints(dir.path(), &names, false);
    assert_eq!(preview.len(), 1, "{preview:?}");
    assert_arguments(&preview[0], &["--", "safe", "safe~"]);
}

#[test]
fn directory_hints_protect_option_names_and_skip_escaped_paths() {
    common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    for name in ["-n", "old  project's files", "old\nfiles"] {
        fs::create_dir(dir.path().join(name)).unwrap();
        let out = common::run_in(Some(dir.path()), &["-n", "--", name], "");
        common::assert_exit(&out, 1);
        let error = String::from_utf8(out.stderr).unwrap();
        assert!(error.contains("is a directory"), "{error}");
        if name.contains('\n') {
            assert!(!error.contains(NAME), "{error}");
        } else {
            let hint = error
                .lines()
                .find_map(|line| line.strip_prefix("  help: "))
                .unwrap();
            assert_arguments(hint, &["-r", "--", name]);
        }
    }
}
