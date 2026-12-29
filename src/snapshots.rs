//! snapshot counts of btrfs subvolumes and zfs datasets. a count of none never proves that no
//! copies exist.

#[cfg(target_os = "linux")]
pub(crate) mod target;
#[cfg(target_os = "linux")]
pub(crate) mod tools;
