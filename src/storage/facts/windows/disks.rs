use std::collections::BTreeSet;
use std::fs::{File, OpenOptions};
use std::mem::{offset_of, size_of};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::ptr;

use windows_sys::Win32::Storage::FileSystem::{
    BusTypeFileBackedVirtual, BusTypeNvme, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS,
};
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::System::Ioctl::{
    DEVICE_SEEK_PENALTY_DESCRIPTOR, DISK_EXTENT, IOCTL_STORAGE_QUERY_PROPERTY,
    PropertyStandardQuery, STORAGE_DESCRIPTOR_HEADER, STORAGE_DEVICE_DESCRIPTOR,
    STORAGE_PROPERTY_ID, STORAGE_PROPERTY_QUERY, StorageDeviceProperty,
    StorageDeviceSeekPenaltyProperty, VOLUME_DISK_EXTENTS,
};

use super::super::{Evidence, Source};

const MAX_EXTENTS: usize = 128;
const MAX_DESCRIPTOR: usize = 64 * 1024;

#[repr(C)]
struct Extents {
    count: u32,
    extents: [DISK_EXTENT; MAX_EXTENTS],
}

/// what the disks under one volume report.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct DiskFacts {
    pub(super) solid_state: Evidence<()>,
    pub(super) seek_penalty: Evidence<bool>,
    /// every disk is a mounted virtual disk file (vhd or vhdx).
    pub(super) file_backed: bool,
}

pub(super) fn facts(guid: &str) -> Option<DiskFacts> {
    let volume = open_query_only(guid)?;
    let disks = volume_disks(&volume)?;
    let reports: Vec<_> = disks
        .into_iter()
        .map(|disk| {
            let Some(file) = open_query_only(&format!(r"\\.\PhysicalDrive{disk}")) else {
                return (None, None);
            };
            let bus = storage_property(&file, StorageDeviceProperty)
                .as_deref()
                .and_then(bus_type);
            let seek = storage_property(&file, StorageDeviceSeekPenaltyProperty)
                .as_deref()
                .and_then(seek_penalty);
            (bus, seek)
        })
        .collect();
    let file_backed = all_file_backed(reports.iter().map(|(bus, _)| *bus));
    let (solid_state, seek_penalty) = agreed_facts(reports.into_iter());
    Some(DiskFacts {
        solid_state,
        seek_penalty,
        file_backed,
    })
}

/// true when there is a disk and every disk reports the file-backed virtual bus; an unread bus
/// is not one.
fn all_file_backed(buses: impl Iterator<Item = Option<i32>>) -> bool {
    let mut any = false;
    for bus in buses {
        if bus != Some(BusTypeFileBackedVirtual) {
            return false;
        }
        any = true;
    }
    any
}

fn open_query_only(path: &str) -> Option<File> {
    OpenOptions::new()
        .access_mode(0)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .open(path)
        .ok()
}

fn volume_disks(file: &File) -> Option<BTreeSet<u32>> {
    let mut output = Extents {
        count: 0,
        extents: [DISK_EXTENT::default(); MAX_EXTENTS],
    };
    let mut len = 0;
    // safety: the live file is a volume handle and output is an aligned writable
    // buffer laid out as VOLUME_DISK_EXTENTS with capacity for MAX_EXTENTS entries.
    let ok = unsafe {
        DeviceIoControl(
            file.as_raw_handle(),
            IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS,
            ptr::null(),
            0,
            ptr::from_mut(&mut output).cast(),
            size_of::<Extents>() as u32,
            &mut len,
            ptr::null_mut(),
        )
    };
    (ok != 0)
        .then(|| disk_numbers(&output, len as usize))
        .flatten()
}

fn disk_numbers(output: &Extents, len: usize) -> Option<BTreeSet<u32>> {
    let count = output.count as usize;
    let required = offset_of!(VOLUME_DISK_EXTENTS, Extents)
        .checked_add(count.checked_mul(size_of::<DISK_EXTENT>())?)?;
    if required > len || count == 0 {
        return None;
    }
    output
        .extents
        .get(..count)?
        .iter()
        .map(|extent| {
            (extent.StartingOffset >= 0 && extent.ExtentLength > 0).then_some(extent.DiskNumber)
        })
        .collect()
}

fn storage_property(file: &File, property: STORAGE_PROPERTY_ID) -> Option<Vec<u8>> {
    let query = STORAGE_PROPERTY_QUERY {
        PropertyId: property,
        QueryType: PropertyStandardQuery,
        AdditionalParameters: [0],
    };
    let mut header = [0u8; size_of::<STORAGE_DESCRIPTOR_HEADER>()];
    if query_property(file, &query, &mut header)? != header.len() {
        return None;
    }
    let size = uint_at(&header, offset_of!(STORAGE_DESCRIPTOR_HEADER, Size))? as usize;
    if !(header.len()..=MAX_DESCRIPTOR).contains(&size) {
        return None;
    }
    let mut output = vec![0; size];
    let read = query_property(file, &query, &mut output)?;
    output.truncate(read);
    Some(output)
}

fn query_property(file: &File, query: &STORAGE_PROPERTY_QUERY, out: &mut [u8]) -> Option<usize> {
    let mut len = 0;
    // safety: query and out are live for this synchronous call, with valid lengths.
    let ok = unsafe {
        DeviceIoControl(
            file.as_raw_handle(),
            IOCTL_STORAGE_QUERY_PROPERTY,
            ptr::from_ref(query).cast(),
            size_of::<STORAGE_PROPERTY_QUERY>() as u32,
            out.as_mut_ptr().cast(),
            out.len().try_into().ok()?,
            &mut len,
            ptr::null_mut(),
        )
    };
    (ok != 0 && len as usize <= out.len()).then_some(len as usize)
}

fn uint_at(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

fn descriptor_has(bytes: &[u8], end: usize) -> bool {
    let version = uint_at(bytes, offset_of!(STORAGE_DESCRIPTOR_HEADER, Version));
    let size = uint_at(bytes, offset_of!(STORAGE_DESCRIPTOR_HEADER, Size));
    version.is_some_and(|value| value as usize >= end)
        && size.is_some_and(|value| (end..=bytes.len()).contains(&(value as usize)))
}

fn bus_type(bytes: &[u8]) -> Option<i32> {
    let offset = offset_of!(STORAGE_DEVICE_DESCRIPTOR, BusType);
    if !descriptor_has(bytes, offset + 4) {
        return None;
    }
    i32::try_from(uint_at(bytes, offset)?).ok()
}

fn seek_penalty(bytes: &[u8]) -> Option<bool> {
    let offset = offset_of!(DEVICE_SEEK_PENALTY_DESCRIPTOR, IncursSeekPenalty);
    if !descriptor_has(bytes, offset + 1) {
        return None;
    }
    match bytes[offset] {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

fn agreed_facts(
    mut reports: impl Iterator<Item = (Option<i32>, Option<bool>)>,
) -> (Evidence<()>, Evidence<bool>) {
    let Some((first_bus, first_seek)) = reports.next() else {
        return (Evidence::Unknown, Evidence::Unknown);
    };
    let (mut nvme, mut seek) = (first_bus == Some(BusTypeNvme), first_seek);
    for (bus, reported_seek) in reports {
        nvme &= bus == Some(BusTypeNvme);
        if seek != reported_seek {
            seek = None;
        }
    }
    (
        if nvme {
            Evidence::reported((), Source::NvmeBus)
        } else {
            Evidence::Unknown
        },
        seek.map_or(Evidence::Unknown, |value| {
            Evidence::reported(value, Source::SeekPenaltyDescriptor)
        }),
    )
}

#[cfg(test)]
mod tests;
