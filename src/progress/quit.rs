//! the line of a second signal, written from the signal handler right before the process exits
//! with 130. it takes no lock and allocates nothing.

use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering, fence};

use super::screen::ON_SCREEN;

const QUIT: &[u8] =
    b"quit at once: the file being written may stay partly overwritten under a hidden name in its directory\n";
/// the start of the line when the hidden name of the file being written is known; the name and a
/// newline follow.
const QUIT_AS: &[u8] = b"quit at once: the file being written may stay partly overwritten as ";
/// spaces to blank a live line with, without allocating.
static BLANKS: [u8; 512] = [b' '; 512];

/// the longest hidden path the line can name; a longer one gets the line without a name.
const HIDDEN_MAX: usize = 4096;
/// the shown path of the file being written under its hidden name, byte by byte, so that the
/// handler reads it with atomic loads only.
static HIDDEN: [AtomicU8; HIDDEN_MAX] = [const { AtomicU8::new(0) }; HIDDEN_MAX];
static HIDDEN_LEN: AtomicUsize = AtomicUsize::new(0);
/// odd while the work changes the name: a handler that sees it odd, or changed after reading,
/// names nothing rather than a torn path.
static HIDDEN_SEQ: AtomicUsize = AtomicUsize::new(0);

/// stores the name for the second signal's line, until the guard is dropped: when the file has its
/// name back or is gone.
#[cfg(unix)]
pub(crate) fn hidden_name(shown: &str) -> HiddenName {
    store_hidden(shown.as_bytes());
    HiddenName
}

/// clears the stored name when the file under it is no longer being written.
#[cfg(unix)]
pub(crate) struct HiddenName;

#[cfg(unix)]
impl Drop for HiddenName {
    fn drop(&mut self) {
        store_hidden(&[]);
    }
}

/// windows erases do not store a name yet, so its line stays the one without a name.
#[cfg(unix)]
fn store_hidden(bytes: &[u8]) {
    let bytes = if bytes.len() <= HIDDEN_MAX {
        bytes
    } else {
        &[]
    };
    HIDDEN_SEQ.fetch_add(1, Ordering::AcqRel);
    for (slot, byte) in HIDDEN.iter().zip(bytes) {
        slot.store(*byte, Ordering::Relaxed);
    }
    HIDDEN_LEN.store(bytes.len(), Ordering::Relaxed);
    HIDDEN_SEQ.fetch_add(1, Ordering::Release);
}

/// copies the stored name into `buf` and returns its length, or 0 when there is none or it was
/// being changed. it only loads atomics, so a signal handler may call it.
fn load_hidden(buf: &mut [u8; HIDDEN_MAX]) -> usize {
    let before = HIDDEN_SEQ.load(Ordering::Acquire);
    if before % 2 == 1 {
        return 0;
    }
    let len = HIDDEN_LEN.load(Ordering::Relaxed).min(HIDDEN_MAX);
    for (byte, slot) in buf.iter_mut().zip(&HIDDEN[..len]) {
        *byte = slot.load(Ordering::Relaxed);
    }
    fence(Ordering::Acquire);
    if HIDDEN_SEQ.load(Ordering::Relaxed) != before {
        return 0;
    }
    len
}

/// writes the quit line with `write`: with the hidden name when one is stored.
fn write_quit(write: impl Fn(&[u8])) {
    let mut name = [0u8; HIDDEN_MAX];
    let len = load_hidden(&mut name);
    write_named(&name[..len], write);
}

/// the line for `name`, or the one without a name when it is empty.
fn write_named(name: &[u8], write: impl Fn(&[u8])) {
    if name.is_empty() {
        write(QUIT);
    } else {
        write(QUIT_AS);
        write(name);
        write(b"\n");
    }
}

/// the second signal's line: the live line blanked, then the text with the hidden name when one is
/// stored. it runs inside a signal handler, so it does nothing but atomic loads and `write(2)`.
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
    write_quit(write);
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
    write_quit(write);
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

    #[test]
    fn a_stored_hidden_name_is_named_in_the_line() {
        let line = std::cell::RefCell::new(Vec::new());
        write_named(b"/data/.mudo-1a2b3c", |bytes| {
            line.borrow_mut().extend_from_slice(bytes)
        });
        assert_eq!(
            String::from_utf8_lossy(&line.borrow()),
            "quit at once: the file being written may stay partly overwritten as /data/.mudo-1a2b3c\n"
        );
        line.borrow_mut().clear();
        write_named(b"", |bytes| line.borrow_mut().extend_from_slice(bytes));
        assert_eq!(String::from_utf8_lossy(&line.borrow()), quit_line());
    }
}
