//! the process groups of the tools running right now. a tool leads a group of its own, so the
//! terminal's ctrl+c reaches only this process, which before the question keeps the default action
//! and ends at once. a handler for ctrl+c, sigterm and sighup first stops every listed group, then
//! lets the signal end the process as before; the erase's own handlers replace it from the question
//! on, and the process then lives to stop its tools itself.

use std::sync::Once;
use std::sync::atomic::{AtomicI32, Ordering};

use nix::sys::signal::{SaFlags, SigAction, SigHandler, SigSet, Signal, sigaction};

const SIGNALS: [Signal; 3] = [Signal::SIGINT, Signal::SIGTERM, Signal::SIGHUP];

/// more tools than this at once stay unlisted: a signal then leaves their children running.
const SLOTS: usize = 16;

/// the group ids of the running tools; zero is a free slot.
static GROUPS: [AtomicI32; SLOTS] = [const { AtomicI32::new(0) }; SLOTS];

static INSTALL: Once = Once::new();

/// a listed group. it must be dropped before its tool is reaped: until then the tool's pid, and so
/// the group id, cannot be reused, and the handler never signals a group that is not the tool's.
pub(super) struct Listed(Option<&'static AtomicI32>);

impl Drop for Listed {
    fn drop(&mut self) {
        if let Some(slot) = self.0 {
            slot.store(0, Ordering::SeqCst);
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
        // safety: on_signal only does atomic loads, kill(2) and raise(3), all allowed in a signal
        // handler.
        let _ = unsafe { sigaction(signal, &action) };
    }
}

extern "C" fn on_signal(signal: libc::c_int) {
    for slot in &GROUPS {
        let group = slot.load(Ordering::SeqCst);
        if group > 0 {
            // safety: kill is async-signal-safe; a negative pid names the process group.
            unsafe { libc::kill(-group, libc::SIGKILL) };
        }
    }
    // safety: raise is async-signal-safe. the action is back to the default and the signal is
    // blocked while this handler runs, so it ends the process right after the handler returns.
    unsafe { libc::raise(signal) };
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
