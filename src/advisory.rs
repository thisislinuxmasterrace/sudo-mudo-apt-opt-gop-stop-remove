//! bounded read-only tool output. unavailable or incomplete output supplies no advisory fact.

use std::io::Read;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, TryRecvError};
use std::time::{Duration, Instant};

const OUTPUT_LIMIT: u64 = 64 * 1024;

/// why a lookup supplied nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Failure {
    /// the tool is missing, failed to start, failed or printed something that could not be read.
    Unavailable,
    /// the tool did not finish within its time limit, so it was stopped.
    Timeout,
    /// the tool printed more than the cap, so its output was dropped as incomplete.
    TooLarge,
}

pub(crate) fn output(command: &mut Command) -> Option<(ExitStatus, Vec<u8>)> {
    checked_output(command).ok()
}

/// like `output`, and tells a timeout and an output over the cap from the other failures.
pub(crate) fn checked_output(command: &mut Command) -> Result<(ExitStatus, Vec<u8>), Failure> {
    output_with_timeout(command, Duration::from_secs(2))
}

pub(crate) fn output_with_timeout(
    command: &mut Command,
    timeout: Duration,
) -> Result<(ExitStatus, Vec<u8>), Failure> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| Failure::Unavailable)?;
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(Failure::Unavailable);
    };
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let result = stdout
            .take(OUTPUT_LIMIT + 1)
            .read_to_end(&mut bytes)
            .map(|_| bytes);
        let _ = sender.send(result);
    });
    let deadline = Instant::now() + timeout;
    let mut read = None;
    let mut exited = None;
    let result = loop {
        // the reader stops at the cap, and a tool that keeps writing then blocks on the full pipe:
        // the overflow is known at once, without waiting for the time limit.
        if read.is_none() {
            match receiver.try_recv() {
                Ok(Ok(bytes)) if bytes.len() as u64 > OUTPUT_LIMIT => break Err(Failure::TooLarge),
                Ok(Ok(bytes)) => read = Some(bytes),
                Ok(Err(_)) | Err(TryRecvError::Disconnected) => break Err(Failure::Unavailable),
                Err(TryRecvError::Empty) => {}
            }
        }
        if exited.is_none() {
            match child.try_wait() {
                Ok(status) => exited = status,
                Err(_) => break Err(Failure::Unavailable),
            }
        }
        if let Some(status) = exited
            && let Some(bytes) = read.take()
        {
            break Ok((status, bytes));
        }
        // a tool that exited while something it started still holds the pipe has not finished
        // either: its output may be incomplete.
        if Instant::now() >= deadline {
            break Err(Failure::Timeout);
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    // reap even on timeout or output overflow; never leave the tool running after this lookup.
    let _ = child.kill();
    let _ = child.wait();
    result
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn bounded_tool_output_distinguishes_success_failure_and_timeout() {
        let mut command = Command::new("sh");
        command.args(["-c", "printf fact"]);
        let (status, bytes) = output(&mut command).unwrap();
        assert!(status.success());
        assert_eq!(bytes, b"fact");
        assert_eq!(
            output(Command::new("sh").args(["-c", "exit 7"]))
                .unwrap()
                .0
                .code(),
            Some(7)
        );
        assert_eq!(
            checked_output(&mut Command::new("mudo-missing-advisory-tool")).unwrap_err(),
            Failure::Unavailable
        );
        assert!(output(&mut Command::new("mudo-missing-advisory-tool")).is_none());
    }

    #[test]
    fn a_tool_over_its_time_limit_is_a_timeout_not_a_missing_tool() {
        let started = Instant::now();
        assert_eq!(
            output_with_timeout(Command::new("sleep").arg("5"), Duration::from_millis(50))
                .unwrap_err(),
            Failure::Timeout
        );
        // an exited tool whose child still holds the pipe has not finished its output.
        assert_eq!(
            output_with_timeout(
                Command::new("sh").args(["-c", "sleep 1 & printf partial"]),
                Duration::from_millis(200)
            )
            .unwrap_err(),
            Failure::Timeout
        );
        assert!(started.elapsed() < Duration::from_secs(4));
    }

    #[test]
    fn output_over_the_cap_is_told_apart_from_an_unavailable_tool() {
        let mut command = Command::new("sh");
        command.args(["-c", "head -c 70000 /dev/zero"]);
        assert_eq!(checked_output(&mut command).unwrap_err(), Failure::TooLarge);
        assert!(output(&mut command).is_none());
        // a tool that keeps writing is stopped at the cap, before its time limit.
        let started = Instant::now();
        assert_eq!(
            output_with_timeout(
                Command::new("sh").args(["-c", "while :; do printf 'snapshot row\\n'; done"]),
                Duration::from_secs(20)
            )
            .unwrap_err(),
            Failure::TooLarge
        );
        assert!(started.elapsed() < Duration::from_secs(10));
    }
}
