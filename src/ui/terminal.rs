//! what the operating system says about stdout and stderr: whether a stream is a terminal, how wide it
//! is, and on windows switching on escape sequences. the policy built on these facts is in `stream`.
#![cfg_attr(not(test), expect(dead_code, reason = "no message uses it yet"))]

use super::stream::Stream;

#[cfg(unix)]
mod imp {
    use std::io::{self, IsTerminal};
    use std::os::fd::{AsFd, AsRawFd, BorrowedFd};

    use super::Stream;

    fn with_fd<T>(stream: Stream, action: impl FnOnce(BorrowedFd<'_>) -> T) -> T {
        match stream {
            Stream::Stdout => action(io::stdout().as_fd()),
            Stream::Stderr => action(io::stderr().as_fd()),
        }
    }

    pub(super) fn is_terminal(stream: Stream) -> bool {
        with_fd(stream, |fd| fd.is_terminal())
    }

    pub(super) fn width(stream: Stream) -> Option<usize> {
        with_fd(stream, fd_width)
    }

    /// the width the terminal driver reports. COLUMNS is never read: sudo drops it, and when it does
    /// get through it can disagree with the window.
    pub(super) fn fd_width(fd: BorrowedFd<'_>) -> Option<usize> {
        let mut size = libc::winsize {
            ws_row: 0,
            ws_col: 0,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        // safety: the descriptor stays borrowed for the call, and TIOCGWINSZ writes one winsize into
        // `size`, which is a valid, writable winsize.
        let status = unsafe { libc::ioctl(fd.as_raw_fd(), libc::TIOCGWINSZ, &mut size) };
        // some pseudo-terminals report zero columns before a size is set: that is no width at all.
        (status == 0 && size.ws_col > 0).then_some(usize::from(size.ws_col))
    }
}

#[cfg(windows)]
mod imp {
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::System::Console::{
        CONSOLE_MODE, CONSOLE_SCREEN_BUFFER_INFO, ENABLE_VIRTUAL_TERMINAL_PROCESSING,
        GetConsoleMode, GetConsoleScreenBufferInfo, GetStdHandle, STD_ERROR_HANDLE,
        STD_OUTPUT_HANDLE, SetConsoleMode,
    };

    use super::Stream;

    fn handle(stream: Stream) -> HANDLE {
        let which = match stream {
            Stream::Stdout => STD_OUTPUT_HANDLE,
            Stream::Stderr => STD_ERROR_HANDLE,
        };
        // safety: GetStdHandle only reads the process table of standard handles. a missing or invalid
        // handle comes back as null or INVALID_HANDLE_VALUE, which the console calls below reject.
        unsafe { GetStdHandle(which) }
    }

    fn console_mode(stream: Stream) -> Option<CONSOLE_MODE> {
        let mut mode = 0;
        // safety: the standard handle is borrowed for the call and `mode` is a valid output pointer.
        let ok = unsafe { GetConsoleMode(handle(stream), &mut mode) } != 0;
        ok.then_some(mode)
    }

    /// a stream is a console only when its console mode can be read. a handle opened on `CON` with
    /// `>CON` is a character device, yet reading its mode is denied; it counts as no terminal.
    pub(super) fn is_terminal(stream: Stream) -> bool {
        console_mode(stream).is_some()
    }

    pub(super) fn width(stream: Stream) -> Option<usize> {
        // a stream that is no console has no width of its own, even when the call below would answer.
        console_mode(stream)?;
        let mut info = CONSOLE_SCREEN_BUFFER_INFO::default();
        // safety: the standard handle is borrowed for the call and `info` is a valid, writable
        // CONSOLE_SCREEN_BUFFER_INFO.
        if unsafe { GetConsoleScreenBufferInfo(handle(stream), &mut info) } == 0 {
            return None;
        }
        // the visible window, not the buffer: the buffer is often far wider than what is on screen.
        let columns = i32::from(info.srWindow.Right) - i32::from(info.srWindow.Left) + 1;
        usize::try_from(columns).ok().filter(|&columns| columns > 0)
    }

    /// switches on escape sequences for one console stream; false when it is no console or the
    /// console refuses, and then the stream gets no color.
    pub(crate) fn enable_vt(stream: Stream) -> bool {
        let Some(mode) = console_mode(stream) else {
            return false;
        };
        // safety: the standard handle is borrowed for the call; the new mode only adds a flag to the
        // mode the console just reported.
        unsafe { SetConsoleMode(handle(stream), mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING) != 0 }
    }
}

#[cfg(windows)]
pub(crate) use imp::enable_vt;

/// true when the stream is a terminal (on windows: a console whose mode can be read).
pub(crate) fn is_terminal(stream: Stream) -> bool {
    imp::is_terminal(stream)
}

/// the visible width of the stream in columns, asked of the stream itself each time. none when the
/// stream is no terminal or reports no size.
pub(crate) fn width(stream: Stream) -> Option<usize> {
    imp::width(stream)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_streams_can_be_asked_without_failing() {
        // under the test runner the streams may or may not be terminals; the answers only have to agree.
        for stream in [Stream::Stdout, Stream::Stderr] {
            if !is_terminal(stream) {
                #[cfg(windows)]
                assert_eq!(width(stream), None);
                #[cfg(windows)]
                assert!(!enable_vt(stream));
            }
            let _ = width(stream);
        }
    }

    #[test]
    fn probing_agrees_with_the_system() {
        use super::super::stream::{self, Output};
        for which in [Stream::Stdout, Stream::Stderr] {
            let output = Output::probe(which);
            assert_eq!(output.terminal(), is_terminal(which));
            if !output.terminal() {
                assert_eq!(output.wrap_width(), None);
            }
            let _ = stream::width(which);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_file_has_no_width() {
        use std::os::fd::AsFd;
        let file = tempfile::tempfile().unwrap();
        assert_eq!(imp::fd_width(file.as_fd()), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_terminal_reports_its_own_width() {
        use std::os::fd::AsFd;
        for columns in [50, 80] {
            let size = nix::pty::Winsize {
                ws_row: 24,
                ws_col: columns,
                ws_xpixel: 0,
                ws_ypixel: 0,
            };
            let pty = nix::pty::openpty(Some(&size), None).unwrap();
            assert_eq!(imp::fd_width(pty.slave.as_fd()), Some(usize::from(columns)));
        }
        // a pseudo-terminal created without a size reports zero columns, which is no width.
        let pty = nix::pty::openpty(None, None).unwrap();
        assert_eq!(imp::fd_width(pty.slave.as_fd()), None);
    }
}
