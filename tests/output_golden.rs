//! exact cli output on a controlled linux filesystem, including both terminal streams.
#![cfg(target_os = "linux")]

mod common;

use common::*;
use nix::fcntl::{FcntlArg, FdFlag, fcntl};
use nix::pty::openpty;
use nix::sys::termios::{OutputFlags, SetArg, tcgetattr, tcsetattr};
use serde_json::{Value, json};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::thread;

struct Mount(PathBuf);

impl Drop for Mount {
    fn drop(&mut self) {
        let unmount = |flags: &[&str]| {
            Command::new("umount")
                .args(flags)
                .arg(&self.0)
                .status()
                .unwrap()
                .success()
        };
        assert!(
            unmount(&[]) || unmount(&["-l"]),
            "could not unmount golden fixture"
        );
    }
}

fn terminal() -> (File, Stdio) {
    let pty = openpty(None, None).unwrap();
    for fd in [&pty.master, &pty.slave] {
        fcntl(fd, FcntlArg::F_SETFD(FdFlag::FD_CLOEXEC)).unwrap();
    }
    let mut settings = tcgetattr(&pty.slave).unwrap();
    settings.output_flags.remove(OutputFlags::OPOST);
    tcsetattr(&pty.slave, SetArg::TCSANOW, &settings).unwrap();
    (File::from(pty.master), Stdio::from(pty.slave))
}

fn read_terminal(mut file: File) -> Vec<u8> {
    let mut bytes = Vec::new();
    if let Err(err) = file.read_to_end(&mut bytes) {
        // linux reports eio when the last slave descriptor closes.
        assert_eq!(err.raw_os_error(), Some(libc::EIO));
    }
    bytes
}

fn run_mode(mut cmd: Command, args: &[&str], input: &str, color: bool) -> Output {
    cmd.args(args)
        .env("LC_ALL", "C")
        .env("TERM", "xterm")
        .env_remove("NO_COLOR")
        .stdin(Stdio::piped());
    if !color {
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        return capture(&mut cmd, input);
    }
    let (stdout, stdout_child) = terminal();
    let (stderr, stderr_child) = terminal();
    cmd.stdout(stdout_child).stderr(stderr_child);
    thread::scope(|scope| {
        let stdout = scope.spawn(|| read_terminal(stdout));
        let stderr = scope.spawn(|| read_terminal(stderr));
        let mut result = capture(&mut cmd, input);
        drop(cmd);
        result.stdout = stdout.join().unwrap();
        result.stderr = stderr.join().unwrap();
        result
    })
}

fn normalize_log_time(text: &str) -> String {
    let mut out = String::new();
    for line in text.split_inclusive('\n') {
        let value: Value = serde_json::from_str(line).unwrap();
        let timestamp = value["time"].as_str().unwrap();
        let shape: Vec<_> = timestamp
            .bytes()
            .map(|byte| if byte.is_ascii_digit() { b'0' } else { byte })
            .collect();
        assert_eq!(shape, b"0000-00-00T00:00:00Z");
        out.push_str(&line.replacen(
            &format!("\"time\":\"{timestamp}\""),
            "\"time\":\"<time>\"",
            1,
        ));
    }
    out
}

fn wipe_sizes(text: &str) -> String {
    let label = "  free space (including blocks reserved for root): ";
    text.split_inclusive('\n')
        .map(|line| {
            let Some(size) = line
                .strip_suffix('\n')
                .and_then(|line| line.strip_prefix(label))
            else {
                return line.to_owned();
            };
            let (number, unit) = size.split_once(' ').unwrap();
            assert!(number.parse::<f64>().is_ok_and(|size| size > 0.0));
            assert!(matches!(
                unit,
                "bytes" | "kib" | "mib" | "gib" | "tib" | "pib"
            ));
            format!("{label}<size>\n")
        })
        .collect()
}

fn exercise(root: &Path, mount: &Path, scenario: &str, color: bool, quiet: bool) -> Value {
    // wipe-free deliberately refuses tmpfs. its dry run uses the temporary directory's host filesystem.
    let fixture = tempfile::tempdir_in(if matches!(scenario, "wipe-dry" | "wipe-decline") {
        root
    } else {
        mount
    })
    .unwrap();
    let dir = path_str(fixture.path());
    let file = write_file(fixture.path(), "data");
    let tree = make_tree(fixture.path(), "tree", 1);
    let log = if scenario == "nested-log" {
        Path::new(path_str(&tree)).join("erase.log")
    } else {
        fixture.path().join("erase.log")
    };
    let list = fixture.path().join("files");
    let missing = fixture.path().join("missing");
    let file = path_str(&file);
    let tree = path_str(&tree);
    let log = path_str(&log);
    let args: &[&str] = match scenario {
        "dry" => &["--dry-run", file],
        "decline" => &["--log", log, file],
        "erase-file" => &["-f", "--log", log, file],
        "erase-tree" => &["-rf", "--log", log, tree],
        "exclude" => &["-rf", "--exclude", "f0.txt", "--log", log, tree],
        "exclude-dry" => &["-r", "--exclude", "f0.txt", "--dry-run", tree],
        "exclude-json" => &["-r", "--exclude", "f0.txt", "--dry-run", "--json", tree],
        "explain-file" => &["--explain", file],
        "explain-tree" => &["-r", "--explain", tree],
        "wipe-dry" => &["--wipe-free", dir, "--dry-run"],
        "wipe-decline" => &["--wipe-free", dir],
        "wipe-memory" => &["--wipe-free", dir, "--dry-run"],
        "wipe-file" => &["--wipe-free", file, "--dry-run"],
        "json" => &["--dry-run", "--json", "--log", log, file],
        "json-tree" => &["-r", "--dry-run", "--json", tree],
        "missing" => &["-f", file, path_str(&missing)],
        "directory" => &["-f", tree],
        "root" => &["-r", "--dry-run", "/"],
        "protected" => &["-r", "--dry-run", "/etc"],
        "mount-point" => &["-r", "--dry-run", path_str(mount)],
        "hard-link" => {
            fs::hard_link(file, fixture.path().join("alias")).unwrap();
            &["-f", file]
        }
        "partial" => {
            fs::remove_file(Path::new(tree).join("f0.txt")).unwrap();
            nix::unistd::mkfifo(
                Path::new(tree).join("pipe").as_path(),
                nix::sys::stat::Mode::S_IRUSR,
            )
            .unwrap();
            &["-rf", "--log", log, tree]
        }
        "existing-log" => {
            write_file(fixture.path(), "erase.log");
            &["-f", "--log", log, file]
        }
        "nested-log" => &["-rf", "--log", log, tree],
        "no-paths" => &[],
        "empty-path" => &["-f", file, ""],
        "unknown-option" => &["--no-such-flag", file],
        "zero-passes" => &["--passes", "0", file],
        "json-without-dry" => &["--json", file],
        "json-with-wipe" => &["--dry-run", "--json", "--wipe-free", dir],
        "log-with-wipe" => &["--log", log, "--wipe-free", dir],
        "explain-with-wipe" => &["--explain", "--wipe-free", dir],
        "stdin-needs-force" => &["--files-from", "-"],
        "missing-list" => &["--files-from", path_str(&list)],
        "direct" => &[file],
        "short-help" => &["-h"],
        "help" => &["--help"],
        "version" => &["--version"],
        _ => panic!("unknown scenario: {scenario}"),
    };
    invocation(scenario, dir, color, quiet, args, log)
}

fn invocation(
    scenario: &str,
    dir: &str,
    color: bool,
    quiet: bool,
    args: &[&str],
    log: &str,
) -> Value {
    let mut cmd = if scenario == "direct" {
        let mut cmd = Command::new(BIN);
        cmd.env_remove("SUDO_UID")
            .env_remove("SUDO_GID")
            .env_remove("SUDO_USER")
            .args(["apt", "opt", "gop", "stop", "remove"]);
        cmd
    } else {
        command()
    };
    if quiet {
        cmd.arg("-q");
    }
    let out = run_mode(cmd, args, "n\n", color);
    let normalize = |bytes| String::from_utf8(bytes).unwrap().replace(dir, "<tmp>");
    let mut stdout = normalize(out.stdout);
    let mut stderr =
        normalize(out.stderr).replace(path_str(Path::new(dir).parent().unwrap()), "<fixture>");
    if scenario == "wipe-dry" {
        stdout = wipe_sizes(&stdout);
    }
    if scenario == "wipe-decline" {
        stderr = wipe_sizes(&stderr);
    }
    let records = if scenario == "existing-log" {
        assert_eq!(fs::read(log).unwrap(), b"sensitive data");
        None
    } else if Path::new(log).exists() {
        Some(normalize_log_time(&normalize(fs::read(log).unwrap())))
    } else {
        None
    };
    json!([out.status.code().unwrap(), stdout, stderr, records])
}

// a single value covers all modes. arrays distinguish pipe and terminal, optionally with -q.
fn expected_value<'a>(case: &'a Value, field: &str, color: bool, quiet: bool) -> &'a Value {
    let value = case.get(field).unwrap();
    match value.as_array().map(Vec::as_slice) {
        None => value,
        Some([pipe, tty]) => {
            if color {
                tty
            } else {
                pipe
            }
        }
        Some(modes @ [_, _, _, _]) => &modes[2 * usize::from(color) + usize::from(quiet)],
        _ => panic!("invalid mode variants for {field}"),
    }
}

fn wipe_flash_warning(color: bool, stderr: &Value) -> Value {
    let warning = "mudo: warning: <tmp>: on a flash (non-rotational) device, the device may keep old data in blocks it remapped";
    let rest = stderr.as_str().unwrap();
    let gap = if rest.is_empty() { "" } else { "\n" };
    if color {
        format!("\x1b[33m{warning}\x1b[0m\n{gap}{rest}").into()
    } else {
        format!("{warning}\n{gap}{rest}").into()
    }
}

#[test]
fn cli_output_matches_baseline() {
    let scratch = std::env::temp_dir();
    let scratch = if nix::sys::statfs::statfs(&scratch)
        .unwrap()
        .filesystem_type()
        == nix::sys::statfs::TMPFS_MAGIC
    {
        PathBuf::from("/var/tmp")
    } else {
        scratch
    };
    let root = tempfile::tempdir_in(scratch).unwrap();
    let mount = root.path().join("mounted");
    fs::create_dir(&mount).unwrap();
    let mounted = Command::new("mount")
        .args(["-t", "tmpfs", "-o", "size=1m", "tmpfs"])
        .arg(&mount)
        .status()
        .unwrap()
        .success();
    if !mounted {
        assert!(
            std::env::var_os("CI").is_none(),
            "could not mount golden fixture"
        );
        return;
    }
    let _mount = Mount(mount.clone());
    let cases = [
        "dry",
        "decline",
        "erase-file",
        "erase-tree",
        "exclude",
        "exclude-dry",
        "exclude-json",
        "explain-file",
        "explain-tree",
        "wipe-dry",
        "wipe-decline",
        "wipe-memory",
        "wipe-file",
        "json",
        "json-tree",
        "missing",
        "directory",
        "root",
        "protected",
        "mount-point",
        "hard-link",
        "partial",
        "existing-log",
        "nested-log",
        "no-paths",
        "empty-path",
        "unknown-option",
        "zero-passes",
        "json-without-dry",
        "json-with-wipe",
        "log-with-wipe",
        "explain-with-wipe",
        "stdin-needs-force",
        "missing-list",
        "direct",
        "short-help",
        "help",
        "version",
    ];
    let baseline: Value = serde_json::from_str(include_str!("output_golden/linux.json")).unwrap();
    assert_eq!(baseline.as_object().unwrap().len(), cases.len());
    for scenario in cases {
        let expected = baseline.get(scenario).unwrap();
        for color in [false, true] {
            for quiet in [false, true] {
                let actual = exercise(root.path(), &mount, scenario, color, quiet);
                for (field, actual) in ["exit", "stdout", "stderr", "log"]
                    .into_iter()
                    .zip(actual.as_array().unwrap())
                {
                    let expected = expected_value(expected, field, color, quiet);
                    // the host volume used by the two wipe cases may report flash.
                    if matches!(scenario, "wipe-dry" | "wipe-decline")
                        && field == "stderr"
                        && *actual == wipe_flash_warning(color, expected)
                    {
                        continue;
                    }
                    assert_eq!(
                        actual, expected,
                        "{scenario} {field}, color={color}, quiet={quiet}"
                    );
                }
            }
        }
    }
}
