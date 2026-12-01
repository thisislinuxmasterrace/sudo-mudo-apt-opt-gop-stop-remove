mod plist;

use std::collections::BTreeSet;
use std::ffi::{CString, OsString, c_int};
use std::fs::File;
use std::mem::MaybeUninit;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(test)]
use super::PlaceholderEntry;
use super::cache::Cache;
use super::{Evidence, Placeholder, Protection, Source, VolumeFacts, VolumeId};
use crate::advisory;

// the darwin sys/stat.h flag is not yet exported by libc.
const SF_DATALESS: u32 = 0x4000_0000;

// darwin sys/resource.h values and functions not exported by libc.
const IOPOL_TYPE_VFS_MATERIALIZE_DATALESS_FILES: c_int = 3;
const IOPOL_SCOPE_THREAD: c_int = 1;
const IOPOL_MATERIALIZE_DATALESS_FILES_OFF: c_int = 1;

unsafe extern "C" {
    fn getiopolicy_np(kind: c_int, scope: c_int) -> c_int;
    fn setiopolicy_np(kind: c_int, scope: c_int, policy: c_int) -> c_int;
}

/// why the materialization of dataless files could not be turned off.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Unguarded {
    /// the policy cannot be read: macos before 10.15, which has no dataless files.
    Unsupported,
    /// the policy exists but could not be set.
    NotSet,
}

/// runs `f` with this thread's materialization of dataless files turned off. an error when the policy
/// could not be read or set; `f` has not run then.
pub(crate) fn without_materializing<T>(f: impl FnOnce() -> T) -> Result<T, Unguarded> {
    struct RestorePolicy(c_int);

    impl Drop for RestorePolicy {
        fn drop(&mut self) {
            // safety: the saved policy was read from this thread for the same policy type.
            unsafe {
                setiopolicy_np(
                    IOPOL_TYPE_VFS_MATERIALIZE_DATALESS_FILES,
                    IOPOL_SCOPE_THREAD,
                    self.0,
                );
            }
        }
    }

    #[cfg(test)]
    if crate::fault::take("getiopolicy_np").is_some() {
        return Err(Unguarded::Unsupported);
    }
    // safety: the type and scope select the current thread's dataless-file policy.
    let previous = unsafe {
        getiopolicy_np(
            IOPOL_TYPE_VFS_MATERIALIZE_DATALESS_FILES,
            IOPOL_SCOPE_THREAD,
        )
    };
    if previous < 0 {
        return Err(Unguarded::Unsupported);
    }
    if previous == IOPOL_MATERIALIZE_DATALESS_FILES_OFF {
        return Ok(f());
    }
    // safety: off is a valid setting for this thread-scoped policy.
    if unsafe {
        setiopolicy_np(
            IOPOL_TYPE_VFS_MATERIALIZE_DATALESS_FILES,
            IOPOL_SCOPE_THREAD,
            IOPOL_MATERIALIZE_DATALESS_FILES_OFF,
        )
    } != 0
    {
        return Err(Unguarded::NotSet);
    }
    let _restore = RestorePolicy(previous);
    Ok(f())
}

#[cfg(test)]
pub(super) fn entry_at(path: &Path) -> Option<PlaceholderEntry> {
    let stat = without_materializing(|| nix::sys::stat::lstat(path))
        .ok()?
        .ok()?;
    let kind = stat.st_mode & libc::S_IFMT;
    Some(PlaceholderEntry {
        evidence: placeholder_flags(stat.st_flags),
        skip: !matches!(kind, libc::S_IFREG | libc::S_IFDIR),
        reparse: false,
    })
}

#[cfg(test)]
pub(super) fn placeholder_at(path: &Path) -> Evidence<Placeholder> {
    entry_at(path).map_or(Evidence::Unknown, |entry| entry.evidence)
}

/// whether `st_flags` mark a dataless file: its data is kept only by a file provider.
pub(crate) fn is_dataless(flags: u32) -> bool {
    flags & SF_DATALESS != 0
}

pub(super) fn placeholder_flags(flags: u32) -> Evidence<Placeholder> {
    if is_dataless(flags) {
        Evidence::reported(Placeholder::Dataless, Source::DarwinDatalessFlag)
    } else {
        Evidence::Unknown
    }
}

struct Volume {
    device: String,
    mount: PathBuf,
    apfs: bool,
}

fn volume(path: &Path) -> Option<Volume> {
    let path = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut stat = MaybeUninit::<libc::statfs>::uninit();
    if without_materializing(|| {
        // safety: path is nul-terminated and stat points to a writable statfs object.
        unsafe { libc::statfs(path.as_ptr(), stat.as_mut_ptr()) }
    })
    .ok()?
        != 0
    {
        return None;
    }
    // safety: statfs succeeded and initialized the structure.
    volume_from_stat(unsafe { stat.assume_init() })
}

fn volume_from_stat(stat: libc::statfs) -> Option<Volume> {
    if stat.f_flags & libc::MNT_LOCAL as u32 == 0 {
        return None;
    }
    let terminated = |raw: &[libc::c_char]| -> Option<Vec<u8>> {
        let len = raw.iter().position(|&byte| byte == 0)?;
        Some(raw[..len].iter().map(|&byte| byte as u8).collect())
    };
    let source = terminated(&stat.f_mntfromname)?;
    let source = source.rsplit(|&byte| byte == b'@').next()?;
    let device = std::str::from_utf8(source.strip_prefix(b"/dev/")?).ok()?;
    if !disk_identifier(device) {
        return None;
    }
    let mount = PathBuf::from(OsString::from_vec(terminated(&stat.f_mntonname)?));
    if !mount.is_absolute() {
        return None;
    }
    Some(Volume {
        device: device.to_owned(),
        mount,
        apfs: terminated(&stat.f_fstypename)? == b"apfs",
    })
}

fn disk_identifier(value: &str) -> bool {
    value.strip_prefix("disk").is_some_and(|rest| {
        rest.split('s')
            .all(|n| !n.is_empty() && n.bytes().all(|byte| byte.is_ascii_digit()))
    })
}

fn checked(command: &mut Command) -> Option<Vec<u8>> {
    let (status, bytes) = advisory::checked_output(command.env("LC_ALL", "C")).ok()?;
    status.success().then_some(bytes)
}

pub(super) fn volume_at(path: &Path) -> Option<VolumeFacts> {
    volume(path).map(volume_facts)
}

pub(super) fn medium_at(path: &Path) -> Option<Evidence<()>> {
    let volume = volume(path)?;
    let ((solid_state, _), _) = cached(&volume, false);
    Some(solid_state)
}

/// the volume of an open file or directory.
pub(super) fn volume_of_open_directory(file: &File) -> Option<VolumeFacts> {
    let mut stat = MaybeUninit::<libc::statfs>::uninit();
    if without_materializing(|| {
        // safety: file keeps the descriptor open and stat points to writable statfs storage.
        unsafe { libc::fstatfs(file.as_raw_fd(), stat.as_mut_ptr()) }
    })
    .ok()?
        != 0
    {
        return None;
    }
    // safety: fstatfs succeeded and initialized the structure.
    volume_from_stat(unsafe { stat.assume_init() }).map(volume_facts)
}

type DiskInfo = (Evidence<()>, Evidence<Protection>);

static CACHE: Cache<VolumeId, DiskInfo, Evidence<usize>> = Cache::new();

fn volume_key(volume: &Volume) -> VolumeId {
    VolumeId::Darwin {
        device: volume.device.clone(),
        mount: volume.mount.clone(),
    }
}

/// diskutil info for the medium tier, the snapshot count for the detail tier.
fn cached(volume: &Volume, details: bool) -> (DiskInfo, Option<Evidence<usize>>) {
    CACHE.get_or_probe(
        volume_key(volume),
        details,
        || disk_info(volume),
        || local_snapshots(volume),
    )
}

fn local_snapshots(volume: &Volume) -> Evidence<usize> {
    if volume.apfs {
        volume_snapshots(volume).unwrap_or_default()
    } else {
        Evidence::Unknown
    }
}

/// one job per volume under `paths` that counts its local snapshots: a volume is claimed once
/// however many targets it holds, and a volume already known or being counted is left out. a link
/// is erased as a link, so its target's volume is not read.
pub(super) fn detail_jobs(paths: &[PathBuf]) -> Vec<super::Job> {
    let mut jobs: Vec<super::Job> = Vec::new();
    for path in paths {
        if std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink()) {
            continue;
        }
        let Some(volume) = self::volume(path) else {
            continue;
        };
        if let Some(claim) = CACHE.claim_details(volume_key(&volume)) {
            jobs.push(Box::new(move || claim.fill(local_snapshots(&volume))));
        }
    }
    jobs
}

/// one diskutil info call gives the solid-state report and the filevault state.
fn disk_info(volume: &Volume) -> DiskInfo {
    let info = checked(Command::new("/usr/sbin/diskutil").args(["info", "-plist", &volume.device]));
    info.as_deref()
        .and_then(|bytes| disk_facts(bytes, &volume.device, volume.apfs))
        .unwrap_or_default()
}

fn volume_facts(volume: Volume) -> VolumeFacts {
    let ((solid_state, protection), snapshots) = cached(&volume, true);
    let snapshots = snapshots.unwrap_or_default();
    VolumeFacts {
        volume: Some(VolumeId::Darwin {
            device: volume.device,
            mount: volume.mount,
        }),
        solid_state,
        snapshots,
        protection,
    }
}

fn disk_facts(
    bytes: &[u8],
    device: &str,
    apfs: bool,
) -> Option<(Evidence<()>, Evidence<Protection>)> {
    let plist = plist::Plist::parse(bytes)?;
    let info = plist.root();
    if info.get("DeviceIdentifier")?.string()? != device {
        return None;
    }
    let solid_state = if info.get("SolidState").and_then(plist::Value::boolean) == Some(true) {
        Evidence::reported((), Source::DiskutilSolidState)
    } else {
        Evidence::Unknown
    };
    let protection = if apfs {
        info.get("FileVault")
            .and_then(plist::Value::boolean)
            .map(|enabled| {
                if enabled {
                    Protection::Enabled
                } else {
                    Protection::Disabled
                }
            })
            .map_or(Evidence::Unknown, |value| {
                Evidence::reported(value, Source::DiskutilFileVault)
            })
    } else {
        Evidence::Unknown
    };
    Some((solid_state, protection))
}

fn volume_snapshots(volume: &Volume) -> Option<Evidence<usize>> {
    let bytes = checked(
        Command::new("/usr/bin/tmutil")
            .arg("listlocalsnapshots")
            .arg(&volume.mount),
    )?;
    snapshot_count(&bytes, &volume.mount, || {
        checked(Command::new("/usr/sbin/diskutil").args([
            "apfs",
            "listSnapshots",
            "-plist",
            &volume.device,
        ]))
    })
}

fn snapshot_count(
    tmutil: &[u8],
    mount: &Path,
    diskutil: impl FnOnce() -> Option<Vec<u8>>,
) -> Option<Evidence<usize>> {
    if !tmutil_confirms_mount(tmutil, mount) {
        return None;
    }
    // tmutil only confirms the mount. diskutil lists every snapshot of the selected APFS member,
    // including manual and third-party snapshots that tmutil may leave out, for a volume group
    // and for a single volume alike.
    let count = diskutil_snapshot_names(&diskutil()?)?.len();
    Some(Evidence::reported(count, Source::TmutilAndDiskutil))
}

/// the tmutil header names the mount, for a single volume or for its volume group.
fn tmutil_confirms_mount(bytes: &[u8], mount: &Path) -> bool {
    let Some(header) = std::str::from_utf8(bytes)
        .ok()
        .and_then(|text| text.lines().next())
        .and_then(|line| line.strip_suffix(':'))
    else {
        return false;
    };
    header
        .strip_prefix("Snapshots for volume group containing disk ")
        .or_else(|| header.strip_prefix("Snapshots for disk "))
        .is_some_and(|target| Path::new(target) == mount)
}

fn diskutil_snapshot_names(bytes: &[u8]) -> Option<BTreeSet<String>> {
    let plist = plist::Plist::parse(bytes)?;
    let snapshots = plist.root().get("Snapshots")?;
    (0..snapshots.len()?)
        .map(|index| {
            let snapshot = snapshots.at(index)?;
            snapshot
                .get("Name")
                .or_else(|| snapshot.get("SnapshotName"))?
                .string()
                .filter(|name| !name.is_empty())
        })
        .collect()
}

#[cfg(test)]
mod tests;
