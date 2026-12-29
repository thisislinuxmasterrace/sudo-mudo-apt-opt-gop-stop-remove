//! the process groups of the tools running right now. a tool leads a group of its own, so the
//! terminal's ctrl+c reaches only this process, which before the question keeps the default action
//! and ends at once. a handler for ctrl+c, sigterm and sighup first stops every listed group, then
//! lets the signal end the process as before; the erase's own handlers replace it from the question
//! on, and the process then lives to stop its tools itself.

use std::sync::Once;
use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};

use nix::errno::Errno;
use nix::sys::signal::{SaFlags, SigAction, SigHandler, SigSet, Signal, sigaction};

const SIGNALS: [Signal; 3] = [Signal::SIGINT, Signal::SIGTERM, Signal::SIGHUP];

/// more tools than this at once stay unlisted: a signal then leaves their children running.
const SLOTS: usize = 16;

/// the group ids of the running tools; zero is a free slot.
static GROUPS: [AtomicI32; SLOTS] = [const { AtomicI32::new(0) }; SLOTS];

/// a handler on another thread can have read a group id just before its slot was cleared.
static HANDLERS: AtomicUsize = AtomicUsize::new(0);
static OWNER: AtomicI32 = AtomicI32::new(0);
static INSTALL: Once = Once::new();

/// mudo does not change sigchld. if inherited automatic reaping is on, a tool could lose its
/// pid before we even list it. skip the lookup in that case.
pub(super) fn can_wait() -> bool {
    let mut action = std::mem::MaybeUninit::<libc::sigaction>::uninit();
    // safety: a null new action only queries the disposition. action has room for the result.
    if unsafe { libc::sigaction(libc::SIGCHLD, std::ptr::null(), action.as_mut_ptr()) } != 0 {
        return false;
    }
    // safety: a successful query sets these fields. libc need not initialize the entire mask.
    let (handler, flags) =
        unsafe { ((*action.as_ptr()).sa_sigaction, (*action.as_ptr()).sa_flags) };
    handler == libc::SIG_DFL && flags & libc::SA_NOCLDWAIT == 0
}

/// observe an exit without releasing the pid. a later wait collects the actual exit status.
pub(super) fn exited(pid: u32) -> Result<bool, Errno> {
    let flags = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
    // safety: zero is a valid siginfo_t and leaves si_pid clear if waitid reports no change.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    // safety: info is writable and the call only queries the specified child.
    let result = unsafe { libc::waitid(libc::P_PID, pid as libc::id_t, &mut info, flags) };
    match Errno::result(result) {
        // safety: waitid wrote child status or left the initialized pid at zero.
        Ok(_) => Ok(unsafe { info.si_pid() } != 0),
        Err(Errno::EINTR) => Ok(false),
        Err(error) => Err(error),
    }
}

/// a listed group. it must be dropped before its tool is reaped: until then the tool's pid, and so
/// the group id, cannot be reused, and the handler never signals a group that is not the tool's.
pub(super) struct Listed(Option<&'static AtomicI32>);

impl Drop for Listed {
    fn drop(&mut self) {
        if let Some(slot) = self.0 {
            slot.store(0, Ordering::SeqCst);
            // with sequential consistency a handler either misses this id or finishes its kill
            // before this returns. the handler never waits for the interrupted thread.
            while HANDLERS.load(Ordering::SeqCst) != 0 {
                std::thread::yield_now();
            }
        }
    }
}

/// lists the group the tool `pid` leads. a signal between the spawn and this call still leaves the
/// tool's children running.
pub(super) fn list(pid: u32) -> Listed {
    INSTALL.call_once(install);
    let Ok(group) = i32::try_from(pid) else {
        return Listed(None);
    };
    Listed(GROUPS.iter().find(|slot| {
        slot.compare_exchange(0, group, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }))
}

fn install() {
    OWNER.store(nix::unistd::getpid().as_raw(), Ordering::SeqCst);
    // the handler resets itself, so the signal it raises again ends the process once it returns,
    // and the other two wait while it runs.
    let mut mask = SigSet::empty();
    for signal in SIGNALS {
        mask.add(signal);
    }
    let action = SigAction::new(SigHandler::Handler(on_signal), SaFlags::SA_RESETHAND, mask);
    for signal in SIGNALS {
        // a signal the process was started with ignored stays ignored, and a failed query or
        // install leaves the default action: the tools' children may then outlive the process.
        if crate::erase::ignores(signal).unwrap_or(true) {
            continue;
        }
        // safety: on_signal uses only atomics, getpid(2), kill(2) and raise(3).
        let _ = unsafe { sigaction(signal, &action) };
    }
}

extern "C" fn on_signal(signal: libc::c_int) {
    // a child between fork and exec has a stale copy of the parent's slots.
    // safety: getpid is async-signal-safe.
    if unsafe { libc::getpid() } == OWNER.load(Ordering::SeqCst) {
        HANDLERS.fetch_add(1, Ordering::SeqCst);
        for slot in &GROUPS {
            let group = slot.load(Ordering::SeqCst);
            if group > 1 {
                // safety: kill is async-signal-safe. a pid below -1 names the process group.
                unsafe { libc::kill(-group, libc::SIGKILL) };
            }
        }
        HANDLERS.fetch_sub(1, Ordering::SeqCst);
    }
    // safety: raise is async-signal-safe. the action is back to the default and the signal is
    // blocked while this handler runs, so it ends the process right after the handler returns.
    unsafe { libc::raise(signal) };
}

#[cfg(test)]
mod tests {
    use std::process::Command;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::advisory::{Failure, reap, spawn, wait_until};

    #[test]
    fn a_group_is_listed_once_and_forgotten_by_its_drop() {
        let taken = |group: i32| {
            GROUPS
                .iter()
                .filter(|slot| slot.load(Ordering::SeqCst) == group)
                .count()
        };
        // above linux's largest pid, so no running tool lists the same id.
        let listed = list(4_200_000);
        assert_eq!(taken(4_200_000), 1);
        drop(listed);
        assert_eq!(taken(4_200_000), 0);
        assert!(list(u32::MAX).0.is_none());
    }

    #[test]
    fn a_handler_that_read_the_group_delays_reaping_after_unlisting() {
        let (mut child, listed) = spawn(Command::new("sh").args(["-c", "exit 7"])).unwrap();
        let pid = child.id();
        let deadline = Instant::now() + Duration::from_secs(5);
        wait_until(&mut child, deadline).unwrap();
        let slot = listed.0.unwrap();
        assert_eq!(slot.load(Ordering::SeqCst), pid as i32);
        assert_eq!(exited(pid), Ok(true));

        // simulate a handler interrupted between loading the id and signalling the group.
        HANDLERS.fetch_add(1, Ordering::SeqCst);
        let cleanup = std::thread::spawn(move || reap(child, listed));
        while slot.load(Ordering::SeqCst) == pid as i32 && Instant::now() < deadline {
            std::thread::yield_now();
        }
        let unlisted = slot.load(Ordering::SeqCst) != pid as i32;
        let pending = exited(pid);
        HANDLERS.fetch_sub(1, Ordering::SeqCst);
        let status = cleanup.join().unwrap().unwrap();
        assert!(unlisted);
        assert_eq!(pending, Ok(true));
        assert_eq!(status.code(), Some(7));
        assert_eq!(exited(pid), Err(Errno::ECHILD));
    }

    #[test]
    fn automatic_reaping_prevents_a_lookup_from_starting() {
        const CHILD: &str = "MUDO_TEST_ADVISORY_AUTO_REAP";
        if std::env::var_os(CHILD).is_some() {
            let ignore = SigAction::new(SigHandler::SigIgn, SaFlags::empty(), SigSet::empty());
            // safety: the re-executed test owns its signal dispositions and installs no handler.
            unsafe { sigaction(Signal::SIGCHLD, &ignore) }.unwrap();
            assert!(matches!(
                spawn(&mut Command::new("true")),
                Err(Failure::Unavailable)
            ));
            return;
        }
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "advisory::group::tests::automatic_reaping_prevents_a_lookup_from_starting",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{stdout}{stderr}");
        assert!(stdout.contains("1 passed; 0 failed"), "{stdout}{stderr}");
    }
}
