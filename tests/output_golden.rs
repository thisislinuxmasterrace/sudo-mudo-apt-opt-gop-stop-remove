//! exact cli output on a controlled linux filesystem, including both terminal streams.
#![cfg(target_os = "linux")]

mod common;
#[path = "output_golden/normalize.rs"]
mod normalize;

use common::terminal::{Step, Terminal};
use common::*;
use nix::fcntl::{FcntlArg, FdFlag, fcntl};
use nix::pty::openpty;
use nix::sys::termios::{OutputFlags, SetArg, tcgetattr, tcsetattr};
use normalize::{free_space_card, normalize_log, without_animation, without_swap, without_times};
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

/// the pipe mode feeds `answer` through a pipe, which is never read: a run that would ask stops with
/// the terminal error instead. the terminal mode puts stdin and stderr on one terminal and types
/// `answer` there once the question appears, so the echo shows in the output as a user sees it.
fn run_mode(mut cmd: Command, args: &[&str], answer: &str, color: bool) -> Output {
    cmd.args(args)
        .env("LC_ALL", "C")
        .env("TERM", "xterm")
        .env_remove("NO_COLOR");
    if !color {
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        return capture(&mut cmd, answer);
    }
    let (stdout, stdout_child) = terminal();
    let question = Terminal::new();
    question.attach(&mut cmd);
    cmd.stdout(stdout_child);
    let mut child = cmd.spawn().unwrap();
    drop(cmd);
    thread::scope(|scope| {
        let stdout = scope.spawn(|| read_terminal(stdout));
        let stderr = question.converse(vec![Step::Type(answer)]);
        Output {
            status: child.wait().unwrap(),
            stdout: stdout.join().unwrap(),
            stderr,
        }
    })
}

fn exercise(root: &Path, mount: &Path, scenario: &str, color: bool, quiet: bool) -> Value {
    // free-space deliberately refuses tmpfs. its dry run uses the temporary directory's host filesystem.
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
        "details-file" => &["-n", "-v", file],
        "details-tree" => &["-r", "-n", "-v", tree],
        "explain-removed" => &["--explain", file],
        "wipe-dry" => &["free-space", dir, "--dry-run"],
        "wipe-decline" => &["free-space", dir],
        "wipe-memory" => &["free-space", dir, "--dry-run"],
        "wipe-file" => &["free-space", file, "--dry-run"],
        "check-none" => &["check", file],
        "check-found" => {
            write_file(fixture.path(), "data~");
            &["check", file]
        }
        "check-erasing" => &["check", "-y", file],
        "check-missing" => &["check", path_str(&missing)],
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
        "json-with-wipe" => &["free-space", "--dry-run", "--json", dir],
        "log-with-wipe" => &["free-space", "--log", log, dir],
        // the fixture is the tmpfs, so the refusal comes before any advice.
        "details-wipe-memory" => &["free-space", "-n", "-v", dir],
        // /dev/null stands in for a disk: refused before anything is opened, on every system.
        "device" => &["--dry-run", "/dev/null"],
        "device-mixed" => &["--dry-run", "/dev/null", file],
        "stdin-needs-force" => &["--files-from", "-"],
        // -f, so the pipe mode also reaches the list instead of stopping for want of a terminal.
        "missing-list" => &["-f", "--files-from", path_str(&list)],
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
    // `-q` goes after a mode word, which counts only as the first word.
    let (mode, args) = match args.split_first() {
        Some((&"free-space", rest)) => (Some("free-space"), rest),
        Some((&"check", rest)) => (Some("check"), rest),
        _ => (None, args),
    };
    cmd.args(mode);
    if quiet {
        cmd.arg("-q");
    }
    let out = run_mode(cmd, args, "n\n", color);
    let normalize = |bytes| String::from_utf8(bytes).unwrap().replace(dir, "<tmp>");
    // the fixture's mount point appears as a refused target and as `facts.mount` in json.
    let fixture = path_str(Path::new(dir).parent().unwrap());
    // the release number of a json document changes with every version, like `--version`.
    let tool_version = format!("\"tool_version\":\"{}\"", env!("CARGO_PKG_VERSION"));
    let mut stdout = without_swap(
        &normalize(out.stdout)
            .replace(fixture, "<fixture>")
            .replace(&tool_version, "\"tool_version\":\"<version>\""),
    );
    let mut stderr = without_swap(&without_times(&without_animation(
        &normalize(out.stderr).replace(fixture, "<fixture>"),
    )));
    if matches!(scenario, "wipe-dry" | "wipe-decline") {
        stdout = free_space_card(&stdout);
        stderr = free_space_card(&stderr);
    }
    if scenario == "version" {
        let version = format!(" {}\n", env!("CARGO_PKG_VERSION"));
        assert!(stdout.ends_with(&version), "unexpected version: {stdout:?}");
    }
    let records = if scenario == "existing-log" {
        assert_eq!(fs::read(log).unwrap(), b"sensitive data");
        None
    } else if Path::new(log).exists() {
        // the target records name the fixture's mount point under `facts.mount`, as json does.
        let records = normalize(fs::read(log).unwrap()).replace(fixture, "<fixture>");
        Some(normalize_log(&records))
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

// one value when all modes agree, [pipe, tty] when only the terminal differs, else all four.
fn collapse(modes: [&Value; 4]) -> Value {
    let [pipe, pipe_quiet, tty, tty_quiet] = modes;
    if modes.iter().all(|mode| *mode == pipe) {
        pipe.clone()
    } else if pipe == pipe_quiet && tty == tty_quiet {
        json!([pipe, tty])
    } else {
        json!(modes)
    }
}

// the committed corpus format: one field per line, each value as compact json.
fn render(cases: &[(&str, [Value; 4])]) -> String {
    let cases: Vec<_> = cases
        .iter()
        .map(|(case, values)| {
            let fields: Vec<_> = FIELDS
                .iter()
                .zip(values)
                .map(|(field, value)| {
                    format!("    \"{field}\": {}", serde_json::to_string(value).unwrap())
                })
                .collect();
            format!("  \"{case}\": {{\n{}\n  }}", fields.join(",\n"))
        })
        .collect();
    format!("{{\n{}\n}}\n", cases.join(",\n"))
}

// the host volume used by the two wipe cases may report flash; the corpus never records that line.
fn blessing() -> bool {
    // an empty value counts as unset, like in tests/windows/vm/run.sh.
    let value = std::env::var_os("MUDO_GOLDEN_BLESS").filter(|value| !value.is_empty());
    assert!(
        value.as_ref().is_none_or(|value| value == "1"),
        "MUDO_GOLDEN_BLESS must be 1"
    );
    value.is_some()
}

const FIELDS: [&str; 4] = ["exit", "stdout", "stderr", "log"];

const CASES: [&str; 45] = [
    "dry",
    "decline",
    "erase-file",
    "erase-tree",
    "exclude",
    "exclude-dry",
    "exclude-json",
    "details-file",
    "details-tree",
    "explain-removed",
    "wipe-dry",
    "wipe-decline",
    "wipe-memory",
    "wipe-file",
    "check-none",
    "check-found",
    "check-erasing",
    "check-missing",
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
    "details-wipe-memory",
    "device",
    "device-mixed",
    "stdin-needs-force",
    "missing-list",
    "direct",
    "short-help",
    "help",
    "version",
];

const BASELINE: &str = include_str!("output_golden/linux.json");

#[test]
fn golden_baseline_is_canonical() {
    let baseline: Value = serde_json::from_str(BASELINE).unwrap();
    assert_eq!(baseline.as_object().unwrap().len(), CASES.len());
    let cases: Vec<_> = CASES
        .into_iter()
        .map(|case| {
            let expected = baseline.get(case).unwrap();
            assert_eq!(expected.as_object().unwrap().len(), FIELDS.len(), "{case}");
            let values = FIELDS.map(|field| {
                collapse(std::array::from_fn(|mode| {
                    expected_value(expected, field, mode >= 2, mode % 2 == 1)
                }))
            });
            (case, values)
        })
        .collect();
    assert!(
        render(&cases) == BASELINE,
        "linux.json is not canonical; bless it"
    );
}

#[test]
fn live_lines_and_elapsed_times_are_left_out() {
    let drawn = "card\n\r| checking 3 entries\r/ checking 9 entries\r                    \rerased 1 file (14 bytes) in 2 s\n";
    assert_eq!(
        without_times(&without_animation(drawn)),
        "card\nerased 1 file (14 bytes)\n"
    );
    let free = "\x1b[32merased\x1b[0m the free space of /x: 2.0 mib written in 23 min 18 s; temporary\n  files removed\n";
    assert_eq!(
        without_times(free),
        "\x1b[32merased\x1b[0m the free space of /x: 2.0 mib written; temporary\n  files removed\n"
    );
    // other lines keep their times, and a path with ` in ` keeps it.
    let kept = "  git: could not check (no complete answer in 5 s)\nerased 1 file (2 bytes) in 1 h 2 min\nerased <tmp>/in 5 sets (3 bytes)\n";
    assert_eq!(
        without_times(kept),
        "  git: could not check (no complete answer in 5 s)\nerased 1 file (2 bytes)\nerased <tmp>/in 5 sets (3 bytes)\n"
    );
    assert_eq!(without_animation("plain\n"), "plain\n");
}

#[test]
fn the_free_space_card_keeps_its_shape_without_the_machines_volume() {
    let card = "  free space of <tmp>  28.6 gib\n    - ext4 on /dev/sda2, including 5.6 gib reserved for root\n    - / stays full while this runs: programs writing to it may fail\n    - 2 btrfs snapshots of this subvolume hold blocks that are not free space\n\n  \x1b[33m?\x1b[0m cannot tell if the fill reaches old blocks: / does not report its disk type\n  not checked: blocks held by open files, backup tools, swap\n\n\x1b[1merase the free space of <tmp> (28.6 gib)? [y/N/?] \x1b[0mn\nnothing was erased\n";
    assert_eq!(
        free_space_card(card),
        "  free space of <tmp>  <size>\n    <volume facts>\n\n  <fill verdict>\n  not checked: blocks held by open files, backup tools, swap\n\n\x1b[1merase the free space of <tmp> (<size>)? [y/N/?] \x1b[0mn\nnothing was erased\n"
    );
    let other = "error: <tmp> is on tmpfs\nnothing was erased\n";
    assert_eq!(free_space_card(other), other);
}

#[test]
fn cli_output_matches_baseline() {
    crate::common::require_sudo!(root);
    let bless = blessing();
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
            std::env::var_os("CI").is_none() && !bless,
            "could not mount golden fixture"
        );
        return;
    }
    let _mount = Mount(mount.clone());
    // blessing never reads the old corpus, so a new case or a broken file can be regenerated.
    let baseline: Option<Value> = (!bless).then(|| {
        let baseline: Value = serde_json::from_str(BASELINE).unwrap();
        assert_eq!(baseline.as_object().unwrap().len(), CASES.len());
        baseline
    });
    let mut blessed = Vec::new();
    for scenario in CASES {
        // mode index: 2 * color + quiet.
        let modes: [Value; 4] = std::array::from_fn(|mode| {
            exercise(root.path(), &mount, scenario, mode >= 2, mode % 2 == 1)
        });
        if bless {
            let values = std::array::from_fn(|field| {
                collapse(modes.each_ref().map(|actual| &actual[field]))
            });
            blessed.push((scenario, values));
            continue;
        }
        let expected = baseline.as_ref().unwrap().get(scenario).unwrap();
        for (mode, actual) in modes.iter().enumerate() {
            let (color, quiet) = (mode >= 2, mode % 2 == 1);
            for (field, actual) in FIELDS.into_iter().zip(actual.as_array().unwrap()) {
                assert_eq!(
                    actual,
                    expected_value(expected, field, color, quiet),
                    "{scenario} {field}, color={color}, quiet={quiet}"
                );
            }
        }
    }
    if bless {
        // written in place so the file keeps its owner when the test runs as root.
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/output_golden/linux.json");
        fs::write(path, render(&blessed)).unwrap();
        eprintln!("blessed tests/output_golden/linux.json");
    }
}
