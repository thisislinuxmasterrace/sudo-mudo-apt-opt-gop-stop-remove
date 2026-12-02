//! the line of a second signal, written from the signal handler right before the process exits
//! with 130. it takes no lock and allocates nothing.

use std::sync::atomic::Ordering;

use super::screen::ON_SCREEN;

const QUIT: &[u8] =
    b"quit at once: the file being written may stay partly overwritten under a hidden name in its directory\n";
/// spaces to blank a live line with, without allocating.
static BLANKS: [u8; 512] = [b' '; 512];

/// the second signal's line: the live line blanked, then the static text. it runs inside a signal
/// handler, so it does nothing but an atomic load and `write(2)`.
#[cfg(unix)]
pub(crate) fn write_quit_line() {
    let drawn = ON_SCREEN.load(Ordering::Relaxed).min(BLANKS.len());
    let write = |bytes: &[u8]| {
        // safety: write(2) is async-signal-safe; the buffer is valid for its length and stays
        // alive for the call. a failed or short write is ignored, as the process exits next.
        unsafe { libc::write(libc::STDERR_FILENO, bytes.as_ptr().cast(), bytes.len()) };
    };
    if drawn > 0 {
        write(b"\r");
        write(&BLANKS[..drawn]);
        write(b"\r");
    }
    write(QUIT);
}

/// the second console event's line, written with `WriteFile` on the stderr handle: the handler
/// runs while the main thread may hold the stderr lock of the standard library.
#[cfg(windows)]
pub(crate) fn write_quit_line() {
    use windows_sys::Win32::Storage::FileSystem::WriteFile;
    use windows_sys::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE};

    let drawn = ON_SCREEN.load(Ordering::Relaxed).min(BLANKS.len());
    // safety: GetStdHandle only reads the process table of standard handles; an invalid handle
    // makes WriteFile fail, which is ignored.
    let handle = unsafe { GetStdHandle(STD_ERROR_HANDLE) };
    let write = |bytes: &[u8]| {
        let mut written = 0;
        // safety: the buffer is valid for its length during the call, `written` is a valid output
        // pointer, and no overlapped structure is passed. the length fits a u32: it is at most the
        // size of a static buffer.
        unsafe {
            WriteFile(
                handle,
                bytes.as_ptr(),
                bytes.len() as u32,
                &mut written,
                std::ptr::null_mut(),
            )
        };
    };
    if drawn > 0 {
        write(b"\r");
        write(&BLANKS[..drawn]);
        write(b"\r");
    }
    write(QUIT);
}

/// the line `write_quit_line` prints, for the tests.
#[cfg(test)]
pub(crate) fn quit_line() -> &'static str {
    std::str::from_utf8(QUIT).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_quit_line_matches_the_interface() {
        assert_eq!(
            quit_line(),
            "quit at once: the file being written may stay partly overwritten under a hidden name in its directory\n"
        );
    }
}
