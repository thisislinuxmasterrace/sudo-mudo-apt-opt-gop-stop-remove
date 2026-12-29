//! questions on stderr, answered on stdin. a question is asked only when both are terminals: an answer
//! never comes from a pipe, and a question never goes where nobody sees it. the interrupt flag is
//! checked after every read, so a signal that arrived before the answer was taken wins over it.

use std::io::{self, IsTerminal};

/// what one question got back.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Reply {
    /// a typed line without its line ending.
    Line(String),
    /// end of input or a read error, which is reported here.
    NoAnswer,
    /// ctrl+c, sigterm or sighup (on windows ctrl+c, ctrl+break or closing the console) before the
    /// answer was taken. the interrupt handlers are installed before the question.
    Interrupted,
}

/// true when a question can be asked: stdin and stderr are both terminals.
pub(crate) fn can_ask() -> bool {
    io::stdin().is_terminal() && io::stderr().is_terminal()
}

/// only "y" or "yes", in any case, means yes.
pub(crate) fn is_yes(answer: &str) -> bool {
    matches!(answer.to_ascii_lowercase().as_str(), "y" | "yes")
}

/// prints `prompt` on stderr and reads one line. the cursor stays after the prompt until the answer,
/// so end of input and an interrupt move it to a new line first.
pub(crate) fn read_line(prompt: &str) -> Reply {
    match read_exact_line(prompt) {
        Reply::Line(answer) => Reply::Line(answer.trim().to_owned()),
        other => other,
    }
}

/// device confirmation compares the entire path, including any surrounding spaces.
pub(crate) fn read_exact_line(prompt: &str) -> Reply {
    if crate::erase::interrupted() {
        return Reply::Interrupted;
    }
    // the run checks this before it starts; here it only makes sure nothing reads a pipe.
    if !can_ask() {
        return Reply::NoAnswer;
    }
    // no live line is drawn while a question is open, such as a windows question in the middle of
    // an erase.
    let _paused = crate::progress::pause();
    crate::ui::prompt(prompt);
    let result = read_answer();
    if crate::erase::interrupted() {
        crate::ui::message!();
        return Reply::Interrupted;
    }
    match result {
        Ok(Some(mut answer)) => {
            if answer.ends_with('\n') {
                answer.pop();
                if answer.ends_with('\r') {
                    answer.pop();
                }
            }
            Reply::Line(answer)
        }
        Ok(None) => {
            crate::ui::message!();
            Reply::NoAnswer
        }
        Err(err) => {
            crate::ui::message!();
            let text = format!(
                "could not read the answer: {}",
                crate::ui::error_reason(&err)
            );
            crate::ui::failure!("{text}");
            crate::document::error(crate::document::Code::Io, None, text);
            Reply::NoAnswer
        }
    }
}

/// reads up to a newline, none at end of input. it reads only once stdin has input and checks the
/// interrupt flag between short waits: a signal that lands just before a blocking read, or on
/// another thread, would not end that read, and the question would stay open after ctrl+c.
#[cfg(unix)]
fn read_answer() -> io::Result<Option<String>> {
    use std::os::fd::AsFd;

    use nix::errno::Errno;
    use nix::poll::{PollFd, PollFlags, PollTimeout, poll};

    let stdin = io::stdin();
    let mut line = Vec::new();
    let mut chunk = [0; 256];
    loop {
        crate::erase::check_interrupted()?;
        let mut ready = [PollFd::new(stdin.as_fd(), PollFlags::POLLIN)];
        match poll(&mut ready, PollTimeout::from(50u8)) {
            Ok(0) | Err(Errno::EINTR) => continue,
            Ok(_) => {}
            Err(err) => return Err(err.into()),
        }
        // input, end of input or a hangup: the read below returns without blocking.
        match nix::unistd::read(&stdin, &mut chunk) {
            Ok(0) if line.is_empty() => return Ok(None),
            Ok(0) => break,
            Ok(read) => {
                line.extend_from_slice(&chunk[..read]);
                if line.ends_with(b"\n") {
                    break;
                }
            }
            Err(Errno::EINTR) => crate::erase::check_interrupted()?,
            Err(err) => return Err(err.into()),
        }
    }
    String::from_utf8(line)
        .map(Some)
        .map_err(|_| io::Error::other("the answer is not valid utf-8"))
}

/// a blocked console read survives ctrl+c, so a worker reads and this thread watches the interrupt
/// flag. the worker only reads; the run ends before another question could start.
#[cfg(windows)]
fn read_answer() -> io::Result<Option<String>> {
    use std::sync::mpsc;

    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let mut answer = String::new();
        let result = io::stdin().read_line(&mut answer).map(|n| (n, answer));
        let _ = sender.send(result);
    });
    match wait_for_answer(&receiver, crate::erase::check_interrupted)?? {
        (0, _) => Ok(None),
        (_, answer) => Ok(Some(answer)),
    }
}

/// asks during a windows erase. a declined or unanswered question is no; an interrupt is an error.
#[cfg(windows)]
pub(crate) fn ask_interruptible(question: &str) -> io::Result<bool> {
    crate::erase::check_interrupted()?;
    match read_line(&format!("{question} [y/N] ")) {
        Reply::Line(answer) => Ok(is_yes(&answer)),
        Reply::NoAnswer => Ok(false),
        Reply::Interrupted => crate::erase::check_interrupted().map(|()| false),
    }
}

#[cfg(any(windows, test))]
fn wait_for_answer<T>(
    receiver: &std::sync::mpsc::Receiver<T>,
    check_interrupt: impl Fn() -> io::Result<()>,
) -> io::Result<T> {
    use std::sync::mpsc::RecvTimeoutError;
    use std::time::Duration;

    loop {
        check_interrupt()?;
        match receiver.recv_timeout(Duration::from_millis(50)) {
            Ok(answer) => {
                check_interrupt()?;
                return Ok(answer);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                return Err(io::Error::other("could not read the answer"));
            }
        }
    }
}

/// a signal can arrive while an answer is read; check it before a confirmed action has side effects.
#[cfg(any(windows, test))]
pub(crate) fn confirmed_action(
    confirm: impl FnOnce() -> io::Result<bool>,
    check_interrupt: impl FnOnce() -> io::Result<()>,
    action: impl FnOnce() -> io::Result<()>,
) -> io::Result<bool> {
    let confirmed = confirm()?;
    check_interrupt()?;
    if confirmed {
        action()?;
    }
    Ok(confirmed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn only_y_and_yes_mean_yes() {
        for answer in ["y", "Y", "yes", "YeS"] {
            assert!(is_yes(answer), "{answer}");
        }
        for answer in ["", "n", "no", "ye", "yess", "y es", "да"] {
            assert!(!is_yes(answer), "{answer}");
        }
    }

    #[test]
    fn interruption_during_confirmation_prevents_action() {
        let interrupted = Cell::new(false);
        let acted = Cell::new(false);
        let result = confirmed_action(
            || {
                interrupted.set(true);
                Ok(true)
            },
            || {
                if interrupted.get() {
                    Err(io::Error::new(io::ErrorKind::Interrupted, "interrupted"))
                } else {
                    Ok(())
                }
            },
            || {
                acted.set(true);
                Ok(())
            },
        );
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Interrupted);
        assert!(!acted.get());
    }

    #[test]
    fn action_requires_confirmation() {
        for confirmed in [false, true] {
            let acted = Cell::new(false);
            let result = confirmed_action(
                || Ok(confirmed),
                || Ok(()),
                || {
                    acted.set(true);
                    Ok(())
                },
            );
            assert_eq!(result.unwrap(), confirmed);
            assert_eq!(acted.get(), confirmed);
        }
    }

    #[test]
    fn blocked_answer_is_interrupted_without_waiting_for_sender() {
        let (sender, receiver) = std::sync::mpsc::channel::<bool>();
        let checks = Cell::new(0);
        let result = wait_for_answer(&receiver, || {
            checks.set(checks.get() + 1);
            if checks.get() > 1 {
                Err(io::Error::new(io::ErrorKind::Interrupted, "interrupted"))
            } else {
                Ok(())
            }
        });
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Interrupted);
        assert!(sender.send(true).is_ok());
    }

    #[test]
    fn interrupt_after_answer_prevents_action() {
        let (sender, receiver) = std::sync::mpsc::channel();
        sender.send(true).unwrap();
        let checks = Cell::new(0);
        let result = wait_for_answer(&receiver, || {
            checks.set(checks.get() + 1);
            if checks.get() > 1 {
                Err(io::Error::new(io::ErrorKind::Interrupted, "interrupted"))
            } else {
                Ok(())
            }
        });
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Interrupted);
    }
}
