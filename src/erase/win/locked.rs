//! windows erase of a file that another process holds open: list the holders, optionally close them,
//! and try again.

use std::io;
use std::path::Path;

use crate::erase::interrupt::check_interrupted;
use crate::erase::{Options, context};
use crate::platform::windows;
use crate::prompt;

use super::file::{ReadOnly, erase_open, is_locked, open_for_overwrite};

fn lock_error(
    err: io::Error,
    listing: &io::Result<Vec<windows::Holder>>,
    retried: bool,
) -> io::Error {
    let message = match listing {
        Ok(list) if list.is_empty() => format!(
            "{err}; the file is in use, but no process is listed (a service, driver or antivirus may hold it)"
        ),
        Ok(_) if retried => format!("{err}; still locked after closing holders"),
        Ok(_) => format!("{err}; use --kill-holders to erase it anyway"),
        Err(list_err) => format!("{err}; could not list lock holders: {list_err}"),
    };
    context(err, message)
}

/// handles a file that another process holds open. restart manager rechecks the file's holders
/// and closes confirmed process identities in a separate session.
pub(super) fn erase_locked(
    path: &Path,
    opts: &Options,
    err: io::Error,
    keep: &mut ReadOnly,
) -> io::Result<()> {
    let (listing, session) = match windows::holder_session(path) {
        Ok((holders, session)) => (Ok(holders), Some(session)),
        Err(list_err) => (Err(list_err), None),
    };
    erase_locked_with(
        path,
        opts,
        err,
        listing,
        |shown| match &session {
            Some(session) => session.shut_down(shown),
            None => Err(io::Error::other("no lock holder session")),
        },
        keep,
    )
}

/// `close_holders` gets the holders that were shown to the user and closes exactly those.
pub(super) fn erase_locked_with(
    path: &Path,
    opts: &Options,
    err: io::Error,
    listing: io::Result<Vec<windows::Holder>>,
    close_holders: impl FnOnce(&[windows::Holder]) -> io::Result<()>,
    keep: &mut ReadOnly,
) -> io::Result<()> {
    // a process can have the file open without causing an access denial.
    if !is_locked(&err) {
        return Err(err);
    }
    let holders = listing.as_deref().unwrap_or_default();
    for holder in holders {
        crate::ui::failure!(
            "{}: locked by {} (pid {})",
            crate::ui::shown(path),
            crate::ui::shown_str(&holder.name),
            holder.pid
        );
    }

    if opts.kill_holders && !holders.is_empty() {
        if !prompt::confirmed_action(
            || {
                if opts.force {
                    Ok(true)
                } else {
                    prompt::ask_interruptible(
                        "close these processes to unlock the file? unsaved data in them is lost",
                    )
                }
            },
            check_interrupted,
            || {
                keep.check_before_close(path)?;
                check_interrupted()?;
                crate::ui::message!(
                    warning,
                    "warning: closing {} process(es) may lose unsaved data and stop services",
                    holders.len()
                );
                close_holders(holders)
            },
        )? {
            // -f always closes, so only a declined question gets here. it stops the run like an
            // interrupt: the file is kept and nothing after it is touched.
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "not confirmed: the file is still locked and is kept",
            ));
        }

        match open_for_overwrite(path) {
            Ok(file) => return erase_open(path, file, opts, keep),
            Err(retry_err) if !is_locked(&retry_err) => return Err(retry_err),
            Err(retry_err) => {
                // the forced shutdown can leave holders or let new ones open the file: list them again.
                let remaining = windows::holders(path);
                for holder in remaining.as_deref().unwrap_or_default() {
                    crate::ui::failure!(
                        "{}: still locked by {} (pid {})",
                        crate::ui::shown(path),
                        crate::ui::shown_str(&holder.name),
                        holder.pid
                    );
                }
                return Err(lock_error(retry_err, &remaining, true));
            }
        }
    }

    Err(lock_error(err, &listing, false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Code;

    #[test]
    fn a_lock_retains_the_original_code_with_or_without_a_listing() {
        for listing in [
            Ok(Vec::new()),
            Ok(vec![super::super::tests::holder()]),
            Err(io::Error::from_raw_os_error(5)),
        ] {
            for code in [32, 33] {
                for retried in [false, true] {
                    let err = lock_error(io::Error::from_raw_os_error(code), &listing, retried);
                    assert_eq!(Code::of_io(&err, Code::Io), Code::Locked);
                    assert_eq!(crate::erase::cause(&err).0.raw_os_error(), Some(code));
                }
            }
        }
    }
}
