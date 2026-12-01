mod disks;
mod management;

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};

use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
    FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FindClose, FindFirstFileW,
    WIN32_FIND_DATAW,
};
use windows_sys::Win32::System::SystemServices::{
    IO_REPARSE_TAG_MOUNT_POINT, IO_REPARSE_TAG_SYMLINK,
};

use super::cache::Cache;
use super::{Evidence, Placeholder, PlaceholderEntry, Protection, VolumeFacts, VolumeId};
use crate::platform::windows;

use disks::DiskFacts;

type Details = (Evidence<usize>, Evidence<Protection>);

static CACHE: Cache<String, DiskFacts, Details> = Cache::new();

pub(super) fn volume_at(path: &Path) -> Option<VolumeFacts> {
    volume_of_open_directory(&open_attributes(path)?)
}

/// only the disk ioctl runs here; powershell never starts for the medium.
pub(super) fn medium_at(path: &Path) -> Option<Evidence<()>> {
    let guid = guid_of(&open_attributes(path)?)?;
    let (disk, _) = cached(guid, false);
    Some(disk.solid_state)
}

/// whether every disk under the volume of `path` is a mounted virtual disk file, from the same
/// cached disk ioctl as the medium.
pub(super) fn file_backed_at(path: &Path) -> Option<bool> {
    let guid = guid_of(&open_attributes(path)?)?;
    let (disk, _) = cached(guid, false);
    Some(disk.file_backed)
}

/// one job that reads the shadow copies and the bitlocker state of every volume under `paths` in one
/// powershell process. a volume is claimed once however many targets it holds, and a volume already
/// known or being read is left out. the handle is opened the way the erase opens it, so a placeholder
/// or a junction above the target still finds the volume the erase will use; a target that cannot be
/// opened falls back to its parent directory. a link is erased as a link, so its target's volume is
/// not read.
pub(super) fn detail_jobs(paths: &[PathBuf]) -> Vec<super::Job> {
    let mut claims = Vec::new();
    for path in paths {
        if std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink()) {
            continue;
        }
        let parent = path.parent().map(|parent| {
            if parent.as_os_str().is_empty() {
                Path::new(".")
            } else {
                parent
            }
        });
        let guid = open_handle(path)
            .and_then(|file| guid_of(&file))
            .or_else(|| open_handle(parent?).and_then(|file| guid_of(&file)));
        if let Some(guid) = guid
            && let Some(claim) = CACHE.claim_details(guid.clone())
        {
            claims.push((guid, claim));
        }
    }
    if claims.is_empty() {
        return Vec::new();
    }
    vec![Box::new(move || {
        let (guids, claims): (Vec<_>, Vec<_>) = claims.into_iter().unzip();
        for (claim, details) in claims.into_iter().zip(management::details(&guids)) {
            claim.fill(details);
        }
    })]
}

/// an attribute-only handle that recalls nothing and stops at placeholders and reparse points.
fn open_attributes(path: &Path) -> Option<File> {
    let path = find_path(path)?;
    let entry = find_entry_at(&path)?;
    if entry.skip || entry.reparse || entry.evidence != Evidence::Unknown {
        return None;
    }
    open_handle(&path)
}

/// attributes only, the reparse point itself and no recall: nothing is downloaded or followed.
fn open_handle(path: &Path) -> Option<File> {
    OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(
            FILE_FLAG_OPEN_NO_RECALL | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS,
        )
        .open(path)
        .ok()
}

fn guid_of(file: &File) -> Option<String> {
    volume_guid(&windows::volume_path_of(file).ok()?)
}

fn cached(guid: String, details: bool) -> (DiskFacts, Option<Details>) {
    let probe = guid.clone();
    CACHE.get_or_probe(
        guid,
        details,
        || disks::facts(&probe).unwrap_or_default(),
        || {
            management::details(std::slice::from_ref(&probe))
                .pop()
                .unwrap_or_default()
        },
    )
}

/// the volume of an open file or directory.
pub(super) fn volume_of_open_directory(file: &File) -> Option<VolumeFacts> {
    let guid = guid_of(file)?;
    let (disk, details) = cached(guid.clone(), true);
    let (snapshots, protection) = details.unwrap_or_default();
    Some(VolumeFacts {
        volume: Some(VolumeId::WindowsGuid(guid)),
        solid_state: disk.solid_state,
        seek_penalty: disk.seek_penalty,
        snapshots,
        protection,
    })
}

fn volume_guid(path: &Path) -> Option<String> {
    let Component::Prefix(prefix) = path.components().next()? else {
        return None;
    };
    let raw = prefix.as_os_str().to_str()?;
    let guid = super::volume_query::volume_guid_text(raw)?;
    Some(format!(r"\\?\Volume{{{guid}}}"))
}

#[cfg(test)]
pub(super) fn entry_at(path: &Path) -> Option<PlaceholderEntry> {
    find_entry_at(&find_path(path)?)
}

fn find_path(path: &Path) -> Option<PathBuf> {
    let absolute;
    let path = if path.is_absolute() {
        path
    } else {
        absolute = std::path::absolute(path).ok()?;
        &absolute
    };
    let mut normalized = OsString::new();
    let mut named = false;
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
            Component::RootDir => normalized.push(r"\"),
            Component::Normal(name) => {
                if name
                    .as_encoded_bytes()
                    .iter()
                    .any(|byte| matches!(byte, 0 | b'*' | b'?'))
                {
                    return None;
                }
                if named {
                    normalized.push(r"\");
                }
                normalized.push(name);
                named = true;
            }
            Component::ParentDir => return None,
            Component::CurDir => {}
        }
    }
    Some(PathBuf::from(normalized))
}

fn find_entry_at(path: &Path) -> Option<PlaceholderEntry> {
    // find-first describes the final component without inspecting the target of a reparse
    // point. check named ancestors first so the query need not traverse such a point.
    let ancestors: Vec<_> = path
        .ancestors()
        .skip(1)
        .take_while(|ancestor| ancestor.file_name().is_some())
        .collect();
    for ancestor in ancestors.into_iter().rev() {
        let entry = find_entry(ancestor)?;
        if !entry.directory || entry.reparse || entry.evidence != Evidence::Unknown {
            return None;
        }
    }
    find_entry(path)
}

fn find_entry(path: &Path) -> Option<PlaceholderEntry> {
    let path = windows::wide_nul(path.as_os_str());
    if path[..path.len() - 1].contains(&0) {
        return None;
    }
    let mut data = WIN32_FIND_DATAW::default();
    // safety: the input is nul-terminated and the output has room for a WIN32_FIND_DATAW.
    let found = unsafe { FindFirstFileW(path.as_ptr(), &mut data) };
    if found == INVALID_HANDLE_VALUE {
        return None;
    }
    // safety: find-first returned a search handle we own.
    unsafe { FindClose(found) };
    let attributes = data.dwFileAttributes;
    let reparse = attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0;
    Some(PlaceholderEntry {
        evidence: placeholder_flags(attributes),
        directory: attributes & FILE_ATTRIBUTE_DIRECTORY != 0,
        skip: reparse
            && matches!(
                data.dwReserved0,
                IO_REPARSE_TAG_SYMLINK | IO_REPARSE_TAG_MOUNT_POINT
            ),
        reparse,
    })
}

#[cfg(test)]
fn placeholder_at(path: &Path) -> Evidence<Placeholder> {
    entry_at(path).map_or(Evidence::Unknown, |entry| entry.evidence)
}

pub(super) fn placeholder_flags(attributes: u32) -> Evidence<Placeholder> {
    let recall_on_open = attributes & FILE_ATTRIBUTE_RECALL_ON_OPEN != 0;
    let recall_on_data_access = attributes & FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS != 0;
    let offline = attributes & FILE_ATTRIBUTE_OFFLINE != 0;
    if recall_on_open || recall_on_data_access || offline {
        Evidence::reported(
            Placeholder::Windows {
                recall_on_open,
                recall_on_data_access,
                offline,
            },
            super::Source::FindAttributes,
        )
    } else {
        Evidence::Unknown
    }
}

#[cfg(test)]
mod tests;
