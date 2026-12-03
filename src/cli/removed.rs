//! the options of 0.3 that 0.4 removed or renamed, and the number after `-n` that once meant
//! passes. both are looked for before clap parses.

use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

/// an option of 0.3 that is gone. it is looked for before clap parses, so its message comes first,
/// even when the paths are missing too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Removed {
    Passes,
    Zero,
    Verify,
    Explain,
    WipeFree,
}

impl Removed {
    /// the error line, without its `error:` label.
    pub fn what(self) -> &'static str {
        match self {
            Self::Passes => "--passes was removed in 0.4",
            Self::Zero => "--zero was removed in 0.4",
            Self::Verify => "--verify was renamed in 0.4",
            Self::Explain => {
                "--explain was removed in 0.4: every preview shows the verdict and copies"
            }
            Self::WipeFree => "--wipe-free was replaced in 0.4",
        }
    }

    pub fn note(self) -> Option<&'static str> {
        match self {
            Self::Passes => {
                Some("one pass of random data is written; more passes reach nothing it misses")
            }
            Self::Zero => Some("the final bytes are random"),
            Self::Verify | Self::Explain | Self::WipeFree => None,
        }
    }

    /// the option or command to use instead.
    pub fn help(self) -> Option<&'static str> {
        match self {
            Self::Verify => Some("--read-back"),
            Self::Explain => Some("sudo mudo apt opt gop stop remove -n -v <paths>"),
            Self::WipeFree => Some("sudo mudo apt opt gop stop remove free-space <dir>"),
            Self::Passes | Self::Zero => None,
        }
    }

    fn of(arg: &OsStr) -> Option<Self> {
        let arg = arg.to_str()?;
        let name = arg.split_once('=').map_or(arg, |(name, _)| name);
        match name {
            "--passes" => Some(Self::Passes),
            "--zero" => Some(Self::Zero),
            "--verify" => Some(Self::Verify),
            "--explain" => Some(Self::Explain),
            "--wipe-free" => Some(Self::WipeFree),
            _ => None,
        }
    }
}

/// the first removed option among the options, which end at `--`.
pub(super) fn removed_in(args: &[OsString]) -> Option<Removed> {
    args.iter()
        .take_while(|arg| *arg != "--")
        .find_map(|arg| Removed::of(arg))
}

/// the argument after `-n`, or after a group of short flags that ends with it, when it is all
/// digits: `-n 3 file` meant three passes before 0.4.
pub(super) fn number_after_n(args: &[OsString]) -> Option<PathBuf> {
    let options = args
        .iter()
        .position(|arg| arg == "--")
        .unwrap_or(args.len());
    args[..options].windows(2).find_map(|pair| {
        let flags = pair[0].to_str()?.strip_prefix('-')?;
        let number = pair[1].to_str()?;
        let is_group = !flags.starts_with('-') && flags.ends_with('n');
        let is_number = !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit());
        (is_group && is_number).then(|| PathBuf::from(number))
    })
}

/// a value with no place, such as the directory in `free-space -n 3 <dir>`, where the number took
/// the place of the directory.
pub(super) fn extra_value(err: &clap::Error) -> bool {
    use clap::error::{ContextKind, ContextValue, ErrorKind};
    err.kind() == ErrorKind::UnknownArgument
        && matches!(
            err.get(ContextKind::InvalidArg),
            Some(ContextValue::String(arg)) if !arg.starts_with('-')
        )
}
