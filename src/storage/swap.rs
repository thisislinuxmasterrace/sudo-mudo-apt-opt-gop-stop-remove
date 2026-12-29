//! where the system pages memory out, as it reports it: a fact for the details, never a check of
//! what the swap or a hibernation image holds. a swap area that is encrypted, or in ram, still may
//! hold the data while the system runs.

#[cfg(target_os = "linux")]
use std::path::{Path, PathBuf};

/// the swap areas and hibernation of the running system, worded for the details; `None` when the
/// system's own report could not be read.
#[cfg(target_os = "linux")]
pub(crate) fn report() -> Option<String> {
    let swaps = std::fs::read("/proc/swaps").ok()?;
    let resume = std::fs::read_to_string("/sys/power/resume").ok();
    Some(word(&areas(&swaps, device_kind), resume.as_deref()))
}

/// the size in use and the encryption that `vm.swapusage` reports.
#[cfg(target_os = "macos")]
pub(crate) fn report() -> Option<String> {
    let mut usage = std::mem::MaybeUninit::<libc::xsw_usage>::uninit();
    let mut size = std::mem::size_of::<libc::xsw_usage>();
    // safety: the name is a nul-terminated string and the buffer holds a whole xsw_usage, whose
    // size is passed in `size`; sysctlbyname writes at most that much.
    let result = unsafe {
        libc::sysctlbyname(
            c"vm.swapusage".as_ptr(),
            usage.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if result != 0 || size != std::mem::size_of::<libc::xsw_usage>() {
        return None;
    }
    // safety: sysctlbyname returned 0 and wrote the whole struct.
    let usage = unsafe { usage.assume_init() };
    Some(macos_usage(usage.xsu_used, usage.xsu_encrypted != 0))
}

#[cfg(any(target_os = "macos", test))]
fn macos_usage(used: u64, encrypted: bool) -> String {
    let encryption = if encrypted {
        "marks swap as encrypted"
    } else {
        "does not mark swap as encrypted"
    };
    let mut report = format!(
        "swap: vm.swapusage reports {} in use and {encryption}",
        crate::preview::human_bytes(used)
    );
    if used > 0 {
        report.push_str(". swap may hold an open file's contents");
    }
    report
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(crate) fn report() -> Option<String> {
    None
}

/// what a linux swap area is, as reported by `/proc/swaps` and sysfs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg(target_os = "linux")]
enum Kind {
    /// a zram device that reports no backing device.
    Ram,
    RamBacked,
    RamBackingUnknown,
    /// a device-mapper device whose uuid says dm-crypt.
    Encrypted,
    /// a regular file.
    File,
    /// a partition or any other device.
    Device,
    Unknown,
}

/// a swap file may be outside this mount namespace. the kernel gives its type even then.
#[cfg(target_os = "linux")]
fn areas(table: &[u8], device_kind: impl Fn(&Path) -> Kind) -> Vec<(PathBuf, Kind)> {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    table
        .split(|&byte| byte == b'\n')
        .skip(1)
        .filter_map(|line| {
            let mut fields = line
                .split(|&byte| matches!(byte, b' ' | b'\t'))
                .filter(|field| !field.is_empty());
            let name = crate::erase::unescape_mountinfo(fields.next()?);
            let path = PathBuf::from(OsString::from_vec(name));
            let kind = match fields.next() {
                Some(b"file") => Kind::File,
                Some(b"partition") => device_kind(&path),
                _ => Kind::Unknown,
            };
            Some((path, kind))
        })
        .collect()
}

#[cfg(target_os = "linux")]
fn device_kind(path: &Path) -> Kind {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};

    let Ok(meta) = std::fs::metadata(path) else {
        return Kind::Device;
    };
    if !meta.file_type().is_block_device() {
        return Kind::Device;
    }
    // a block node can have any name. look up the kernel name by device number.
    let dev = meta.rdev();
    let sys = format!("/sys/dev/block/{}:{}", libc::major(dev), libc::minor(dev));
    let Ok(block) = std::fs::canonicalize(sys) else {
        return Kind::Device;
    };
    if let Some(name) = block.file_name().and_then(|name| name.to_str())
        && name.starts_with("zram")
    {
        let backing = std::fs::read_to_string(block.join("backing_dev")).ok();
        return zram_kind(backing.as_deref());
    }
    if std::fs::read_to_string(block.join("dm/uuid"))
        .is_ok_and(|uuid| super::crypt::is_encrypting_uuid(&uuid))
    {
        return Kind::Encrypted;
    }
    Kind::Device
}

#[cfg(target_os = "linux")]
fn zram_kind(backing: Option<&str>) -> Kind {
    match backing.map(str::trim) {
        Some("none") => Kind::Ram,
        None | Some("") => Kind::RamBackingUnknown,
        Some(_) => Kind::RamBacked,
    }
}

/// `swap: memory, ... may be paged out to /swap.img (a file), /dev/zram0 (compressed in ram); no
/// hibernation device set`.
#[cfg(target_os = "linux")]
fn word(areas: &[(PathBuf, Kind)], resume: Option<&str>) -> String {
    let swap = if areas.is_empty() {
        "swap: none".to_owned()
    } else {
        let listed: Vec<String> = areas
            .iter()
            .map(|(area, kind)| {
                let what = match kind {
                    Kind::Ram => "compressed in ram",
                    Kind::RamBacked => "compressed in ram, may write to a backing device",
                    Kind::RamBackingUnknown => "compressed in ram, backing device unknown",
                    Kind::Encrypted => "on dm-crypt",
                    Kind::File => "a file",
                    Kind::Device => "a device",
                    Kind::Unknown => "type unknown",
                };
                format!("{} ({what})", crate::ui::shown(area))
            })
            .collect();
        format!(
            "swap: memory, an open file's contents included, may be paged out to {}",
            listed.join(", ")
        )
    };
    let device = resume.and_then(|text| {
        let (major, minor) = text.trim().split_once(':')?;
        Some((major.parse::<u32>().ok()?, minor.parse::<u32>().ok()?))
    });
    let hibernation = match device {
        Some((0, 0)) => "no hibernation device set".to_owned(),
        Some((major, minor)) => {
            format!("hibernation resume device set to {major}:{minor} (major:minor)")
        }
        None => "could not read the hibernation resume device".to_owned(),
    };
    format!("{swap}; {hibernation}")
}

#[test]
fn macos_reports_the_swap_flag_and_only_describes_contents_when_swap_is_in_use() {
    assert_eq!(
        macos_usage(0, false),
        "swap: vm.swapusage reports 0 bytes in use and does not mark swap as encrypted"
    );
    assert_eq!(
        macos_usage(1024, true),
        "swap: vm.swapusage reports 1.0 kib in use and marks swap as encrypted. swap may hold an open file's contents"
    );
    assert!(macos_usage(1024, false).contains("does not mark swap as encrypted"));
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStrExt;

    #[test]
    fn swap_files_need_no_lookup_and_paths_keep_their_bytes() {
        let table = b"Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n\
            /swap.img                               file\t\t4001788\t\t0\t\t-1\n\
            /dev/swap\xff                            partition\t7922304\t\t422036\t\t100\n\
            /var/my\\040swap\\011\xff file\t\t1024\t\t0\t\t-2\n\
            /other unrecognized\t\t1024\t\t0\t\t-3\n";
        let listed = areas(table, |path| {
            assert_eq!(path.as_os_str().as_bytes(), b"/dev/swap\xff");
            Kind::Encrypted
        });
        assert_eq!(listed.len(), 4);
        assert_eq!(listed[0], (PathBuf::from("/swap.img"), Kind::File));
        assert_eq!(listed[1].1, Kind::Encrypted);
        assert_eq!(listed[2].0.as_os_str().as_bytes(), b"/var/my swap\t\xff");
        assert_eq!(listed[2].1, Kind::File);
        assert_eq!(listed[3].1, Kind::Unknown);
        assert!(word(&listed, None).contains("/var/my swap\\t\u{fffd} (a file)"));
    }

    #[test]
    fn unreadable_zram_backing_differs_from_none() {
        assert_eq!(zram_kind(Some("none\n")), Kind::Ram);
        assert_eq!(zram_kind(Some("/dev/sdb1\n")), Kind::RamBacked);
        assert_eq!(zram_kind(Some("\n")), Kind::RamBackingUnknown);
        assert_eq!(zram_kind(None), Kind::RamBackingUnknown);
    }

    #[test]
    fn the_swap_areas_and_hibernation_are_worded_as_the_system_reports_them() {
        let listed = [
            (PathBuf::from("/swap.img"), Kind::File),
            (PathBuf::from("/dev/zram0"), Kind::Ram),
            (PathBuf::from("/dev/zram1"), Kind::RamBacked),
            (PathBuf::from("/dev/zram2"), Kind::RamBackingUnknown),
            (PathBuf::from("/dev/dm-1"), Kind::Encrypted),
            (PathBuf::from("/dev/sda3"), Kind::Device),
        ];
        assert_eq!(
            word(&listed, Some("0:0\n")),
            "swap: memory, an open file's contents included, may be paged out to /swap.img (a file), /dev/zram0 (compressed in ram), /dev/zram1 (compressed in ram, may write to a backing device), /dev/zram2 (compressed in ram, backing device unknown), /dev/dm-1 (on dm-crypt), /dev/sda3 (a device); no hibernation device set"
        );
        assert_eq!(
            word(&[], Some("8:3")),
            "swap: none; hibernation resume device set to 8:3 (major:minor)"
        );
        for unavailable in [None, Some(""), Some("8:3\nforged text")] {
            assert_eq!(
                word(&[], unavailable),
                "swap: none; could not read the hibernation resume device"
            );
        }
    }
}
