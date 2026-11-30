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
        ["mudo", "-f", "--i-know-what-i-am-doing"]
            .into_iter()
            .chain(flags.iter().copied())
            .chain(paths.iter().copied()),
    )
    .unwrap();
    let opts = Options {
        passes: 1,
        zero: false,
        verbose: false,
        force: true,
        kill_holders: false,
        allow_protected: true,
        quiet: true,
        verify: false,
    };
    super::super::erase(&cli.paths, &cli, &opts)
}

fn test_child(name: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    let (_, name) = name.split_once("::").unwrap();
    command.args(["--ignored", "--exact", name, "--nocapture"]);
    command
}

#[test]
#[ignore = "requires the disposable virtio mutation probe disk"]
fn device_confirmation_requires_a_terminal_and_the_exact_path() {
    const CHILD: &str = "MUDO_TEST_DEVICE_CONFIRMATION_CHILD";
    if std::env::var_os(CHILD).is_some() {
        assert_eq!(
            erase_probe(&[FIRST], &[]),
            ExitCode::from(crate::EXIT_DECLINED)
        );
        return;
    }

    let child = || {
        let mut command = test_child(concat!(
            module_path!(),
            "::device_confirmation_requires_a_terminal_and_the_exact_path"
        ));
        command.env(CHILD, "1");
        command
    };

    let pipe = child().stdin(Stdio::null()).output().unwrap();
    let stderr = String::from_utf8_lossy(&pipe.stderr);
    assert!(pipe.status.success(), "{stderr}");
    assert!(
        stderr.contains("the device path must be typed at a terminal"),
        "{stderr}"
    );

    let pty = openpty(None, None).unwrap();
    let mut master = File::from(pty.master);
    master.write_all(b"wrong path\n").unwrap();
    let terminal = child().stdin(Stdio::from(pty.slave)).output().unwrap();
    let stderr = String::from_utf8_lossy(&terminal.stderr);
    assert!(terminal.status.success(), "{stderr}");
    assert!(stderr.contains("type the device path"), "{stderr}");
    assert!(stderr.contains("aborted, nothing was erased."), "{stderr}");
}

#[test]
#[ignore = "requires both disposable virtio mutation disks"]
fn device_recheck_uses_the_exit_code_for_its_position() {
    const CHILD: &str = "MUDO_TEST_CHANGED_DEVICE_CHILD";
    let paths = [FIRST, SECOND];
    if let Ok(position) = std::env::var(CHILD) {
        let expected = if position == "0" {
            crate::EXIT_INVALID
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
        let pty = openpty(None, None).unwrap();
        let mut master = File::from(pty.master);
        let mut command = test_child(concat!(
            module_path!(),
            "::device_recheck_uses_the_exit_code_for_its_position"
        ));
        let mut child = command
            .env(CHILD, changed.to_string())
            .stdin(Stdio::from(pty.slave))
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stderr = BufReader::new(child.stderr.take().unwrap());
        let mut tail = Vec::new();
        let mut attribute = None;
        for (index, path) in paths.iter().enumerate() {
            let mut field = Vec::new();
            loop {
                field.clear();
                assert_ne!(stderr.read_until(b':', &mut field).unwrap(), 0);
                if field
                    .windows(b"type the device path".len())
                    .any(|part| part == b"type the device path")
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
        read.unwrap();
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
        // the third disposition query is reached after the sigterm handler is installed.
        let exit = crate::fault::with_hook(
            "sigaction_query",
            3,
            || raise(Signal::SIGTERM).unwrap(),
            || erase_probe(&[FIRST], &[]),
        );
        assert_eq!(exit, ExitCode::from(crate::EXIT_DECLINED));
        return;
    }

    let pty = openpty(None, None).unwrap();
    let mut master = File::from(pty.master);
    writeln!(master, "{FIRST}").unwrap();
    let output = test_child(concat!(
        module_path!(),
        "::device_interruption_before_first_write_declines_the_erase"
    ))
    .env(CHILD, "1")
    .stdin(Stdio::from(pty.slave))
    .output()
    .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(stderr.contains("aborted, nothing was erased."), "{stderr}");
}

#[test]
#[ignore = "requires the disposable virtio mutation probe disk"]
fn device_distinguishes_first_and_later_buffer_failures() {
    const CHILD: &str = "MUDO_TEST_DEVICE_BUFFER_FAILURE_CALL";
    if let Ok(call) = std::env::var(CHILD) {
        let call = call.parse().unwrap();
        let paths = [FIRST, SECOND];
        let expected = if call == 1 {
            crate::EXIT_INVALID
        } else {
            crate::EXIT_INCOMPLETE
        };
        let exit = crate::fault::with_failure("device_buffer", call, libc::ENOMEM, || {
            erase_probe(&paths, &[])
        });
        assert_eq!(exit, ExitCode::from(expected));
        return;
    }

    for (call, detail) in [
        ("1", "no device was written"),
        ("2", "this device and any later targets were not erased"),
    ] {
        let pty = openpty(None, None).unwrap();
        let mut master = File::from(pty.master);
        writeln!(master, "{FIRST}\n{SECOND}").unwrap();
        let output = test_child(concat!(
            module_path!(),
            "::device_distinguishes_first_and_later_buffer_failures"
        ))
        .env(CHILD, call)
        .stdin(Stdio::from(pty.slave))
        .output()
        .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{stderr}");
        assert!(stderr.contains(detail), "{stderr}");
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
        (
            "write",
            "device partly overwritten, the data cannot be restored",
        ),
    ] {
        let pty = openpty(None, None).unwrap();
        let mut master = File::from(pty.master);
        writeln!(master, "{FIRST}").unwrap();
        let output = test_child(concat!(
            module_path!(),
            "::device_distinguishes_io_failure_from_interruption"
        ))
        .env(CHILD, operation)
        .stdin(Stdio::from(pty.slave))
        .output()
        .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{stderr}");
        assert!(stderr.contains(detail), "{stderr}");
    }
}

#[test]
#[ignore = "requires the disposable virtio mutation probe disk"]
fn device_explain_keeps_the_caveat_for_unknown_media() {
    const CHILD: &str = "MUDO_TEST_DEVICE_EXPLAIN_CHILD";
    if std::env::var_os(CHILD).is_some() {
        assert_eq!(
            erase_probe(&[FIRST], &["--explain", "--dry-run"]),
            ExitCode::SUCCESS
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
    let caveat = "flash/non-rotational storage may keep blocks";
    assert!(
        stdout.contains(caveat) || stderr.contains(caveat),
        "{stdout}{stderr}"
    );
}
