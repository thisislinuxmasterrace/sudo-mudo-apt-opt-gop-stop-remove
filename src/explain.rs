//! shared pieces of the advice that the cards' depth views and the json document use: the linux
//! trim facts and the quoting of printed commands. commands are only printed. the advice itself is
//! the depth view of each card (`card::depth`, `card::free_space`).

mod volume;

#[cfg(target_os = "linux")]
pub(crate) use volume::trim_of;
pub(crate) use volume::{Trim, shell_word};
