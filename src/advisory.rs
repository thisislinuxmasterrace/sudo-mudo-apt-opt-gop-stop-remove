//! bounded read-only tool output. unavailable or incomplete output supplies no advisory fact.

use std::io::Read;
use std::process::{Child, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

#[cfg(unix)]
mod group;
#[cfg(target_os = "linux")]
mod tool;

#[cfg(target_os = "linux")]
pub(crate) use tool::system_tool;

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

/// the status and output of a bounded tool run, or why there is none: a timeout and an output
/// over the cap are told apart from the other failures.
#[cfg(unix)]
pub(crate) fn checked_output(command: &mut Command) -> Result<(ExitStatus, Vec<u8>), Failure> {
    output_with_timeout(command, Duration::from_secs(2))
}

pub(crate) fn output_with_timeout(
    command: &mut Command,
    timeout: Duration,
) -> Result<(ExitStatus, Vec<u8>), Failure> {
    let mut output = Vec::new();
    let status = stream(command, Instant::now() + timeout, OUTPUT_LIMIT, |bytes| {
        output.extend_from_slice(bytes);
        true
    })?;
    Ok((status, output))
}

/// what the reader of a streamed tool sends.
enum Piece {
    Bytes(Vec<u8>),
    End,
    Failed,
}

/// how much the reader takes from the pipe at once.
const PIECE: usize = 64 * 1024;

/// runs a read-only tool and hands its output to `sink` as it arrives, so a long listing never has
/// to fit in memory. the tool is stopped when `deadline` passes (a timeout), when more than `limit`
/// bytes arrive or `sink` returns false (too large), and always reaped before this returns.
pub(crate) fn stream(
    command: &mut Command,
    deadline: Instant,
    limit: u64,
    sink: impl FnMut(&[u8]) -> bool,
) -> Result<ExitStatus, Failure> {
    remaining(deadline)?;
    let (mut child, listed) = spawn(command)?;
    // a descendant can keep the pipe open after the tool exits. both must finish in time.
    let result = child
        .stdout
        .take()
        .ok_or(Failure::Unavailable)
        .and_then(|stdout| read_stream(stdout, deadline, limit, sink))
        .and_then(|()| wait_until(&mut child, deadline));
    let status = reap(child, listed);
    result?;
    remaining(deadline)?;
    status
}

fn remaining(deadline: Instant) -> Result<Duration, Failure> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err(Failure::Timeout);
    }
    Ok(left)
}

fn read_stream(
    stdout: ChildStdout,
    deadline: Instant,
    limit: u64,
    mut sink: impl FnMut(&[u8]) -> bool,
) -> Result<(), Failure> {
    // a small bounded queue: the reader waits for the sink instead of buffering the whole output.
    let (sender, receiver) = mpsc::sync_channel(4);
    let reader = move || {
        let mut stdout = stdout.take(limit.saturating_add(1));
        loop {
            let mut buffer = vec![0; PIECE];
            let piece = match stdout.read(&mut buffer) {
                Ok(0) => Piece::End,
                Ok(read) => {
                    buffer.truncate(read);
                    Piece::Bytes(buffer)
                }
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => Piece::Failed,
            };
            let last = !matches!(piece, Piece::Bytes(_));
            // a closed receiver means the run already ended; the reader just stops.
            if sender.send(piece).is_err() || last {
                break;
            }
        }
    };
    std::thread::Builder::new()
        .spawn(reader)
        .map_err(|_| Failure::Unavailable)?;
    let mut total: u64 = 0;
    loop {
        // recv_timeout can still return a queued piece when the deadline has passed.
        let piece = receiver.recv_timeout(remaining(deadline)?);
        remaining(deadline)?;
        match piece {
            Ok(Piece::Bytes(bytes)) => {
                total = total.saturating_add(bytes.len() as u64);
                if total > limit || !sink(&bytes) {
                    return Err(Failure::TooLarge);
                }
            }
            Ok(Piece::End) => return Ok(()),
            Ok(Piece::Failed) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(Failure::Unavailable);
            }
            Err(mpsc::RecvTimeoutError::Timeout) => return Err(Failure::Timeout),
        }
    }
}

/// starts a read-only tool. on unix it leads a process group of its own, listed while it runs, so
/// whatever it starts is stopped with it: at its limit, and when a signal ends the run before the
/// question.
fn spawn(command: &mut Command) -> Result<(Child, Listed), Failure> {
    #[cfg(unix)]
    {
        if !group::can_wait() {
            return Err(Failure::Unavailable);
        }
        std::os::unix::process::CommandExt::process_group(command, 0);
    }
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| Failure::Unavailable)?;
    #[cfg(unix)]
    let listed = group::list(child.id());
    #[cfg(not(unix))]
    let listed = Listed;
    Ok((child, listed))
}

#[cfg(unix)]
use group::Listed;

/// windows starts no group: a console ctrl+c reaches every process attached to the console.
#[cfg(not(unix))]
struct Listed;

/// stops the tool and the processes it started, which may still hold its output pipe open, then
/// reaps it. the group is stopped and forgotten before the tool is reaped: until then its pid, and
/// so the group id, cannot be reused.
fn reap(mut child: Child, listed: Listed) -> Result<ExitStatus, Failure> {
    #[cfg(unix)]
    {
        use nix::sys::signal::{Signal, killpg};
        use nix::unistd::Pid;

        // if the child has already been reaped we no longer own either numeric id.
        if group::exited(child.id()) == Err(nix::errno::Errno::ECHILD) {
            return Err(Failure::Unavailable);
        }
        if let Ok(pid) = i32::try_from(child.id())
            && pid > 1
        {
            let _ = killpg(Pid::from_raw(pid), Signal::SIGKILL);
        }
    }
    let _ = child.kill();
    #[cfg(unix)]
    drop(listed);
    #[cfg(not(unix))]
    let Listed = listed;
    child.wait().map_err(|_| Failure::Unavailable)
}

/// on unix leave the status for reap so the group id stays reserved during cleanup.
fn wait_until(child: &mut Child, deadline: Instant) -> Result<(), Failure> {
    loop {
        let left = remaining(deadline)?;
        #[cfg(unix)]
        let exited = group::exited(child.id()).map_err(|_| Failure::Unavailable)?;
        #[cfg(not(unix))]
        let exited = child
            .try_wait()
            .map_err(|_| Failure::Unavailable)?
            .is_some();
        if exited {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(5).min(left));
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn bounded_tool_output_distinguishes_success_failure_and_timeout() {
        let mut command = Command::new("sh");
        command.args(["-c", "printf fact"]);
        let (status, bytes) = checked_output(&mut command).unwrap();
        assert!(status.success());
        assert_eq!(bytes, b"fact");
        assert_eq!(
            checked_output(Command::new("sh").args(["-c", "exit 7"]))
                .unwrap()
                .0
                .code(),
            Some(7)
        );
        assert_eq!(
            checked_output(&mut Command::new("mudo-missing-advisory-tool")).unwrap_err(),
            Failure::Unavailable
        );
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

    #[test]
    fn a_stream_hands_over_every_byte_and_the_exit_status() {
        let mut seen = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(10);
        let status = stream(
            Command::new("sh").args(["-c", "head -c 200000 /dev/zero; exit 3"]),
            deadline,
            u64::MAX,
            |bytes| {
                seen.extend_from_slice(bytes);
                true
            },
        )
        .unwrap();
        assert_eq!(status.code(), Some(3));
        assert_eq!(seen.len(), 200_000);
        assert_eq!(
            stream(
                &mut Command::new("mudo-missing-advisory-tool"),
                deadline,
                u64::MAX,
                |_| true
            )
            .unwrap_err(),
            Failure::Unavailable
        );
    }

    #[test]
    fn a_stream_stops_at_its_deadline_its_byte_limit_or_when_the_sink_is_full() {
        let started = Instant::now();
        let soon = || Instant::now() + Duration::from_millis(100);
        assert_eq!(
            stream(Command::new("sleep").arg("5"), soon(), u64::MAX, |_| true).unwrap_err(),
            Failure::Timeout
        );
        // output that ended while something the tool started still runs is not a finished answer.
        assert_eq!(
            stream(
                Command::new("sh").args(["-c", "printf x; exec >&-; sleep 5"]),
                soon(),
                u64::MAX,
                |_| true
            )
            .unwrap_err(),
            Failure::Timeout
        );
        assert_eq!(
            stream(&mut Command::new("true"), Instant::now(), u64::MAX, |_| {
                true
            })
            .unwrap_err(),
            Failure::Timeout
        );
        let forever = || Instant::now() + Duration::from_secs(20);
        let endless = || {
            let mut command = Command::new("sh");
            command.args(["-c", "while :; do printf 'path\\0'; done"]);
            command
        };
        assert_eq!(
            stream(&mut endless(), forever(), 1 << 20, |_| true).unwrap_err(),
            Failure::TooLarge
        );
        let mut pieces = 0;
        assert_eq!(
            stream(&mut endless(), forever(), u64::MAX, |_| {
                pieces += 1;
                pieces < 3
            })
            .unwrap_err(),
            Failure::TooLarge
        );
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn a_slow_sink_cannot_accept_queued_bytes_or_end_after_the_deadline() {
        for script in ["printf x", "head -c 70000 /dev/zero"] {
            let deadline = Instant::now() + Duration::from_millis(500);
            let mut pieces = 0;
            let result = stream(
                Command::new("sh").args(["-c", script]),
                deadline,
                u64::MAX,
                |_| {
                    pieces += 1;
                    std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
                    true
                },
            );
            assert_eq!(pieces, 1, "{script}");
            assert_eq!(result, Err(Failure::Timeout), "{script}");
        }
    }

    #[test]
    fn a_finished_lookup_stops_descendants_that_closed_the_output_pipe() {
        let (status, printed) = checked_output(
            Command::new("sh").args(["-c", "sleep 30 >/dev/null & printf '%s' \"$!\""]),
        )
        .unwrap();
        assert!(status.success());
        assert_stops(String::from_utf8(printed).unwrap().parse().unwrap());
    }

    #[test]
    fn a_stream_that_runs_out_of_time_also_stops_what_the_tool_started() {
        let mut printed = Vec::new();
        assert_eq!(
            stream(
                Command::new("sh").args(["-c", "sleep 30 & printf '%s\\n' \"$!\"; wait"]),
                Instant::now() + Duration::from_millis(500),
                u64::MAX,
                |bytes| {
                    printed.extend_from_slice(bytes);
                    true
                }
            )
            .unwrap_err(),
            Failure::Timeout
        );
        let pid: i32 = String::from_utf8(printed).unwrap().trim().parse().unwrap();
        assert_stops(pid);
    }

    #[test]
    fn a_lookup_that_runs_out_of_time_also_stops_what_the_tool_started() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("pid");
        let script = format!("sleep 30 & printf '%s' \"$!\" > '{}'; wait", file.display());
        assert_eq!(
            output_with_timeout(
                Command::new("sh").args(["-c", &script]),
                Duration::from_millis(500)
            )
            .unwrap_err(),
            Failure::Timeout
        );
        assert_stops(std::fs::read_to_string(&file).unwrap().parse().unwrap());
    }

    #[test]
    fn a_signal_before_the_question_stops_what_the_tools_started() {
        use std::os::unix::process::ExitStatusExt;

        const CHILD: &str = "MUDO_TEST_ADVISORY_SIGNAL_PID_FILE";
        if let Some(file) = std::env::var_os(CHILD) {
            // a test runner may start this process with ctrl+c ignored, which would stay ignored.
            // safety: setting the default action of a signal is always valid.
            unsafe { libc::signal(libc::SIGINT, libc::SIG_DFL) };
            let _ = stream(
                Command::new("sh").args(["-c", "sleep 30 & printf '%s\\n' \"$!\"; wait"]),
                Instant::now() + Duration::from_secs(20),
                u64::MAX,
                |bytes| {
                    std::fs::write(&file, bytes.trim_ascii()).unwrap();
                    // safety: raise only sends the signal to this thread.
                    unsafe { libc::raise(libc::SIGINT) };
                    true
                },
            );
            unreachable!("ctrl+c did not end the process");
        }
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("pid");
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "advisory::tests::a_signal_before_the_question_stops_what_the_tools_started",
            ])
            .env(CHILD, &file)
            .output()
            .unwrap();
        assert_eq!(
            output.status.signal(),
            Some(libc::SIGINT),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert_stops(std::fs::read_to_string(&file).unwrap().parse().unwrap());
    }

    /// waits until the process `pid` is gone, for at most five seconds.
    fn assert_stops(pid: i32) {
        use nix::sys::signal::kill;
        use nix::unistd::Pid;

        let started = Instant::now();
        while kill(Pid::from_raw(pid), None).is_ok() {
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "the background sleep {pid} still runs"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
