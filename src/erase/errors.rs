//! context for a failed operation, without discarding the cause used by the log and the report.

use std::path::{Path, PathBuf};
use std::{fmt, io};

use crate::document::Code;

#[derive(Debug)]
struct Context {
    message: String,
    source: io::Error,
    code: Option<Code>,
    stream: bool,
    recovery: Option<PathBuf>,
}

impl fmt::Display for Context {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Context {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

fn wrap(source: io::Error, message: String, code: Option<Code>, stream: bool) -> io::Error {
    io::Error::new(
        source.kind(),
        Context {
            message,
            source,
            code,
            stream,
            recovery: None,
        },
    )
}

pub(crate) fn context(source: io::Error, message: String) -> io::Error {
    wrap(source, message, None, false)
}

/// keep the exact location separate from the diagnostic. the original name may already
/// refer to a different file by the time the interruption summary is printed.
pub(crate) fn left_as(source: io::Error, path: &Path) -> io::Error {
    io::Error::new(
        source.kind(),
        Context {
            message: format!("{source}; the entry is left as {}", crate::ui::shown(path)),
            source,
            code: None,
            stream: false,
            recovery: Some(path.to_owned()),
        },
    )
}

pub(crate) fn recovery(mut err: &io::Error) -> Option<&Path> {
    while let Some(layer) = err.get_ref().and_then(|e| e.downcast_ref::<Context>()) {
        if let Some(path) = layer.recovery.as_deref() {
            return Some(path);
        }
        err = &layer.source;
    }
    None
}

#[cfg(any(windows, test))]
pub(crate) fn stream_error(source: io::Error, message: String) -> io::Error {
    wrap(source, message, None, true)
}

pub(crate) fn read_back_failed(source: io::Error) -> io::Error {
    let message = format!("read-back could not read the file: {source}");
    wrap(source, message, Some(Code::ReadBackFailed), false)
}

/// a named stream is checked before the main stream. a mismatch there says nothing about
/// how much of the file as a whole was overwritten.
pub(crate) fn cause(mut err: &io::Error) -> (&io::Error, Option<Code>, bool) {
    let mut code = None;
    let mut stream = false;
    while let Some(layer) = err.get_ref().and_then(|e| e.downcast_ref::<Context>()) {
        code = code.or(layer.code);
        stream |= layer.stream;
        err = &layer.source;
    }
    (err, code, stream)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_context_keeps_the_cause_and_the_read_back_code() {
        let err = read_back_failed(io::Error::from_raw_os_error(23));
        let err = context(err, "could not restore the name".into());
        assert_eq!(Code::of_io(&err, Code::Io), Code::ReadBackFailed);
        assert_eq!(cause(&err).0.raw_os_error(), Some(23));
    }
}
