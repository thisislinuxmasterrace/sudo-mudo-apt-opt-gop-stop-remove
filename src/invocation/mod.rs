//! cooperative invocation guard against accidental use; not an authentication boundary.

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;
#[cfg(any(windows, test))]
mod windows_advice;
#[cfg(windows)]
pub(crate) mod windows_sudo;

#[cfg(unix)]
pub(crate) use unix::{run_as_sudo_user, sudo_home, sudo_uid};
#[cfg(windows)]
pub(crate) use windows::invoking_home;

use crate::document::Refusal;

pub(crate) fn check() -> Result<(), Refusal> {
    #[cfg(unix)]
    let result =
        unix::check().map_err(|reason| Refusal::new(crate::document::Code::NotSudo, reason));
    #[cfg(windows)]
    let result = windows::check();
    // an elevated console plus native sudo is the only supported path on windows, whatever the cause.
    #[cfg(unix)]
    let lead = "run with sudo";
    #[cfg(windows)]
    let lead = "run with sudo from an elevated console";
    result.map_err(|refusal| Refusal::new(refusal.code, format!("{lead}: {}", refusal.text)))
}
