// ctrl+c and sigterm during an erase (unix).
// run in the vm only (tests erase files): cargo test --locked --test signals
#[cfg(unix)]
mod common;

/// signal tests during an erase: the tests wait for the first pass line before they send anything, so
/// the erase has started. signals at the question are in `tests/prompt.rs`.
#[cfg(unix)]
mod interrupt {
    use std::fs::{self, File};
    use std::io::{BufRead, BufReader, Read, Write};
    use std::path::Path;
    use std::process::{Command, Stdio};

    use nix::sys::signal::{Signal, kill};
    use nix::unistd::Pid;

    use crate::common::*;

    // the erase is still running when the signal arrives: the signal is sent right after the pass line,
    // which is printed once the file is hidden, and one pass of random data over 128 MiB takes far longer
    // than delivering a signal: seconds in a test build, where the random generator is not optimized.
    // the interrupt is checked before each object and in every 1 MiB write chunk. a signal before the
    // file is hidden would end the run with `nothing was erased` instead.
    const BIG_FILE: u64 = 128 * 1024 * 1024;
    /// the start of the `-v` line printed once the file is hidden, before the first write.
    const PASS_LINE: &str = "  pass 1/";

    fn signal_command() -> Command {
        let mut command = Command::new("sudo");
        // exec preserves the reported pid; signal mudo itself rather than sudo's monitor process.
        command
            .args([
                "-n",
                "sh",
                "-c",
                "printf 'signal-target:%s\\n' \"$$\" >&2; exec \"$@\"",
                "sh",
            ])
            .arg(BIN)
            .args(["apt", "opt", "gop", "stop", "remove"]);
        command
    }

    fn create_big_file(path: &Path) {
        let mut file = File::create(path).unwrap();
        // an all-hole file can finish without writes, before the signal reaches the process.
        let data = vec![0x55; 1024 * 1024];
        for _ in 0..BIG_FILE / data.len() as u64 {
            file.write_all(&data).unwrap();
        }
        file.sync_all().unwrap();
    }

    struct Run {
        code: Option<i32>,
        stderr: String,
        entries: Vec<String>,
        len: Option<u64>,
    }

    fn erase_and_interrupt(signals: &[Signal]) -> Run {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("big.bin");
        create_big_file(&file);

        let mut child = signal_command()
            .args(["-f", "-v", path_str(&file)])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("failed to start binary");
        let mut reader = BufReader::new(child.stderr.take().unwrap());
        let mut stderr = String::new();
        let mut target = None;
        loop {
            let mut line = String::new();
            assert!(
                reader.read_line(&mut line).unwrap() > 0,
                "erase did not start"
            );
            stderr.push_str(&line);
            if let Some(pid) = line.strip_prefix("signal-target:") {
                target = Some(pid.trim().parse::<i32>().unwrap());
            }
            if line.starts_with(PASS_LINE) {
                break;
            }
        }

        let pid = Pid::from_raw(target.expect("sudo shell did not report the target pid"));
        for signal in signals {
            kill(pid, *signal).unwrap();
        }

        reader.read_to_string(&mut stderr).unwrap();
        let status = child.wait().unwrap();

        let mut entries: Vec<String> = fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        entries.sort();
        let len = entries
            .first()
            .and_then(|name| fs::metadata(dir.path().join(name)).ok())
            .map(|meta| meta.len());
        Run {
            code: status.code(),
            stderr,
            entries,
            len,
        }
    }

    /// what the first signal prints: the stop, then one summary with the file that may be partly
    /// overwritten.
    const STOPPING: &str =
        "stopping: the current file may be partly overwritten (ctrl+c again quits at once)\n";
    const INTERRUPTED: &str = "interrupted: erased 0 of 1 entry; big.bin may be partly overwritten and is kept\n  help: review remaining paths with -n and use a new log if needed\n";

    #[test]
    fn interrupted_file_with_a_new_version_at_its_name_reports_the_kept_path() {
        crate::common::require_sudo!(root);
        for logged in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("work");
            let log = dir.path().join("audit");
            create_big_file(&file);
            let mut command = signal_command();
            if logged {
                command.arg("--log").arg(&log);
            }
            let mut child = command
                .arg("-yv")
                .arg(&file)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            let mut reader = BufReader::new(child.stderr.take().unwrap());
            let mut pid = None;
            let mut text = String::new();
            loop {
                let mut line = String::new();
                assert!(reader.read_line(&mut line).unwrap() > 0, "{text}");
                text.push_str(&line);
                if let Some(value) = line.strip_prefix("signal-target:") {
                    pid = Some(Pid::from_raw(value.trim().parse().unwrap()));
                }
                if line.starts_with(PASS_LINE) {
                    break;
                }
            }
            let mut new = File::create_new(&file).unwrap();
            new.write_all(b"new version").unwrap();
            kill(pid.unwrap(), Signal::SIGTERM).unwrap();
            reader.read_to_string(&mut text).unwrap();
            let out = child.wait_with_output().unwrap();
            assert_eq!(out.status.code(), Some(4), "{text}");
            let hidden = fs::read_dir(dir.path())
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .find(|path| path != &file && path != &log)
                .unwrap();
            let recovery = hidden.canonicalize().unwrap();
            assert!(text.contains(path_str(&recovery)), "{text}");
            assert!(!text.contains("run the same command"), "{text}");
            assert_eq!(fs::read(&file).unwrap(), b"new version");
            assert_eq!(fs::metadata(&hidden).unwrap().len(), BIG_FILE);
            if logged {
                assert!(
                    fs::read_to_string(log)
                        .unwrap()
                        .contains(path_str(&recovery))
                );
            }
        }
    }

    #[test]
    fn sigint_keeps_partly_erased_file_under_its_name() {
        crate::common::require_sudo!(root);
        let run = erase_and_interrupt(&[Signal::SIGINT]);

        assert_eq!(run.code, Some(4), "stderr:\n{}", run.stderr);
        let stopping = run.stderr.find(STOPPING);
        let interrupted = run.stderr.find(INTERRUPTED);
        assert!(
            stopping.is_some() && stopping < interrupted,
            "{}",
            run.stderr
        );
        assert!(
            !run.stderr.contains("interrupted by signal"),
            "{}",
            run.stderr
        );
        assert_eq!(run.entries, ["big.bin"]);
        assert_eq!(run.len, Some(BIG_FILE));
    }

    #[test]
    fn sigterm_keeps_partly_erased_file_under_its_name() {
        crate::common::require_sudo!(root);
        let run = erase_and_interrupt(&[Signal::SIGTERM]);

        assert_eq!(run.code, Some(4), "stderr:\n{}", run.stderr);
        assert_eq!(run.entries, ["big.bin"]);
        assert_eq!(run.len, Some(BIG_FILE));
    }

    #[test]
    fn sighup_keeps_partly_erased_file_under_its_name() {
        crate::common::require_sudo!(root);
        let run = erase_and_interrupt(&[Signal::SIGHUP]);

        assert_eq!(run.code, Some(4), "stderr:\n{}", run.stderr);
        assert!(run.stderr.contains(STOPPING), "{}", run.stderr);
        assert!(run.stderr.contains(INTERRUPTED), "{}", run.stderr);
        assert_eq!(run.entries, ["big.bin"]);
        assert_eq!(run.len, Some(BIG_FILE));
    }

    #[test]
    fn second_interrupt_stops_the_erase_without_success() {
        crate::common::require_sudo!(root);
        // the second signal usually arrives before the write loop has seen the first one, and the process
        // exits with 130. under load the first signal is handled alone and the run ends with 4. both are
        // interrupts, so the test accepts either; the file is not erased in both cases.
        let run = erase_and_interrupt(&[Signal::SIGINT, Signal::SIGTERM]);

        assert!(matches!(run.code, Some(4 | 130)), "stderr:\n{}", run.stderr);
        assert_eq!(run.entries.len(), 1);
        // the exit at once ends with the line the signal handler writes. once the file is under its
        // hidden name, the line names it, and that is the name the file keeps.
        if run.code == Some(130) {
            const NAMED: &str =
                "quit at once: the file being written may stay partly overwritten as ";
            let last = run.stderr.lines().last().unwrap_or_default();
            match last.strip_prefix(NAMED) {
                Some(path) => assert_eq!(
                    std::path::Path::new(path)
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned()),
                    run.entries.first().cloned(),
                    "{}",
                    run.stderr
                ),
                None => assert!(
                    run.stderr.ends_with("quit at once: the file being written may stay partly overwritten under a hidden name in its directory\n"),
                    "{}",
                    run.stderr
                ),
            }
        }
    }

    #[test]
    fn interrupt_inside_a_tree_keeps_the_tree_and_the_big_file() {
        crate::common::require_sudo!(root);
        let dir = tempfile::tempdir().unwrap();
        let tree = dir.path().join("tree");
        fs::create_dir_all(tree.join("sub")).unwrap();
        create_big_file(&tree.join("sub/big.bin"));

        let mut child = signal_command()
            .args(["-f", "-r", "-v", path_str(&tree)])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("failed to start binary");
        let mut reader = BufReader::new(child.stderr.take().unwrap());
        let mut stderr = String::new();
        let mut target = None;
        loop {
            let mut line = String::new();
            assert!(
                reader.read_line(&mut line).unwrap() > 0,
                "erase did not start"
            );
            stderr.push_str(&line);
            if let Some(pid) = line.strip_prefix("signal-target:") {
                target = Some(pid.trim().parse::<i32>().unwrap());
            }
            if line.starts_with(PASS_LINE) {
                break;
            }
        }
        kill(
            Pid::from_raw(target.expect("sudo shell did not report the target pid")),
            Signal::SIGINT,
        )
        .unwrap();
        reader.read_to_string(&mut stderr).unwrap();
        let status = child.wait().unwrap();

        // the walk stops: the tree and the directory holding the big file stay, the big file keeps its
        // name and size, and no hidden name is left behind. the pass line is printed after hiding the
        // only file in the tree, so the signal interrupts an active recursive erase.
        assert_eq!(status.code(), Some(4), "stderr:\n{stderr}");
        // the tree, its directory and the big file are 3 entries; the file is named relative to
        // the tree.
        assert!(
            stderr.contains("interrupted: erased 0 of 3 entries; sub/big.bin may be partly overwritten and is kept; the rest is untouched\n"),
            "stderr:\n{stderr}"
        );
        assert!(tree.is_dir());
        assert_eq!(
            fs::metadata(tree.join("sub/big.bin")).unwrap().len(),
            BIG_FILE
        );
        for dir in [&tree, &tree.join("sub")] {
            for entry in fs::read_dir(dir).unwrap() {
                let name = entry.unwrap().file_name();
                assert!(!name.to_string_lossy().starts_with('.'), "{name:?} left");
            }
        }
    }
}
