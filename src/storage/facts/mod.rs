//! observations kept separate from the current rendered storage assessment.

#[cfg(any(target_os = "linux", target_os = "macos", windows, test))]
mod cache;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

#[cfg(all(target_os = "linux", test))]
pub(crate) use linux::DiscardStack;
#[cfg(target_os = "linux")]
pub(crate) use linux::{BtrfsMembers, DiscardFacts, MountDiscard};
#[cfg(target_os = "macos")]
pub(crate) use macos::{Unguarded, is_dataless, without_materializing};

use std::path::Path;
#[cfg(unix)]
use std::path::PathBuf;
#[cfg(any(target_os = "macos", windows))]
use std::sync::atomic::{AtomicBool, Ordering};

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

pub(crate) use super::volume::{Protection, VolumeView};
#[cfg(any(target_os = "macos", windows))]
use super::volume::{SnapshotKind, VolumeEncryption};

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
    /// a btrfs volume over more than one device: the medium and dm-crypt are taken from every
    /// member, not from the mount source alone.
    #[cfg(target_os = "linux")]
    pub(crate) btrfs_members: Option<linux::BtrfsMembers>,
}

impl VolumeFacts {
    /// flash only on a sourced positive solid-state report. a seek penalty never decides it.
    pub(crate) fn medium(&self) -> Medium {
        if matches!(self.solid_state, Evidence::Reported { .. }) {
            Medium::Flash
        } else {
            Medium::Unknown
        }
    }

    /// the snapshot count and protection state without their sources. linux reports neither.
    #[cfg(target_os = "linux")]
    pub(crate) fn view(&self) -> VolumeView {
        VolumeView::UNKNOWN
    }

    /// the snapshot count and protection state without their sources.
    #[cfg(any(target_os = "macos", windows))]
    pub(crate) fn view(&self) -> VolumeView {
        #[cfg(target_os = "macos")]
        let (encryption, snapshot_kind) = (VolumeEncryption::FileVault, SnapshotKind::Local);
        #[cfg(windows)]
        let (encryption, snapshot_kind) = (VolumeEncryption::BitLocker, SnapshotKind::Shadow);
        let snapshots = match self.snapshots {
            Evidence::Reported { value, .. } => Some(value),
            Evidence::Unknown => None,
        };
        let protection = match self.protection {
            Evidence::Reported { value, .. } => Some((encryption, value)),
            Evidence::Unknown => None,
        };
        VolumeView {
            snapshots,
            snapshot_kind,
            protection,
        }
    }

    /// the windows seek-penalty hint, `None` elsewhere or when the disks do not agree.
    pub(crate) fn seek_penalty(&self) -> Option<bool> {
        #[cfg(windows)]
        if let Evidence::Reported { value, .. } = self.seek_penalty {
            return Some(value);
        }
        None
    }

    /// the mount point of the volume on unix, for printed commands.
    pub(crate) fn mount(&self) -> Option<&Path> {
        match self.volume.as_ref()? {
            #[cfg(target_os = "macos")]
            VolumeId::Darwin { mount, .. } => Some(mount),
            #[cfg(target_os = "linux")]
            VolumeId::LinuxMount(mount) => Some(mount),
            #[cfg(windows)]
            VolumeId::WindowsGuid(_) => None,
        }
    }
}

/// whether assessments read the volume facts (snapshots, protection, medium) on macos and windows.
/// only json, `--explain` and `--log` show them, so a plain run never starts the slower probes.
#[cfg(any(target_os = "macos", windows))]
static VOLUME_DETAILS: AtomicBool = AtomicBool::new(false);

#[cfg(any(target_os = "macos", windows))]
pub(crate) fn set_volume_details(wanted: bool) {
    VOLUME_DETAILS.store(wanted, Ordering::Relaxed);
}

#[cfg(any(target_os = "macos", windows))]
pub(crate) fn volume_details() -> bool {
    VOLUME_DETAILS.load(Ordering::Relaxed)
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

/// reads the volume facts of an erase target before the first write, so the slower probes never run
/// between writes. a symbolic link is erased as a link and its record shows no volume facts, so the
/// volume of its target is not read.
#[cfg(any(target_os = "macos", windows))]
pub(crate) fn warm_up(path: &Path) {
    if std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return;
    }
    #[cfg(target_os = "macos")]
    macos::volume_at(path);
    #[cfg(windows)]
    windows::warm_up(path);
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

#[cfg(test)]
mod tests {
    use super::*;

    // any source of this platform stands in for the solid-state report.
    #[cfg(target_os = "linux")]
    const SOURCE: Source = Source::LinuxDiscardQueue;
    #[cfg(target_os = "macos")]
    const SOURCE: Source = Source::DiskutilSolidState;
    #[cfg(windows)]
    const SOURCE: Source = Source::NvmeBus;

    #[test]
    fn only_a_positive_solid_state_report_makes_the_medium_flash() {
        let reported = VolumeFacts {
            solid_state: Evidence::reported((), SOURCE),
            ..VolumeFacts::default()
        };
        assert_eq!(reported.medium(), Medium::Flash);
        assert_eq!(VolumeFacts::default().medium(), Medium::Unknown);
        #[cfg(windows)]
        for seek_penalty in [false, true] {
            let hint = VolumeFacts {
                seek_penalty: Evidence::reported(seek_penalty, Source::SeekPenaltyDescriptor),
                ..VolumeFacts::default()
            };
            assert_eq!(hint.medium(), Medium::Unknown);
            assert_eq!(hint.seek_penalty(), Some(seek_penalty));
        }
        assert_eq!(VolumeFacts::default().seek_penalty(), None);
        // the snapshot kind names the platform's mechanism; the facts themselves stay unknown.
        let view = VolumeFacts::default().view();
        assert_eq!(view.snapshots, None);
        assert_eq!(view.protection, None);
    }
}
