//! observations kept separate from the current rendered storage assessment.

#[cfg(any(target_os = "linux", target_os = "macos", windows, test))]
mod cache;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "linux")]
mod tool_snapshots;
#[cfg(any(windows, test))]
mod volume_query;
#[cfg(windows)]
mod windows;

#[cfg(all(target_os = "linux", test))]
pub(crate) use linux::DiscardStack;
#[cfg(target_os = "linux")]
pub(crate) use linux::{DiscardFacts, MountDiscard};
#[cfg(target_os = "macos")]
pub(crate) use macos::{is_dataless, without_materializing};

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(any(target_os = "macos", windows))]
use super::Medium;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Source {
    #[cfg(target_os = "macos")]
    DiskutilSolidState,
    #[cfg(target_os = "macos")]
    DiskutilFileVault,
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

pub(crate) use super::volume::Protection;
#[cfg(any(target_os = "macos", windows))]
use super::volume::VolumeEncryption;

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

/// what one entry reports without its data being opened. windows reads it before opening a handle;
/// macos reads it in the tests of the flag decoding.
#[cfg(any(target_os = "macos", windows))]
#[cfg_attr(
    target_os = "macos",
    allow(dead_code, reason = "only the tests read the macos entry")
)]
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
    LinuxMount { id: u64, point: PathBuf },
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

#[cfg(any(target_os = "macos", windows))]
impl Evidence<()> {
    /// a seek penalty alone never identifies flash storage.
    pub(crate) fn medium(&self) -> Medium {
        match self {
            Self::Reported { .. } => Medium::Flash,
            Self::Unknown => Medium::Unknown,
        }
    }
}

impl VolumeFacts {
    #[cfg(any(target_os = "macos", windows))]
    pub(crate) fn snapshot_count(&self) -> Option<usize> {
        match self.snapshots {
            Evidence::Reported { value, .. } => Some(value),
            Evidence::Unknown => None,
        }
    }

    #[cfg(any(target_os = "macos", windows))]
    pub(crate) fn volume_protection(&self) -> Option<(VolumeEncryption, Protection)> {
        #[cfg(target_os = "macos")]
        let encryption = VolumeEncryption::FileVault;
        #[cfg(windows)]
        let encryption = VolumeEncryption::BitLocker;
        match self.protection {
            Evidence::Reported { value, .. } => Some((encryption, value)),
            Evidence::Unknown => None,
        }
    }

    /// the windows seek-penalty hint, `None` elsewhere or when the disks do not agree.
    #[cfg(any(windows, test))]
    pub(crate) fn seek_penalty(&self) -> Option<bool> {
        #[cfg(windows)]
        if let Evidence::Reported { value, .. } = self.seek_penalty {
            return Some(value);
        }
        None
    }

    /// the mount point of the volume on macos, for printed commands.
    #[cfg(target_os = "macos")]
    pub(crate) fn mount(&self) -> Option<&Path> {
        match self.volume.as_ref()? {
            VolumeId::Darwin { mount, .. } => Some(mount),
        }
    }
}

/// whether the target reports read the volume details: snapshots and
/// protection, and the medium on macos and windows. every file or tree erase turns them on and
/// starts their probes before its walk (`crate::probes`); unit tests and the other runs leave them
/// off, so they never start the slower tools.
static VOLUME_DETAILS: AtomicBool = AtomicBool::new(false);

pub(crate) fn set_volume_details(wanted: bool) {
    VOLUME_DETAILS.store(wanted, Ordering::Relaxed);
}

pub(crate) fn volume_details() -> bool {
    VOLUME_DETAILS.load(Ordering::Relaxed)
}

/// a claimed volume probe, run on the probe pool (`crate::probes`) and joined before the output.
/// it reads no cache, so it never waits for another probe.
pub(crate) type Job = Box<dyn FnOnce() + Send>;

/// the detail probes of the volumes under `paths`, each claimed once per volume, so a report
/// waits for the answer instead of probing again. a volume
/// already known or being probed adds nothing: local snapshots on macos (one job per volume), the
/// shadow copies and bitlocker on windows (one powershell process for every volume), and the btrfs
/// or zfs snapshots of each subvolume or dataset on linux.
pub(crate) fn detail_jobs(paths: &[PathBuf]) -> Vec<Job> {
    #[cfg(target_os = "macos")]
    let jobs = macos::detail_jobs(paths);
    #[cfg(windows)]
    let jobs = windows::detail_jobs(paths);
    #[cfg(target_os = "linux")]
    let jobs = tool_snapshots::jobs(paths);
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    let jobs = {
        let _ = paths;
        Vec::new()
    };
    jobs
}

/// the btrfs or zfs snapshot count of the subvolume or dataset that holds `path`, probed once per
/// filesystem device in a run.
#[cfg(target_os = "linux")]
pub(crate) fn tool_snapshots(
    path: &Path,
    tool: crate::snapshots::tools::Tool,
) -> crate::snapshots::tools::Probe {
    tool_snapshots::at(path, tool)
}

/// the cheap medium answer for the volume under `path`: diskutil info on macos, a disk ioctl on
/// windows. read once per volume and run.
#[cfg(target_os = "macos")]
pub(crate) fn medium_at(path: &Path) -> Evidence<()> {
    macos::medium_at(path).unwrap_or_default()
}

#[cfg(windows)]
pub(crate) fn medium_at(path: &Path) -> Evidence<()> {
    windows::medium_at(path).unwrap_or_default()
}

/// every disk under the volume of `path` is a mounted virtual disk file (vhd or vhdx). false when
/// it cannot be told.
#[cfg(windows)]
pub(crate) fn file_backed_virtual_at(path: &Path) -> bool {
    windows::file_backed_at(path).unwrap_or(false)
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

#[cfg(test)]
mod tests {
    use super::*;

    // any source of this platform stands in for the solid-state report.
    #[cfg(target_os = "macos")]
    const SOURCE: Source = Source::DiskutilSolidState;
    #[cfg(windows)]
    const SOURCE: Source = Source::NvmeBus;

    #[test]
    fn only_windows_reports_a_seek_penalty() {
        assert_eq!(VolumeFacts::default().seek_penalty(), None);
    }

    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn only_a_positive_solid_state_report_makes_the_medium_flash() {
        let reported = VolumeFacts {
            solid_state: Evidence::reported((), SOURCE),
            ..VolumeFacts::default()
        };
        assert_eq!(reported.solid_state.medium(), Medium::Flash);
        assert_eq!(VolumeFacts::default().solid_state.medium(), Medium::Unknown);
        #[cfg(windows)]
        for seek_penalty in [false, true] {
            let hint = VolumeFacts {
                seek_penalty: Evidence::reported(seek_penalty, Source::SeekPenaltyDescriptor),
                ..VolumeFacts::default()
            };
            assert_eq!(hint.solid_state.medium(), Medium::Unknown);
            assert_eq!(hint.seek_penalty(), Some(seek_penalty));
        }
        let unknown = VolumeFacts::default();
        assert_eq!(unknown.snapshot_count(), None);
        assert_eq!(unknown.volume_protection(), None);
    }
}
