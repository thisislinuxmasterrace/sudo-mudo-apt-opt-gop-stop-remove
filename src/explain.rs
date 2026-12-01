//! advice about volumes: what a free-space fill can and cannot reach (`--wipe-free -n -v`), and the
//! shared pieces the card's depth view and the json document use: the linux trim facts and the
//! quoting of printed commands. commands are only printed. the text never says that data is
//! unrecoverable. the advice for files and trees is the card's depth view (`card::depth`).

mod volume;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
mod wipe;

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
pub(crate) use wipe::wipe_lines;

#[cfg(target_os = "linux")]
pub(crate) use volume::trim_of;
pub(crate) use volume::{Trim, shell_word};
