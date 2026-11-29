//! operations that have no portable equivalent.

#[cfg(windows)]
mod console;
#[cfg(unix)]
pub(crate) mod unix;
#[cfg(windows)]
pub mod windows;
