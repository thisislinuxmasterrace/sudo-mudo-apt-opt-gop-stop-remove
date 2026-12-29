// the y/n confirmation on a terminal: accept, decline, empty answer, end of input, a signal at the
// question, and the refusal to ask without a terminal.
// run in the vm only (tests erase files): cargo test --locked --test prompt
mod common;

use common::*;

const NO_TERMINAL: &str = "error: cannot ask the question: stdin or stderr is not a terminal\n  help: add -y to erase without a question, or -n to only look\n";

#[test]
fn without_a_terminal_the_run_stops_before_looking_at_the_paths() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "a.txt");
    let missing = dir.path().join("missing.txt");

    // an answer in a pipe is never read; a missing path is not even looked at.
    for args in [vec![path_str(&file)], vec![path_str(&missing)]] {
        let out = run(&args, "y\n");

        assert_exit(&out, 2);
        assert_eq!(String::from_utf8_lossy(&out.stderr), NO_TERMINAL);
        assert!(out.stdout.is_empty());
    }
    assert!(file.exists());

    let wipe = run(&["free-space", path_str(dir.path())], "y\n");
    assert_exit(&wipe, 2);
    assert_eq!(String::from_utf8_lossy(&wipe.stderr), NO_TERMINAL);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn force_and_dry_run_need_no_terminal() {
    crate::common::require_sudo!();
    let dir = tempfile::tempdir().unwrap();
    let file = write_file(dir.path(), "a.txt");

    assert_exit(&run(&["--dry-run", path_str(&file)], ""), 0);
    assert!(file.exists());
    assert_exit(&run(&["-f", path_str(&file)], ""), 0);
    assert!(!file.exists());
}

#[cfg(unix)]
mod on_a_terminal {
    use std::io::Write;
    use std::process::{Output, Stdio};

    use nix::sys::signal::{Signal, kill};

    use crate::NO_TERMINAL;
    use crate::common::terminal::{
        Step, Terminal, answer, command_with_pid, read_pid, run_on_terminal,
    };
    use crate::common::*;

    #[test]
    fn accepted_prompt_erases_file() {
        crate::common::require_sudo!();
        let dir = tempfile::tempdir().unwrap();
        let file = write_file(dir.path(), "a.txt");

        let out = answer(&[path_str(&file)], &["y\n"]);

        assert_exit(&out, 0);
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("erase 1 file (14 bytes)? [y/N/?] y\n")
        );
        assert!(!file.exists());
    }

    #[test]
    fn declined_prompt_keeps_file() {
        crate::common::require_sudo!();
        let dir = tempfile::tempdir().unwrap();
        let file = write_file(dir.path(), "a.txt");

        let out = answer(&[path_str(&file)], &["n\n"]);

        assert_exit(&out, 3);
        assert!(file.exists());
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.ends_with("erase 1 file (14 bytes)? [y/N/?] n\nnothing was erased\n"),
            "{stderr}"
        );
        assert!(!stderr.contains("aborted"), "{stderr}");
    }

    #[test]
    fn empty_answer_keeps_file() {
        crate::common::require_sudo!();
        let dir = tempfile::tempdir().unwrap();
        let file = write_file(dir.path(), "a.txt");

        let out = answer(&[path_str(&file)], &["\n"]);

        assert_exit(&out, 3);
        assert!(String::from_utf8_lossy(&out.stderr).ends_with("[y/N/?] \nnothing was erased\n"));
        assert!(file.exists());
    }

    #[test]
    fn end_of_input_at_the_question_keeps_file() {
        crate::common::require_sudo!();
        let dir = tempfile::tempdir().unwrap();
        let file = write_file(dir.path(), "a.txt");

        let mut command = command();
        command.arg(path_str(&file)).env("TERM", "dumb");
        let out = run_on_terminal(command, vec![Step::Eof]);

        assert_exit(&out, 3);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.ends_with("[y/N/?] \nnothing was erased (no answer)\n"),
            "{stderr}"
        );
        assert!(file.exists());
    }

    /// signals the binary at its question, then types `typed`. kill queues the signal before it
    /// returns, so the signal is pending before the answer can be read, and it is handled at the
    /// latest when the read returns.
    fn signal_at_question(signal: Signal, typed: &'static str) -> (Output, bool) {
        let dir = tempfile::tempdir().unwrap();
        let file = write_file(dir.path(), "a.txt");
        let pid_file = dir.path().join("pid");
        let mut command = command_with_pid(&pid_file);
        command.arg(path_str(&file)).stdout(Stdio::null());
        let terminal = Terminal::new();
        let mut keyboard = terminal.keyboard();
        terminal.attach(&mut command);
        let mut child = command.spawn().unwrap();
        drop(command);
        let stderr = terminal.converse(vec![
            Step::Run(Box::new(|| {
                kill(read_pid(&pid_file), signal).unwrap();
                keyboard.write_all(typed.as_bytes()).unwrap();
            })),
            Step::Leave,
        ]);
        let status = child.wait().unwrap();
        let out = Output {
            status,
            stdout: Vec::new(),
            stderr,
        };
        (out, file.exists())
    }

    #[test]
    fn a_signal_at_the_question_erases_nothing() {
        crate::common::require_sudo!(root);
        for signal in [Signal::SIGINT, Signal::SIGTERM, Signal::SIGHUP] {
            let (out, kept) = signal_at_question(signal, "");

            assert_exit(&out, 3);
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(
                stderr.ends_with("[y/N/?] \nnothing was erased\n"),
                "{signal}: {stderr}"
            );
            assert!(kept, "{signal}");
        }
    }

    #[test]
    fn a_signal_before_the_answer_is_read_wins_over_yes() {
        crate::common::require_sudo!(root);
        let (out, kept) = signal_at_question(Signal::SIGINT, "y\n");

        assert_exit(&out, 3);
        let stderr = String::from_utf8_lossy(&out.stderr);
        // the terminal echoes the typed answer whenever it reads it: before the last line, after
        // it, or between its text and its newline.
        let without_echo = stderr.replacen("y\n", "", 1);
        assert!(without_echo.contains("\nnothing was erased\n"), "{stderr}");
        assert!(kept);
    }

    #[test]
    fn a_terminal_on_stdin_alone_is_not_enough() {
        crate::common::require_sudo!();
        let dir = tempfile::tempdir().unwrap();
        let file = write_file(dir.path(), "a.txt");
        let terminal = Terminal::new();
        let mut command = command();
        command.arg(path_str(&file));
        terminal.attach_stdin(&mut command);
        let out = command
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .unwrap();
        drop(terminal);

        assert_exit(&out, 2);
        assert_eq!(String::from_utf8_lossy(&out.stderr), NO_TERMINAL);
        assert!(file.exists());
    }
}
