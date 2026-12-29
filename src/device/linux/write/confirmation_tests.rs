use std::io::{BufRead, BufReader, Read};
use std::process::{Command, ExitCode, Stdio};

use clap::Parser;
use nix::pty::openpty;

use super::*;
use crate::cli::Cli;

const FIRST: &str = "/dev/disk/by-id/virtio-mutation-probe";
const SECOND: &str = "/dev/disk/by-id/virtio-mutation-next";

fn erase_probe(paths: &[&str], flags: &[&str]) -> ExitCode {
    let cli = Cli::try_parse_from(
        ["mudo", "-y", "--i-know-what-i-am-doing"]
            .into_iter()
            .chain(flags.iter().copied())
            .chain(paths.iter().copied()),
    )
    .unwrap();
    let opts = Options {
        verbose: false,
        force: true,
        kill_holders: false,
        allow_protected: true,
        quiet: true,
        read_back: false,
    };
    super::super::erase(&cli.paths, &cli, &opts)
}

fn test_child(name: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    let (_, name) = name.split_once("::").unwrap();
    command.args(["--ignored", "--exact", name, "--nocapture"]);
    command
}

/// puts the child's stdin and stderr on a new terminal, as the device question needs both. the
/// returned master side reads what the child prints, with the echo of what is typed, and takes the
/// answers.
fn attach_terminal(command: &mut Command) -> File {
    use nix::fcntl::{FcntlArg, FdFlag, fcntl};

    let pty = openpty(None, None).unwrap();
    for fd in [&pty.master, &pty.slave] {
        fcntl(fd, FcntlArg::F_SETFD(FdFlag::FD_CLOEXEC)).unwrap();
    }
    let slave = File::from(pty.slave);
    command
        .stdin(Stdio::from(slave.try_clone().unwrap()))
        .stdout(Stdio::null())
        .stderr(Stdio::from(slave));
    File::from(pty.master)
}

/// reads the terminal until the child and its copies of the slave are gone.
fn read_terminal(mut master: File) -> String {
    let mut text = Vec::new();
    if let Err(err) = master.read_to_end(&mut text) {
        // linux reports eio when the last slave descriptor closes.
        assert_eq!(err.raw_os_error(), Some(libc::EIO));
    }
    String::from_utf8_lossy(&text).into_owned()
}

/// runs the child on a terminal with `input` typed ahead; gives whether it passed and what the
/// terminal showed.
fn run_on_terminal(mut command: Command, input: &str) -> (bool, String) {
    let mut master = attach_terminal(&mut command);
    master.write_all(input.as_bytes()).unwrap();
    let mut child = command.spawn().unwrap();
    // the parent's copies of the slave must close, or the read never ends.
    drop(command);
    let text = read_terminal(master);
    (child.wait().unwrap().success(), text)
}

#[test]
#[ignore = "requires the disposable virtio mutation probe disk"]
fn device_confirmation_requires_a_terminal_and_the_exact_path() {
    const CHILD: &str = "MUDO_TEST_DEVICE_CONFIRMATION_CHILD";
    if let Ok(expected) = std::env::var(CHILD) {
        let expected = if expected == "usage" {
            crate::EXIT_USAGE
        } else {
            crate::EXIT_NOT_CONFIRMED
        };
        assert_eq!(erase_probe(&[FIRST], &[]), ExitCode::from(expected));
        return;
    }

    let child = |expected| {
        let mut command = test_child(concat!(
            module_path!(),
            "::device_confirmation_requires_a_terminal_and_the_exact_path"
        ));
        command.env(CHILD, expected);
        command
    };

    // -y is given, so only the device check stops a run without a terminal.
    let pipe = child("usage").stdin(Stdio::null()).output().unwrap();
    let stderr = String::from_utf8_lossy(&pipe.stderr);
    assert!(pipe.status.success(), "{stderr}");
    assert!(
        stderr.contains("error: cannot ask the question: stdin or stderr is not a terminal"),
        "{stderr}"
    );
    assert!(stderr.contains("-y does not skip that"), "{stderr}");

    let (passed, terminal) = run_on_terminal(child("declined"), "wrong path\n");
    assert!(passed, "{terminal}");
    assert!(
        terminal.contains(&format!("type {FIRST} to confirm [?]:")),
        "{terminal}"
    );
    assert!(
        terminal.contains("the device path did not match; nothing was erased"),
        "{terminal}"
    );
}

#[test]
#[ignore = "requires both disposable virtio mutation disks"]
fn device_recheck_uses_the_exit_code_for_its_position() {
    const CHILD: &str = "MUDO_TEST_CHANGED_DEVICE_CHILD";
    let paths = [FIRST, SECOND];
    if let Ok(position) = std::env::var(CHILD) {
        let expected = if position == "0" {
            crate::EXIT_STOPPED
        } else {
            crate::EXIT_INCOMPLETE
        };
        assert_eq!(erase_probe(&paths, &[]), ExitCode::from(expected));
        return;
    }

    enum Attribute {
        Changed(std::path::PathBuf, String),
        Mounted(std::path::PathBuf),
    }

    impl Drop for Attribute {
        fn drop(&mut self) {
            let restored = match self {
                Self::Changed(path, original) => std::fs::write(path, original).is_ok(),
                Self::Mounted(path) => Command::new("umount")
                    .arg("--")
                    .arg(path)
                    .status()
                    .is_ok_and(|status| status.success()),
            };
            if !std::thread::panicking() {
                assert!(restored, "could not restore the guest fixture attribute");
            }
        }
    }

    let mut invalid = tempfile::NamedTempFile::new().unwrap();
    invalid.write_all(b"not available\n").unwrap();
    for (unreadable, changed) in [(false, 0), (false, 1), (true, 0), (true, 1)] {
        let target = Target::resolve(Path::new(paths[changed])).unwrap();
        let mut command = test_child(concat!(
            module_path!(),
            "::device_recheck_uses_the_exit_code_for_its_position"
        ));
        command.env(CHILD, changed.to_string());
        let mut master = attach_terminal(&mut command);
        let mut child = command.spawn().unwrap();
        drop(command);
        let mut stderr = BufReader::new(master.try_clone().unwrap());
        let mut tail = Vec::new();
        let mut attribute = None;
        for (index, path) in paths.iter().enumerate() {
            let mut field = Vec::new();
            loop {
                field.clear();
                assert_ne!(stderr.read_until(b':', &mut field).unwrap(), 0);
                if field
                    .windows(b"to confirm [?]".len())
                    .any(|part| part == b"to confirm [?]")
                {
                    break;
                }
            }
            if index == changed {
                attribute = Some(if unreadable {
                    let path = target.sys.join("queue/logical_block_size");
                    assert!(
                        Command::new("mount")
                            .args(["--bind", "--"])
                            .arg(invalid.path())
                            .arg(&path)
                            .status()
                            .unwrap()
                            .success()
                    );
                    Attribute::Mounted(path)
                } else {
                    let path = target.sys.join("queue/rotational");
                    let original = std::fs::read_to_string(&path).unwrap();
                    let replacement = if original.trim() == "0" { "1\n" } else { "0\n" };
                    std::fs::write(&path, replacement).unwrap();
                    Attribute::Changed(path, original)
                });
            }
            writeln!(master, "{path}").unwrap();
        }
        let read = stderr.read_to_end(&mut tail);
        let status = child.wait();
        drop(attribute);
        if let Err(err) = read {
            // linux reports eio when the last slave descriptor closes.
            assert_eq!(err.raw_os_error(), Some(libc::EIO));
        }
        assert!(
            status.unwrap().success(),
            "{}",
            String::from_utf8_lossy(&tail)
        );
    }
}

#[test]
#[ignore = "requires the disposable virtio mutation probe disk"]
fn device_interruption_before_first_write_declines_the_erase() {
    use nix::sys::signal::{Signal, raise};

    const CHILD: &str = "MUDO_TEST_DEVICE_PREWRITE_INTERRUPT";
    if std::env::var_os(CHILD).is_some() {
        // the third disposition query is reached after the sigterm handler is installed, before
        // the question: the typed path is not read and nothing is written.
        let exit = crate::fault::with_hook(
            "sigaction_query",
            3,
            || raise(Signal::SIGTERM).unwrap(),
            || erase_probe(&[FIRST], &[]),
        );
        assert_eq!(exit, ExitCode::from(crate::EXIT_NOT_CONFIRMED));
        return;
    }

    let mut command = test_child(concat!(
        module_path!(),
        "::device_interruption_before_first_write_declines_the_erase"
    ));
    command.env(CHILD, "1");
    let (passed, terminal) = run_on_terminal(command, &format!("{FIRST}\n"));
    assert!(passed, "{terminal}");
    assert!(terminal.contains("nothing was erased"), "{terminal}");
}

#[test]
#[ignore = "requires the disposable virtio mutation probe disk"]
fn device_distinguishes_first_and_later_buffer_failures() {
    const CHILD: &str = "MUDO_TEST_DEVICE_BUFFER_FAILURE_CALL";
    if let Ok(call) = std::env::var(CHILD) {
        let call = call.parse().unwrap();
        let paths = [FIRST, SECOND];
        let expected = if call == 1 {
            crate::EXIT_STOPPED
        } else {
            crate::EXIT_INCOMPLETE
        };
        crate::document::start(true);
        let exit = crate::fault::with_failure("device_buffer", call, libc::ENOMEM, || {
            erase_probe(&paths, &["--json"])
        });
        assert_eq!(exit, ExitCode::from(expected));
        let doc: serde_json::Value =
            serde_json::from_str(&crate::document::rendered(exit)).unwrap();
        assert_eq!(doc["targets"][call - 1]["result"]["failed"], 1, "{doc}");
        assert_eq!(doc["targets"][call - 1]["result"]["erased"], 0, "{doc}");
        return;
    }

    for (call, detail) in [
        ("1", "nothing was erased"),
        ("2", "this device and any later targets were not erased"),
    ] {
        let mut command = test_child(concat!(
            module_path!(),
            "::device_distinguishes_first_and_later_buffer_failures"
        ));
        command.env(CHILD, call);
        let (passed, terminal) = run_on_terminal(command, &format!("{FIRST}\n{SECOND}\n"));
        assert!(passed, "{terminal}");
        assert!(terminal.contains(detail), "{terminal}");
    }
}

#[test]
#[ignore = "requires the disposable virtio mutation probe disk"]
fn device_distinguishes_io_failure_from_interruption() {
    const CHILD: &str = "MUDO_TEST_DEVICE_WRITE_FAILURE_CHILD";
    if let Ok(operation) = std::env::var(CHILD) {
        let (call, code) = if operation == "sync" {
            ("fdatasync", libc::EIO)
        } else {
            ("write", libc::EINTR)
        };
        let exit = crate::fault::with_failure(call, 1, code, || erase_probe(&[FIRST], &[]));
        assert_eq!(exit, ExitCode::from(crate::EXIT_INCOMPLETE));
        return;
    }

    for (operation, detail) in [
        ("sync", "could not flush the pass"),
        ("write", "may be partly overwritten"),
    ] {
        let mut command = test_child(concat!(
            module_path!(),
            "::device_distinguishes_io_failure_from_interruption"
        ));
        command.env(CHILD, operation);
        let (passed, terminal) = run_on_terminal(command, &format!("{FIRST}\n"));
        assert!(passed, "{terminal}");
        assert!(terminal.contains(detail), "{terminal}");
    }
}

#[test]
#[ignore = "requires the disposable virtio mutation probe disk"]
fn device_explain_keeps_the_caveat_for_unknown_media() {
    const CHILD: &str = "MUDO_TEST_DEVICE_EXPLAIN_CHILD";
    if std::env::var_os(CHILD).is_some() {
        assert_eq!(
            erase_probe(&[FIRST], &["-v", "--dry-run"]),
            ExitCode::from(crate::EXIT_DONE)
        );
        return;
    }

    let output = test_child(concat!(
        module_path!(),
        "::device_explain_keeps_the_caveat_for_unknown_media"
    ))
    .env(CHILD, "1")
    .stdin(Stdio::null())
    .output()
    .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stdout}{stderr}");
    let caveat = "flash or unknown media may keep blocks that an overwrite cannot reach";
    assert!(
        stdout.contains(caveat) || stderr.contains(caveat),
        "{stdout}{stderr}"
    );
}
