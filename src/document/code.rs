//! the stable `errors[].code` values of the json document, and a refusal that carries its code
//! through the `String` and `io::Error` results of the checks that find it.

use std::fmt;
use std::io;

/// one stable code per kind of error. a code is never renamed within a schema version; new ones
/// may be added.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Code {
    // the invocation.
    NotSudo,
    WrongWords,
    Usage,
    RemovedOption,
    NeedsYes,
    NeedsTerminal,
    #[cfg_attr(not(any(windows, test)), allow(dead_code))]
    WindowsSudoOff,
    #[cfg_attr(not(any(windows, test)), allow(dead_code))]
    WindowsSudoNewWindow,
    #[cfg_attr(not(any(windows, test)), allow(dead_code))]
    WindowsSudoInputDisabled,
    #[cfg_attr(not(any(windows, test)), allow(dead_code))]
    WindowsSudoMissing,
    #[cfg_attr(not(any(windows, test)), allow(dead_code))]
    WindowsSudoNotParent,
    // the targets.
    NotFound,
    IsDirectory,
    ProtectedPath,
    FilesystemRoot,
    /// windows never refuses a target as a mount point.
    #[cfg_attr(not(unix), allow(dead_code))]
    MountPoint,
    HardLink,
    SelectionChanged,
    SpecialFile,
    Device,
    DevicesMixed,
    NotADirectory,
    // the free space.
    MemoryFilesystem,
    NetworkFilesystem,
    FuseFilesystem,
    UnknownFilesystem,
    RemoteDrive,
    NothingWritten,
    // the log and the list of paths.
    LogExists,
    LogInsideTarget,
    LogCreateFailed,
    LogWriteFailed,
    ListUnreadable,
    NoPaths,
    // the entries.
    Io,
    Locked,
    ReadBackMismatch,
    ReadBackFailed,
    Interrupted,
}

impl Code {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::NotSudo => "not_sudo",
            Self::WrongWords => "wrong_words",
            Self::Usage => "usage",
            Self::RemovedOption => "removed_option",
            Self::NeedsYes => "needs_yes",
            Self::NeedsTerminal => "needs_terminal",
            Self::WindowsSudoOff => "windows_sudo_off",
            Self::WindowsSudoNewWindow => "windows_sudo_new_window",
            Self::WindowsSudoInputDisabled => "windows_sudo_input_disabled",
            Self::WindowsSudoMissing => "windows_sudo_missing",
            Self::WindowsSudoNotParent => "windows_sudo_not_parent",
            Self::NotFound => "not_found",
            Self::IsDirectory => "is_directory",
            Self::ProtectedPath => "protected_path",
            Self::FilesystemRoot => "filesystem_root",
            Self::MountPoint => "mount_point",
            Self::HardLink => "hard_link",
            Self::SelectionChanged => "selection_changed",
            Self::SpecialFile => "special_file",
            Self::Device => "device",
            Self::DevicesMixed => "devices_mixed",
            Self::NotADirectory => "not_a_directory",
            Self::MemoryFilesystem => "memory_filesystem",
            Self::NetworkFilesystem => "network_filesystem",
            Self::FuseFilesystem => "fuse_filesystem",
            Self::UnknownFilesystem => "unknown_filesystem",
            Self::RemoteDrive => "remote_drive",
            Self::NothingWritten => "nothing_written",
            Self::LogExists => "log_exists",
            Self::LogInsideTarget => "log_inside_target",
            Self::LogCreateFailed => "log_create_failed",
            Self::LogWriteFailed => "log_write_failed",
            Self::ListUnreadable => "list_unreadable",
            Self::NoPaths => "no_paths",
            Self::Io => "io",
            Self::Locked => "locked",
            Self::ReadBackMismatch => "read_back_mismatch",
            Self::ReadBackFailed => "read_back_failed",
            Self::Interrupted => "interrupted",
        }
    }

    /// the code of an error that reached the run as an `io::Error`: the one a check attached, or
    /// one read from the error kind. a missing entry is `not_found`, anything else `fallback`.
    pub(crate) fn of_io(err: &io::Error, fallback: Self) -> Self {
        let (err, code, _) = crate::erase::cause(err);
        if let Some(code) = code {
            return code;
        }
        if let Some(refusal) = err
            .get_ref()
            .and_then(|inner| inner.downcast_ref::<Refusal>())
        {
            return refusal.code;
        }
        match err.kind() {
            io::ErrorKind::Interrupted => Self::Interrupted,
            io::ErrorKind::NotFound => Self::NotFound,
            // only the read-back compare reports invalid data; wrapping keeps the kind.
            io::ErrorKind::InvalidData => Self::ReadBackMismatch,
            _ if locked(err) => Self::Locked,
            _ => fallback,
        }
    }
}

/// a sharing or lock violation: another program holds the file.
#[cfg(windows)]
fn locked(err: &io::Error) -> bool {
    matches!(err.raw_os_error(), Some(32 | 33))
}

#[cfg(not(windows))]
fn locked(_err: &io::Error) -> bool {
    false
}

/// a refusal with its code. it prints as its text alone, so the human message stays as it was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Refusal {
    pub(crate) code: Code,
    pub(crate) text: String,
}

impl Refusal {
    pub(crate) fn new(code: Code, text: impl Into<String>) -> Self {
        Self {
            code,
            text: text.into(),
        }
    }

    /// the same refusal as an `io::Error` of kind `other`; `Code::of_io` reads the code back.
    pub(crate) fn into_io(self) -> io::Error {
        self.into_io_kind(io::ErrorKind::Other)
    }

    pub(crate) fn into_io_kind(self, kind: io::ErrorKind) -> io::Error {
        io::Error::new(kind, self)
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

impl std::error::Error for Refusal {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_prints_its_text_and_keeps_its_code_through_io() {
        let err =
            Refusal::new(Code::ProtectedPath, "refusing to change a protected path").into_io();
        assert_eq!(err.to_string(), "refusing to change a protected path");
        assert_eq!(err.kind(), io::ErrorKind::Other);
        assert_eq!(Code::of_io(&err, Code::Io), Code::ProtectedPath);
    }

    #[test]
    fn plain_io_errors_get_their_code_from_the_kind() {
        let code = |kind| Code::of_io(&io::Error::from(kind), Code::Io);
        assert_eq!(code(io::ErrorKind::NotFound), Code::NotFound);
        assert_eq!(code(io::ErrorKind::Interrupted), Code::Interrupted);
        assert_eq!(code(io::ErrorKind::InvalidData), Code::ReadBackMismatch);
        assert_eq!(code(io::ErrorKind::PermissionDenied), Code::Io);
        assert_eq!(
            Code::of_io(&io::Error::other("x"), Code::Device),
            Code::Device
        );
    }

    #[test]
    fn codes_are_lowercase_snake_case() {
        for code in [
            Code::NotSudo,
            Code::RemovedOption,
            Code::WindowsSudoNotParent,
            Code::ReadBackFailed,
        ] {
            let text = code.as_str();
            assert!(
                text.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'),
                "{text}"
            );
        }
    }
}
