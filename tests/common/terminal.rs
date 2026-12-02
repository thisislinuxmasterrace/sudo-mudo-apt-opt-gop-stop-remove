//! a pseudo-terminal for the questions. the binary gets the slave side as stdin and stderr, because a
//! question is asked only when both are terminals; the test reads what it prints from the master side
//! and types the answers there, each one only after its question has appeared.

use std::fs::File;
use std::io::{self, Read, Write};
use std::os::unix::process::CommandExt;
use std::process::{Command, Output, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use nix::fcntl::{FcntlArg, FdFlag, fcntl};
use nix::pty::openpty;
use nix::sys::termios::{OutputFlags, SetArg, tcgetattr, tcsetattr};

/// how a question ends: the card's question, its typed name or count for a large erase, the other
/// yes/no questions, and a device path.
const QUESTION_ENDS: [&str; 4] = ["[y/N/?] ", " to confirm [?]: ", "[y/N] ", " to erase it: "];
/// the reset after a colored question.
const RESET: &str = "\x1b[0m";
/// the longest quiet stretch: a large erase prints nothing until its result.
const SILENCE: Duration = Duration::from_secs(300);

/// what to do at a question.
pub enum Step<'a> {
    /// type this; end it with `\n` to send the line.
    Type(&'a str),
    /// end of input, as ctrl+d at the start of a line.
    Eof,
    /// type nothing and wait for the run to end by itself, as after a signal.
    Leave,
    /// run this, then take the next step at the same question.
    Run(Box<dyn FnOnce() + 'a>),
}

pub struct Terminal {
    master: File,
    slave: File,
}

impl Terminal {
    pub fn new() -> Self {
        let pty = openpty(None, None).unwrap();
        for fd in [&pty.master, &pty.slave] {
            fcntl(fd, FcntlArg::F_SETFD(FdFlag::FD_CLOEXEC)).unwrap();
        }
        // no output processing, so lines end in `\n` as they do in a pipe.
        let mut settings = tcgetattr(&pty.slave).unwrap();
        settings.output_flags.remove(OutputFlags::OPOST);
        tcsetattr(&pty.slave, SetArg::TCSANOW, &settings).unwrap();
        Self {
            master: File::from(pty.master),
            slave: File::from(pty.slave),
        }
    }

    /// gives `command` the terminal as stdin and stderr. it starts in a new session without a
    /// controlling terminal, so sudo has no terminal of its own to put in between (`use_pty`) and
    /// the binary reads this one directly, wherever the tests run.
    pub fn attach(&self, command: &mut Command) {
        self.attach_stdin(command);
        command.stderr(Stdio::from(self.slave.try_clone().unwrap()));
    }

    /// the master side for typing from a `Step::Run`, for a test that times its keys itself.
    pub fn keyboard(&self) -> File {
        self.master.try_clone().unwrap()
    }

    /// like `attach`, for stdin alone.
    pub fn attach_stdin(&self, command: &mut Command) {
        command.stdin(Stdio::from(self.slave.try_clone().unwrap()));
        // safety: the closure runs in the forked child before exec and only calls setsid, which is
        // async-signal-safe and touches no memory shared with the parent.
        unsafe {
            command.pre_exec(|| nix::unistd::setsid().map(drop).map_err(io::Error::from));
        }
    }

    /// takes `steps` at the questions, one each, until the child and every copy of the slave are
    /// gone, and gives everything the terminal showed, the echo of what was typed included. a
    /// question left over after the last step gets end of input, as from an empty pipe. the caller
    /// drops its command first, since the command holds copies of the slave.
    pub fn converse(self, steps: Vec<Step<'_>>) -> Vec<u8> {
        let Self { master, slave } = self;
        drop(slave);
        let mut keyboard = master.try_clone().unwrap();
        let (sender, receiver) = mpsc::channel();
        let reader = std::thread::spawn(move || read_until_closed(master, &sender));
        let mut steps = steps.into_iter();
        let mut text = Vec::new();
        // where the output after the last answer starts.
        let mut answered = 0;
        loop {
            match receiver.recv_timeout(SILENCE) {
                Ok(chunk) => text.extend_from_slice(&chunk),
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => {
                    panic!(
                        "the terminal stayed silent: {}",
                        String::from_utf8_lossy(&text)
                    )
                }
            }
            while at_question(&text[answered..]) {
                match steps.next() {
                    Some(Step::Run(action)) => action(),
                    Some(Step::Type(typed)) => {
                        keyboard.write_all(typed.as_bytes()).unwrap();
                        answered = text.len();
                    }
                    Some(Step::Eof) | None => {
                        keyboard.write_all(b"\x04").unwrap();
                        answered = text.len();
                    }
                    Some(Step::Leave) => answered = text.len(),
                }
            }
        }
        reader.join().unwrap();
        text
    }

    /// reads like `converse` for a run that asks nothing, and runs `action` once, as soon as the
    /// terminal has shown `marker`.
    pub fn watch(self, marker: &str, action: impl FnOnce()) -> Vec<u8> {
        let Self { master, slave } = self;
        drop(slave);
        let (sender, receiver) = mpsc::channel();
        let reader = std::thread::spawn(move || read_until_closed(master, &sender));
        let mut text = Vec::new();
        let mut action = Some(action);
        loop {
            match receiver.recv_timeout(SILENCE) {
                Ok(chunk) => text.extend_from_slice(&chunk),
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => {
                    panic!(
                        "the terminal stayed silent: {}",
                        String::from_utf8_lossy(&text)
                    )
                }
            }
            if action.is_some()
                && text
                    .windows(marker.len())
                    .any(|window| window == marker.as_bytes())
            {
                (action.take().unwrap())();
            }
        }
        reader.join().unwrap();
        text
    }
}

fn read_until_closed(mut master: File, sender: &mpsc::Sender<Vec<u8>>) {
    let mut chunk = [0; 4096];
    loop {
        match master.read(&mut chunk) {
            Ok(0) => return,
            Ok(read) => {
                if sender.send(chunk[..read].to_vec()).is_err() {
                    return;
                }
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            // linux reports eio when the last slave descriptor closes.
            Err(err) => {
                assert_eq!(err.raw_os_error(), Some(libc::EIO), "{err}");
                return;
            }
        }
    }
}

/// true when the output ends in a question that waits for an answer.
fn at_question(output: &[u8]) -> bool {
    let output = output.strip_suffix(RESET.as_bytes()).unwrap_or(output);
    QUESTION_ENDS
        .iter()
        .any(|end| output.ends_with(end.as_bytes()))
}

/// runs `command` with stdin and stderr on a new terminal and stdout on a pipe; `steps` answer its
/// questions. the terminal's text, echo included, is the `stderr` of the output.
pub fn run_on_terminal(command: Command, steps: Vec<Step<'_>>) -> Output {
    run_with(command, |terminal| terminal.converse(steps))
}

/// like `run_on_terminal` for a run that asks nothing: `action` runs once the terminal has shown
/// `marker`.
pub fn run_watching(command: Command, marker: &str, action: impl FnOnce()) -> Output {
    run_with(command, |terminal| terminal.watch(marker, action))
}

fn run_with(mut command: Command, read: impl FnOnce(Terminal) -> Vec<u8>) -> Output {
    let terminal = Terminal::new();
    terminal.attach(&mut command);
    let mut child = command.stdout(Stdio::piped()).spawn().unwrap();
    drop(command);
    let mut stdout = child.stdout.take().unwrap();
    let stdout = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout.read_to_end(&mut bytes).unwrap();
        bytes
    });
    let stderr = without_eof_echo(&read(terminal));
    let status = child.wait().unwrap();
    Output {
        status,
        stdout: stdout.join().unwrap(),
        stderr,
    }
}

/// drops the terminal's own echo of ctrl+d, which is not the program's output: linux echoes
/// nothing, macos `^D`, maybe followed by two backspaces.
fn without_eof_echo(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix(b"^D\x08\x08") {
            rest = after;
        } else if let Some(after) = rest.strip_prefix(b"^D") {
            rest = after;
        } else if let Some(after) = rest.strip_prefix(b"\x04") {
            rest = after;
        } else {
            out.push(rest[0]);
            rest = &rest[1..];
        }
    }
    out
}

/// like `run`, with stdin and stderr on a terminal and `answers` typed at the questions in turn.
/// TERM=dumb keeps the text plain, as in a pipe.
pub fn answer(args: &[&str], answers: &[&str]) -> Output {
    let mut command = super::command();
    command.args(args).env("TERM", "dumb");
    run_on_terminal(
        command,
        answers.iter().map(|text| Step::Type(text)).collect(),
    )
}

/// the binary through `sh`, which writes its own pid to `pid_file` and then execs the binary: the
/// pid to signal is the binary's, not sudo's.
pub fn command_with_pid(pid_file: &std::path::Path) -> Command {
    let mut command = Command::new("sudo");
    command
        .args([
            "-n",
            "sh",
            "-c",
            "printf '%s' \"$$\" > \"$0\" && exec \"$@\"",
        ])
        .arg(pid_file)
        .arg(super::BIN)
        .args(["apt", "opt", "gop", "stop", "remove"])
        .env("TERM", "dumb");
    command
}

/// the pid that `command_with_pid` wrote.
pub fn read_pid(pid_file: &std::path::Path) -> nix::unistd::Pid {
    let text = std::fs::read_to_string(pid_file).unwrap();
    nix::unistd::Pid::from_raw(text.trim().parse().unwrap())
}
