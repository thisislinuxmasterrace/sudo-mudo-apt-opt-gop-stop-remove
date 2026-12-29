//! a signal can stop a device run during preparation, before a write, or after it began.

use std::path::Path;
use std::process::ExitCode;

use crate::EXIT_INCOMPLETE;
use crate::confirm::NotConfirmed;
use crate::document::{self, Code};
use crate::ui::{count, shown};

/// a signal during inspection or allocation takes precedence over that step's result.
pub(super) fn while_running<T>(
    interrupted: impl Fn() -> bool,
    step: impl FnOnce() -> T,
) -> Option<T> {
    if interrupted() {
        return None;
    }
    let result = step();
    (!interrupted()).then_some(result)
}

pub(super) enum Interruption {
    BeforeWrite,
    DuringWrite,
}

impl Interruption {
    pub(super) fn stop(self, completed: usize, path: &Path) -> ExitCode {
        let Some(text) = self.incomplete(completed, path) else {
            return NotConfirmed::Interrupted.stop();
        };
        crate::ui::failure!("{text}");
        document::error(Code::Interrupted, Some(path), text);
        document::interrupted();
        ExitCode::from(EXIT_INCOMPLETE)
    }

    fn incomplete(self, completed: usize, path: &Path) -> Option<String> {
        let state = match self {
            Self::BeforeWrite if completed == 0 => return None,
            Self::BeforeWrite => "and any later targets were skipped",
            Self::DuringWrite => "may be partly overwritten",
        };
        let previous = if completed == 0 {
            String::new()
        } else {
            format!("erased {}. ", count(completed as u64, "device", "devices"))
        };
        Some(format!("interrupted: {previous}{} {state}", shown(path)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn only_a_write_attempt_or_a_completed_device_makes_the_run_incomplete() {
        use Interruption::{BeforeWrite, DuringWrite};

        let name = Path::new("disk");
        assert_eq!(BeforeWrite.incomplete(0, name), None);
        assert_eq!(
            BeforeWrite.incomplete(1, name).as_deref(),
            Some("interrupted: erased 1 device. disk and any later targets were skipped")
        );
        assert_eq!(
            DuringWrite.incomplete(0, name).as_deref(),
            Some("interrupted: disk may be partly overwritten")
        );
        assert_eq!(
            DuringWrite.incomplete(2, name).as_deref(),
            Some("interrupted: erased 2 devices. disk may be partly overwritten")
        );
    }

    #[test]
    fn a_signal_during_the_recheck_or_allocation_stops_preparation() {
        for signal_at in [0, 1, 2] {
            let current = Cell::new(0);
            let interrupted = || current.get() == signal_at;
            let recheck = while_running(interrupted, || current.set(1));
            let allocation = recheck.and_then(|()| while_running(interrupted, || current.set(2)));
            assert!(allocation.is_none());
            assert_eq!(current.get(), signal_at);
        }
    }

    #[test]
    fn a_signal_during_a_failed_check_still_stops_preparation() {
        let signal = Cell::new(false);
        let result = while_running(
            || signal.get(),
            || {
                signal.set(true);
                Err::<(), _>("check interrupted")
            },
        );
        assert_eq!(result, None);
    }
}
