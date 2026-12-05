//! where the system pages memory out, as it reports it: a fact for the details, never a check of
//! what the swap or a hibernation image holds. a swap area that is encrypted, or in ram, still may
//! hold the data while the system runs.

/// the swap areas and hibernation of the running system, worded for the details; `None` when the
/// system's own report could not be read.
#[cfg(target_os = "linux")]
pub(crate) fn report() -> Option<String> {
    let swaps = std::fs::read("/proc/swaps").ok()?;
    let resume = std::fs::read_to_string("/sys/power/resume").ok();
    Some(word(
        &areas(&swaps)
            .iter()
            .map(|area| (area.clone(), kind_of(area)))
            .collect::<Vec<_>>(),
        resume.as_deref(),
    ))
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
    Some(format!(
        "swap: {} of memory paged out{}, as the system reports it; an open file's contents may be among it",
        crate::preview::human_bytes(usage.xsu_used),
        if usage.xsu_encrypted != 0 {
            ", encrypted"
        } else {
            ""
        }
    ))
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(crate) fn report() -> Option<String> {
    None
}

/// what a linux swap area is, read from sysfs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg(target_os = "linux")]
enum Kind {
    /// a zram device that writes nothing to a disk.
    Ram,
    /// a zram device with a backing device, which pages can be written back to.
    RamWrittenBack,
    /// a device-mapper device whose uuid says dm-crypt.
    Encrypted,
    /// a regular file.
    File,
    /// a partition or any other device.
    Device,
}

/// the sources of `/proc/swaps`, without its header line.
#[cfg(target_os = "linux")]
fn areas(table: &[u8]) -> Vec<String> {
    table
        .split(|&byte| byte == b'\n')
        .skip(1)
        .filter_map(|line| {
            line.split(|byte| byte.is_ascii_whitespace())
                .find(|field| !field.is_empty())
        })
        .map(|name| String::from_utf8_lossy(&crate::erase::unescape_mountinfo(name)).into_owned())
        .collect()
}

#[cfg(target_os = "linux")]
fn kind_of(area: &str) -> Kind {
    use std::path::Path;

    let path = Path::new(area);
    let Ok(meta) = std::fs::metadata(path) else {
        return Kind::Device;
    };
    if meta.is_file() {
        return Kind::File;
    }
    let Some(name) = std::fs::canonicalize(path).ok().and_then(|real| {
        real.file_name()
            .map(|name| name.to_string_lossy().into_owned())
    }) else {
        return Kind::Device;
    };
    let block = Path::new("/sys/block").join(&name);
    let read = |file: &str| {
        std::fs::read_to_string(block.join(file))
            .ok()
            .map(|text| text.trim().to_owned())
    };
    if name.starts_with("zram") {
        return match read("backing_dev").as_deref() {
            None | Some("none" | "") => Kind::Ram,
            Some(_) => Kind::RamWrittenBack,
        };
    }
    if read("dm/uuid").is_some_and(|uuid| uuid.starts_with("CRYPT-")) {
        return Kind::Encrypted;
    }
    Kind::Device
}

/// `swap: memory, ... may be paged out to /swap.img (a file), /dev/zram0 (compressed in ram); no
/// hibernation device set`.
#[cfg(target_os = "linux")]
fn word(areas: &[(String, Kind)], resume: Option<&str>) -> String {
    let swap = if areas.is_empty() {
        "swap: none".to_owned()
    } else {
        let listed: Vec<String> = areas
            .iter()
            .map(|(area, kind)| {
                let what = match kind {
                    Kind::Ram => "compressed in ram",
                    Kind::RamWrittenBack => "compressed in ram, and written back to a disk",
                    Kind::Encrypted => "on dm-crypt",
                    Kind::File => "a file",
                    Kind::Device => "a device",
                };
                format!("{} ({what})", crate::ui::shown_str(area))
            })
            .collect();
        format!(
            "swap: memory, an open file's contents included, may be paged out to {}",
            listed.join(", ")
        )
    };
    let hibernation = match resume.map(str::trim) {
        Some("0:0") => "no hibernation device set".to_owned(),
        Some(device) if !device.is_empty() => {
            format!("hibernation writes all memory to device {device} (major:minor)")
        }
        _ => "hibernation not read".to_owned(),
    };
    format!("{swap}; {hibernation}")
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn the_swap_areas_and_hibernation_are_worded_as_the_system_reports_them() {
        let table = b"Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n\
            /swap.img                               file\t\t4001788\t\t0\t\t-1\n\
            /dev/zram0                              partition\t7922304\t\t422036\t\t100\n\
            /var/my\\040swap file\t\t1024\t\t0\t\t-2\n";
        assert_eq!(areas(table), ["/swap.img", "/dev/zram0", "/var/my swap"]);
        let listed = [
            ("/swap.img".to_owned(), Kind::File),
            ("/dev/zram0".to_owned(), Kind::Ram),
            ("/dev/zram1".to_owned(), Kind::RamWrittenBack),
            ("/dev/dm-1".to_owned(), Kind::Encrypted),
            ("/dev/sda3".to_owned(), Kind::Device),
        ];
        assert_eq!(
            word(&listed, Some("0:0\n")),
            "swap: memory, an open file's contents included, may be paged out to /swap.img (a file), /dev/zram0 (compressed in ram), /dev/zram1 (compressed in ram, and written back to a disk), /dev/dm-1 (on dm-crypt), /dev/sda3 (a device); no hibernation device set"
        );
        assert_eq!(
            word(&[], Some("8:3")),
            "swap: none; hibernation writes all memory to device 8:3 (major:minor)"
        );
        assert_eq!(word(&[], None), "swap: none; hibernation not read");
    }
}
