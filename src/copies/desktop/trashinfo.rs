//! freedesktop trash specification, section 6. the caller bounds each info file.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

pub(super) struct Info {
    pub(super) path: PathBuf,
    pub(super) date: Option<String>,
}

pub(super) fn parse(bytes: &[u8], base: &Path) -> Result<Info, ()> {
    let mut lines = bytes.split_inclusive(|&byte| byte == b'\n').map(|line| {
        line.strip_suffix(b"\r\n")
            .or_else(|| line.strip_suffix(b"\n"))
            .unwrap_or(line)
    });
    if lines.next() != Some(b"[Trash Info]") {
        return Err(());
    }

    // the first occurrence wins, even when its value is malformed.
    let first = |key: &[u8]| lines.clone().find_map(|line| line.strip_prefix(key));
    let bytes = first(b"Path=").and_then(decode).ok_or(())?;
    let path = Path::new(OsStr::from_bytes(&bytes));
    if path.file_name().is_none() {
        return Err(());
    }
    let path = base.join(path);
    if !path.is_absolute() || path.components().any(|part| part == Component::ParentDir) {
        return Err(());
    }
    let date = first(b"DeletionDate=").and_then(local_date);
    Ok(Info { path, date })
}

fn decode(value: &[u8]) -> Option<Vec<u8>> {
    let mut decoded = Vec::with_capacity(value.len());
    let mut bytes = value.iter().copied();
    while let Some(byte) = bytes.next() {
        let byte = match byte {
            b'%' => {
                let high = char::from(bytes.next()?).to_digit(16)?;
                let low = char::from(bytes.next()?).to_digit(16)?;
                (high * 16 + low) as u8
            }
            b'\r' => return None,
            other => other,
        };
        if byte == 0 {
            return None;
        }
        decoded.push(byte);
    }
    Some(decoded)
}

fn local_date(value: &[u8]) -> Option<String> {
    // glib writes this placeholder when it cannot read the local time.
    if value == b"9999-12-31T23:59:59" || value.len() != 19 {
        return None;
    }
    if value[4] != b'-'
        || value[7] != b'-'
        || value[10] != b'T'
        || value[13] != b':'
        || value[16] != b':'
    {
        return None;
    }
    let number = |bytes: &[u8]| -> Option<u16> {
        if !bytes.iter().all(u8::is_ascii_digit) {
            return None;
        }
        std::str::from_utf8(bytes).ok()?.parse().ok()
    };
    let year = number(&value[..4])?;
    let month = number(&value[5..7])?;
    let day = number(&value[8..10])?;
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let days = match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return None,
    };
    if year == 0
        || !(1..=days).contains(&day)
        || number(&value[11..13])? > 23
        || number(&value[14..16])? > 59
        || number(&value[17..])? > 59
    {
        return None;
    }
    Some(std::str::from_utf8(&value[..10]).ok()?.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absolute_path_preserves_bytes_and_decodes_escapes_once() {
        let bytes = b"[Trash Info]\nPath=/tmp/a%20b+%0A%0d%ff\xfe%252F%3D%20\n";
        let info = parse(bytes, Path::new("/home/test/.local/share")).unwrap();
        assert_eq!(
            info.path.as_os_str().as_bytes(),
            b"/tmp/a b+\n\r\xff\xfe%2F= "
        );
        assert_eq!(info.date, None);
    }

    #[test]
    fn every_escaped_nonzero_byte_round_trips() {
        for byte in 1..=u8::MAX {
            let bytes = format!("[Trash Info]\nPath=a%{byte:02x}b");
            let info = parse(bytes.as_bytes(), Path::new("/")).unwrap();
            assert_eq!(info.path.as_os_str().as_bytes(), [b'/', b'a', byte, b'b']);
        }
    }

    #[test]
    fn relative_path_uses_the_trash_base_and_the_first_exact_keys() {
        let bytes = b"[Trash Info]\r\npath=wrong\r\n#Path=wrong\r\n\
                      DeletionDate=2000-02-29T23:59:59\r\nother=\xff\r\n\
                      Path=dir%2Ffile\r\nPath=/other\r\nDeletionDate=2025-01-02T03:04:05";
        let info = parse(bytes, Path::new("/mnt/data")).unwrap();
        assert_eq!(info.path, Path::new("/mnt/data/dir/file"));
        assert_eq!(info.date.as_deref(), Some("2000-02-29"));
    }

    #[test]
    fn a_bad_first_value_cannot_be_replaced() {
        let bytes = b"[Trash Info]\nPath=%\nPath=/other\n";
        assert!(parse(bytes, Path::new("/data")).is_err());
        let bytes = b"[Trash Info]\nDeletionDate=\nDeletionDate=2025-01-02T03:04:05\nPath=file";
        let info = parse(bytes, Path::new("/data")).unwrap();
        assert_eq!(info.path, Path::new("/data/file"));
        assert_eq!(info.date, None);
    }

    #[test]
    fn missing_header_or_path_cannot_identify_a_copy() {
        for bytes in [
            &b"Path=file"[..],
            b"\n[Trash Info]\nPath=file",
            b"[Trash info]\nPath=file",
            b"[Trash Info]\n Path=file\nPath =file",
        ] {
            assert!(parse(bytes, Path::new("/data")).is_err());
        }
    }

    #[test]
    fn rejects_empty_names_invalid_escapes_and_parent_components_after_decoding() {
        for path in [
            "",
            ".",
            "/",
            "../file",
            "dir/.%2E/file",
            "/tmp/%2e%2e%2ffile",
            "file\0name",
            "file%00",
            "file\rname",
            "file%",
            "file%a",
            "file%0x",
            "file%+1",
        ] {
            let bytes = format!("[Trash Info]\nPath={path}");
            assert!(
                parse(bytes.as_bytes(), Path::new("/data")).is_err(),
                "{path:?}"
            );
        }
    }

    #[test]
    fn unreliable_dates_leave_the_path_intact() {
        for date in [
            "9999-12-31T23:59:59",
            "0000-01-01T00:00:00",
            "1900-02-29T00:00:00",
            "2024-04-31T00:00:00",
            "2024-13-01T00:00:00",
            "2024-01-00T00:00:00",
            "2024-01-01T24:00:00",
            "2024-01-01T00:60:00",
            "2024-01-01T00:00:60",
            "2024-01-01T00:00:+1",
            "2024-01-01T00:00:00Z",
            "2024-01-01",
        ] {
            let bytes = format!("[Trash Info]\nPath=/file\nDeletionDate={date}");
            let info = parse(bytes.as_bytes(), Path::new("/data")).unwrap();
            assert_eq!(info.path, Path::new("/file"));
            assert_eq!(info.date, None, "{date}");
        }
    }
}
