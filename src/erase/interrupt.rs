//! ctrl+c, sigterm and sighup at the question and during an erase: the flag the questions and the write
//! loops check, and the guard that routes the signals to it from the question to the end of the erase.

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(windows)]
use crate::platform::windows;
#[cfg(unix)]
use nix::sys::signal::{SaFlags, SigAction, SigHandler, SigSet, Signal, sigaction};

/// set by the interrupt handlers on the first ctrl+c, sigterm or sighup while the guard lives.
static INTERRUPTED: AtomicBool = AtomicBool::new(false);

/// records an interrupt and returns true when one was already recorded. it runs inside signal and
/// console handlers, so it only does an atomic swap.
pub(crate) fn raise_interrupt() -> bool {
    record_interrupt(&INTERRUPTED)
}

/// sets `flag` and returns true when it was already set, which makes the caller's signal the second one.
fn record_interrupt(flag: &AtomicBool) -> bool {
    flag.swap(true, Ordering::SeqCst)
}

pub(crate) fn interrupted() -> bool {
    INTERRUPTED.load(Ordering::SeqCst)
}

/// returned by the write loops once an interrupt was recorded. it is passed up unchanged, so the
/// walk stops and the partly written file keeps its name. the first loop that sees it takes the
/// progress line away and says that the run is stopping.
pub(crate) fn check_interrupted() -> io::Result<()> {
    if interrupted() {
        crate::progress::stopping();
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "interrupted by signal",
        ));
    }
    Ok(())
}

/// routes ctrl+c, sigterm and sighup to the interrupt flag until the guard is dropped. it is installed
/// before the first question, so a signal there ends the run with nothing erased instead of killing
/// it. the walk of the preview comes earlier and keeps the default action. the handler does not ask
/// for restarted calls, so a blocked read of the answer returns. sighup is what a closing terminal sends.
#[cfg(unix)]
pub struct InterruptGuard {
    previous: Vec<(Signal, SigAction)>,
}

#[cfg(unix)]
impl InterruptGuard {
    pub fn install() -> io::Result<Self> {
        let action = SigAction::new(
            SigHandler::Handler(on_unix_interrupt),
            SaFlags::empty(),
            SigSet::empty(),
        );
        let mut guard = Self {
            previous: Vec::new(),
        };
        for signal in [Signal::SIGINT, Signal::SIGTERM, Signal::SIGHUP] {
            // a signal the process was started with ignored stays ignored.
            if fault_io!("sigaction_query", ignores(signal))? {
                continue;
            }
            // safety: on_unix_interrupt only does atomic operations, write(2) and _exit, all allowed in
            // a signal handler.
            let old = unsafe { sigaction(signal, &action) }.map_err(io::Error::from)?;
            guard.previous.push((signal, old));
        }
        Ok(guard)
    }
}

/// true when `signal` is currently ignored. a null action only reads the disposition, so nothing changes.
#[cfg(unix)]
pub(crate) fn ignores(signal: Signal) -> io::Result<bool> {
    let mut current = std::mem::MaybeUninit::<libc::sigaction>::uninit();
    // safety: with a null new action, sigaction only writes the current action into `current`.
    let ret = unsafe {
        libc::sigaction(
            signal as libc::c_int,
            std::ptr::null(),
            current.as_mut_ptr(),
        )
    };
    if ret != 0 {
        return Err(io::Error::last_os_error());
    }
    // safety: sigaction returned 0, so it has written the whole struct.
    let current = unsafe { current.assume_init() };
    Ok(current.sa_sigaction == libc::SIG_IGN)
}

#[cfg(unix)]
impl Drop for InterruptGuard {
    fn drop(&mut self) {
        for (signal, action) in &self.previous {
            // safety: the action was returned by sigaction for this signal, so restoring it is valid.
            let _ = unsafe { sigaction(*signal, action) };
        }
    }
}

#[cfg(unix)]
extern "C" fn on_unix_interrupt(_signal: libc::c_int) {
    if raise_interrupt() {
        crate::progress::write_quit_line();
        // safety: _exit is async-signal-safe and does not return.
        unsafe { libc::_exit(crate::EXIT_SECOND_SIGNAL.into()) }
    }
}

/// console ctrl+c, ctrl+break and closing the console set the interrupt flag while the guard lives.
#[cfg(windows)]
pub struct InterruptGuard;

#[cfg(windows)]
impl InterruptGuard {
    pub fn install() -> io::Result<Self> {
        windows::set_interrupt_handler(true)?;
        Ok(Self)
    }
}

#[cfg(windows)]
impl Drop for InterruptGuard {
    fn drop(&mut self) {
        let _ = windows::set_interrupt_handler(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verification_preserves_an_interruption_error() {
        const CHILD: &str = "MUDO_TEST_VERIFY_INTERRUPTION_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "erase::interrupt::tests::verification_preserves_an_interruption_error",
                ])
                .env(CHILD, "1")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(output.status.success(), "{stdout}{stderr}");
            assert!(stdout.contains("1 passed; 0 failed"), "{stdout}{stderr}");
            return;
        }

        assert!(!raise_interrupt());
        let mut file = tempfile::tempfile().unwrap();
        let error =
            crate::verify::check(&mut file, &crate::verify::Expected::random(), 1).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Interrupted);
        assert_eq!(error.to_string(), "interrupted by signal");
    }

    #[cfg(unix)]
    #[test]
    fn guard_honors_an_ignored_signal_and_restores_an_active_disposition() {
        use nix::sys::signal::raise;
        use std::io::Write;
        use std::os::unix::process::ExitStatusExt;

        const CHILD: &str = "MUDO_TEST_INTERRUPT_DISPOSITIONS_CHILD";
        const RESTORED: &str = "interrupt guard dropped";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "erase::interrupt::tests::guard_honors_an_ignored_signal_and_restores_an_active_disposition",
                    "--nocapture",
                ])
                .env(CHILD, "1")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(stdout.contains(RESTORED), "{stdout}{stderr}");
            assert_eq!(
                output.status.signal(),
                Some(libc::SIGINT),
                "{stdout}{stderr}"
            );
            return;
        }

        let ignore = SigAction::new(SigHandler::SigIgn, SaFlags::empty(), SigSet::empty());
        let default = SigAction::new(SigHandler::SigDfl, SaFlags::empty(), SigSet::empty());
        // safety: this child owns its signal dispositions, and both actions use valid special handlers.
        unsafe {
            sigaction(Signal::SIGTERM, &ignore).unwrap();
            sigaction(Signal::SIGINT, &default).unwrap();
            sigaction(Signal::SIGHUP, &default).unwrap();
        }
        let guard = InterruptGuard::install().unwrap();
        raise(Signal::SIGTERM).unwrap();
        assert!(!interrupted());
        raise(Signal::SIGHUP).unwrap();
        assert!(interrupted());
        drop(guard);
        println!("{RESTORED}");
        std::io::stdout().flush().unwrap();
        raise(Signal::SIGINT).unwrap();
        panic!("sigint should have terminated the child");
    }

    #[cfg(unix)]
    #[test]
    fn second_signal_under_the_guard_exits_with_130() {
        use nix::sys::signal::raise;

        const CHILD: &str = "MUDO_TEST_SECOND_SIGNAL_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "erase::interrupt::tests::second_signal_under_the_guard_exits_with_130",
                ])
                .env(CHILD, "1")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert_eq!(output.status.code(), Some(130), "{stdout}{stderr}");
            // the static line is the last thing the handler writes before it exits.
            assert!(
                stderr.ends_with(crate::progress::quit_line()),
                "{stdout}{stderr}"
            );
            return;
        }

        // a shell starts background jobs with sigint ignored, and the guard would keep it ignored.
        let default = SigAction::new(SigHandler::SigDfl, SaFlags::empty(), SigSet::empty());
        // safety: this child owns its signal dispositions, and the action uses a valid special handler.
        unsafe {
            sigaction(Signal::SIGINT, &default).unwrap();
            sigaction(Signal::SIGTERM, &default).unwrap();
        }
        let _guard = InterruptGuard::install().unwrap();
        raise(Signal::SIGINT).unwrap();
        assert!(interrupted());
        raise(Signal::SIGTERM).unwrap();
        panic!("the second signal should have ended the child");
    }

    #[test]
    fn second_signal_is_the_call_that_finds_the_flag_set() {
        let flag = AtomicBool::new(false);

        assert!(!record_interrupt(&flag));
        assert!(record_interrupt(&flag));
    }
}
