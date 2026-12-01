//! observations kept separate from the current rendered storage assessment.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "macos")]
pub(crate) use macos::{Unguarded, is_dataless, without_materializing};

use std::path::Path;
#[cfg(unix)]
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Source {
    #[cfg(target_os = "macos")]
    DiskutilSolidState,
    #[cfg(target_os = "macos")]
    DiskutilFileVault,
    #[cfg(target_os = "macos")]
    Tmutil,
    #[cfg(target_os = "macos")]
    TmutilAndDiskutil,
    #[cfg(target_os = "macos")]
    DarwinDatalessFlag,
    #[cfg(target_os = "linux")]
    MountInfoDiscard,
    #[cfg(target_os = "linux")]
    LinuxDiscardQueue,
    #[cfg(windows)]
    NvmeBus,
    #[cfg(windows)]
    SeekPenaltyDescriptor,
    #[cfg(windows)]
    Vss,
    #[cfg(windows)]
    BitLocker,
    #[cfg(windows)]
    FindAttributes,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) enum Evidence<T> {
    #[default]
    Unknown,
    Reported {
        value: T,
        source: Source,
    },
}

impl<T> Evidence<T> {
    fn reported(value: T, source: Source) -> Self {
        Self::Reported { value, source }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(
    target_os = "linux",
    expect(dead_code, reason = "reserved for future user-facing reporting")
)]
pub(crate) enum Protection {
    Enabled,
    Disabled,
}

#[cfg(any(target_os = "macos", windows))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Placeholder {
    #[cfg(target_os = "macos")]
    Dataless,
    #[cfg(windows)]
    Windows {
        recall_on_open: bool,
        recall_on_data_access: bool,
        offline: bool,
    },
}

#[cfg(any(target_os = "macos", windows))]
pub(crate) struct PlaceholderEntry {
    pub(crate) evidence: Evidence<Placeholder>,
    #[cfg(windows)]
    pub(crate) directory: bool,
    pub(crate) skip: bool,
    pub(crate) reparse: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum VolumeId {
    #[cfg(target_os = "macos")]
    Darwin { device: String, mount: PathBuf },
    #[cfg(target_os = "linux")]
    LinuxMount(PathBuf),
    #[cfg(windows)]
    WindowsGuid(String),
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct VolumeFacts {
    pub(crate) volume: Option<VolumeId>,
    /// a positive solid-state indication from the named source.
    pub(crate) solid_state: Evidence<()>,
    /// a device-driver hint, never used alone as evidence about the medium.
    #[cfg(windows)]
    pub(crate) seek_penalty: Evidence<bool>,
    pub(crate) snapshots: Evidence<usize>,
    pub(crate) protection: Evidence<Protection>,
    #[cfg(target_os = "linux")]
    pub(crate) discard: linux::DiscardFacts,
}

#[cfg(target_os = "macos")]
pub(crate) fn volume_at(path: &Path) -> VolumeFacts {
    macos::volume_at(path).unwrap_or_default()
}

#[cfg(target_os = "linux")]
pub(crate) fn volume_at(path: &Path) -> VolumeFacts {
    linux::volume_at(path).unwrap_or_default()
}

#[cfg(windows)]
pub(crate) fn volume_at(path: &Path) -> VolumeFacts {
    windows::volume_at(path).unwrap_or_default()
}

pub(crate) fn volume_of_open_directory(file: &std::fs::File) -> VolumeFacts {
    #[cfg(target_os = "linux")]
    let facts = linux::volume_of_open_directory(file);
    #[cfg(target_os = "macos")]
    let facts = macos::volume_of_open_directory(file);
    #[cfg(windows)]
    let facts = windows::volume_of_open_directory(file);
    facts.unwrap_or_default()
}

/// inspects the entry without opening or materializing its data.
#[cfg(target_os = "macos")]
pub(crate) fn placeholder_entry_at(path: &Path) -> Option<PlaceholderEntry> {
    macos::entry_at(path)
}

#[cfg(windows)]
pub(crate) fn placeholder_entry_at(path: &Path) -> Option<PlaceholderEntry> {
    windows::entry_at(path)
}

/// the placeholder flags in metadata the caller already holds, without another lookup.
#[cfg(target_os = "macos")]
pub(crate) fn placeholder_in(meta: &std::fs::Metadata) -> Evidence<Placeholder> {
    use std::os::macos::fs::MetadataExt;

    macos::placeholder_flags(meta.st_flags())
}

#[cfg(windows)]
pub(crate) fn placeholder_in(meta: &std::fs::Metadata) -> Evidence<Placeholder> {
    use std::os::windows::fs::MetadataExt;

    windows::placeholder_flags(meta.file_attributes())
}
