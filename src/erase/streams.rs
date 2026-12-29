//! windows named data streams, enumerated through the retained base file or directory.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io;
use std::mem::{offset_of, size_of_val};
use std::os::windows::ffi::OsStringExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::ptr;

use windows_sys::Win32::Foundation::{
    ERROR_HANDLE_EOF, ERROR_INSUFFICIENT_BUFFER, ERROR_MORE_DATA,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_STREAM_INFO, FileStreamInfo, GetFileInformationByHandleEx, GetVolumeInformationByHandleW,
};
use windows_sys::Win32::System::SystemServices::FILE_NAMED_STREAMS;

pub(super) use crate::paths::check_base_path;
use crate::platform::windows::file_id_of;

/// the unnamed main stream, as windows reports it.
const DEFAULT_STREAM: &str = "::$DATA";
/// what every stream name ends with.
const STREAM_SUFFIX: &str = ":$DATA";

/// UTF-16 code units of `text`, the form stream names come in.
fn utf16(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

pub(super) fn names(file: &File) -> io::Result<Vec<OsString>> {
    super::check_interrupted()?;
    let mut flags = 0;
    // safety: the file handle is live, flags is writable, and unused outputs are null.
    let ok = unsafe {
        GetVolumeInformationByHandleW(
            file.as_raw_handle(),
            ptr::null_mut(),
            0,
            ptr::null_mut(),
            ptr::null_mut(),
            &mut flags,
            ptr::null_mut(),
            0,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    if flags & FILE_NAMED_STREAMS == 0 {
        return Ok(Vec::new());
    }
    // file stream records require eight-byte alignment. cap the buffer and fail closed if
    // windows cannot return the entire list within it.
    let mut data = vec![0u64; 512];
    loop {
        super::check_interrupted()?;
        let bytes = size_of_val(data.as_slice());
        // safety: the handle is live, and the aligned, writable buffer holds bytes bytes.
        let ok = unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FileStreamInfo,
                data.as_mut_ptr().cast(),
                bytes as u32,
            )
        };
        if ok != 0 {
            // safety: the initialized vector holds bytes readable bytes for this borrow.
            let records = unsafe { std::slice::from_raw_parts(data.as_ptr().cast::<u8>(), bytes) };
            return parse_records(records);
        }
        let error = io::Error::last_os_error();
        match error.raw_os_error().map(|code| code as u32) {
            Some(ERROR_HANDLE_EOF) => return Ok(Vec::new()),
            Some(ERROR_MORE_DATA | ERROR_INSUFFICIENT_BUFFER) if bytes < 16 * 1024 * 1024 => {
                let words = data.len();
                data.try_reserve_exact(words).map_err(|_| {
                    io::Error::new(
                        io::ErrorKind::OutOfMemory,
                        "could not allocate the data stream information buffer",
                    )
                })?;
                data.resize(words * 2, 0);
                data.fill(0);
            }
            _ => return Err(error),
        }
    }
}

fn parse_records(mut records: &[u8]) -> io::Result<Vec<OsString>> {
    const HEADER: usize = offset_of!(FILE_STREAM_INFO, StreamName);
    // a filesystem may represent a lone unnamed stream with a zero-length name.
    if records.len() >= HEADER && records[..8] == [0; 8] {
        return Ok(Vec::new());
    }
    let invalid = || io::Error::other("invalid data stream information; the file is kept");
    let mut names = Vec::new();
    let default_stream = utf16(DEFAULT_STREAM);
    let suffix = utf16(STREAM_SUFFIX);
    let separators = utf16("/\\:");
    loop {
        super::check_interrupted()?;
        let (next, rest) = records.split_first_chunk::<4>().ok_or_else(invalid)?;
        let bytes = rest.first_chunk::<4>().ok_or_else(invalid)?;
        let next = u32::from_ne_bytes(*next) as usize;
        let bytes = u32::from_ne_bytes(*bytes) as usize;
        let end = HEADER.checked_add(bytes).ok_or_else(invalid)?;
        if !bytes.is_multiple_of(2)
            || (next != 0 && (next < end || !next.is_multiple_of(8) || next >= records.len()))
        {
            return Err(invalid());
        }
        let name: Vec<u16> = records
            .get(HEADER..end)
            .ok_or_else(invalid)?
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(u16::from_ne_bytes)
            .collect();
        if name != default_stream {
            // a named stream is `:name:$DATA`, and the name holds no path or stream separator.
            if name.len() < 8
                || name.first() != Some(&u16::from(b':'))
                || !name.ends_with(&suffix)
                || name[1..name.len().saturating_sub(suffix.len())]
                    .iter()
                    .any(|c| *c == 0 || separators.contains(c))
            {
                return Err(io::Error::other(
                    "unsupported data stream name; the file is kept",
                ));
            }
            names.push(OsString::from_wide(&name));
        }
        if next == 0 {
            break;
        }
        records = &records[next..];
    }
    names.sort();
    Ok(names)
}

/// a named stream is written before the main stream, so its failure cannot certify a full pass.
pub(super) fn named_error(name: &OsStr, err: io::Error) -> io::Error {
    let name = crate::ui::shown_str(&name.to_string_lossy());
    let message = format!("data stream {name}: {err}");
    super::stream_error(err, message)
}

/// opens all streams before any content is touched; a locked stream keeps the entire file.
pub(super) fn open_named(path: &Path, base: &File) -> io::Result<(Vec<OsString>, Vec<File>)> {
    check_base_path(path)?;
    let names = names(base)?;
    let expected = file_id_of(base)?;
    let mut files = Vec::new();
    for name in &names {
        super::check_interrupted()?;
        let mut stream_path = path.as_os_str().to_os_string();
        stream_path.push(name);
        let file =
            crate::platform::windows::open_for_erase(Path::new(&stream_path)).map_err(|err| {
                let message = format!(
                    "could not open data stream {}: {err}; the file is kept",
                    crate::ui::shown_str(&name.to_string_lossy())
                );
                super::stream_error(err, message)
            })?;
        if file_id_of(&file).map_err(|err| named_error(name, err))? != expected {
            let err = io::Error::other("belongs to a replaced file, refusing to overwrite it");
            return Err(named_error(name, err));
        }
        files.push(file);
    }
    super::check_interrupted()?;
    let current = crate::platform::windows::open_for_erase(path)?;
    if file_id_of(&current)? != expected {
        return Err(io::Error::other(
            "file changed during stream enumeration; refusing to overwrite it",
        ));
    }
    Ok((names, files))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Code;
    use proptest::prelude::*;

    fn append_record(records: &mut Vec<u8>, name: &str, last: bool) {
        const HEADER: usize = offset_of!(FILE_STREAM_INFO, StreamName);
        let start = records.len();
        let name_bytes = name.encode_utf16().count() * 2;
        let record_bytes = (HEADER + name_bytes).next_multiple_of(8);
        records.resize(start + HEADER, 0);
        if !last {
            records[start..start + 4].copy_from_slice(&(record_bytes as u32).to_ne_bytes());
        }
        records[start + 4..start + 8].copy_from_slice(&(name_bytes as u32).to_ne_bytes());
        for code in name.encode_utf16() {
            records.extend_from_slice(&code.to_ne_bytes());
        }
        records.resize(start + record_bytes, 0);
    }

    proptest! {
        #[test]
        fn stream_records_return_sorted_named_streams(
            names in proptest::collection::vec("[a-zA-Z0-9_é🦀]{1,16}", 0..9),
            extra_buffer in 0usize..64,
        ) {
            let mut records = Vec::new();
            append_record(&mut records, "::$DATA", names.is_empty());
            let mut expected = Vec::new();
            for (index, name) in names.iter().enumerate() {
                let name = format!(":{name}:$DATA");
                append_record(&mut records, &name, index + 1 == names.len());
                expected.push(OsString::from(name));
            }
            records.resize(records.len() + extra_buffer, 0);
            expected.sort();
            prop_assert_eq!(parse_records(&records).unwrap(), expected);
        }

        #[test]
        fn malformed_stream_records_are_rejected(
            name in "[a-z0-9]{1,16}",
            separator in prop::sample::select(vec!['/', '\\', ':', '\0']),
            odd_length in (0u32..32).prop_map(|n| n * 2 + 1),
        ) {
            let mut records = Vec::new();
            append_record(&mut records, &format!(":{name}{separator}:$DATA"), true);
            prop_assert!(parse_records(&records).is_err());

            records.clear();
            append_record(&mut records, &format!(":{name}:$DATA"), true);
            let end = offset_of!(FILE_STREAM_INFO, StreamName) + (name.len() + 7) * 2;
            prop_assert!(parse_records(&records[..end - 1]).is_err());
            records[..4].copy_from_slice(&8u32.to_ne_bytes());
            prop_assert!(parse_records(&records).is_err());
            records[..4].fill(0);
            records[4..8].copy_from_slice(&odd_length.to_ne_bytes());
            prop_assert!(parse_records(&records).is_err());
        }

        #[test]
        fn arbitrary_stream_record_bytes_do_not_panic(
            records in proptest::collection::vec(any::<u8>(), 0..512),
            names in proptest::collection::vec("[a-z0-9é]{1,12}", 1..6),
            index in any::<usize>(),
            byte in any::<u8>(),
        ) {
            let _ = parse_records(&records);
            let mut shaped = Vec::new();
            append_record(&mut shaped, "::$DATA", false);
            for (i, name) in names.iter().enumerate() {
                append_record(&mut shaped, &format!(":{name}:$DATA"), i + 1 == names.len());
            }
            let offset = index % shaped.len();
            shaped[offset] = byte;
            let _ = parse_records(&shaped);
        }
    }

    #[test]
    fn stream_name_constants_are_the_code_units_windows_reports() {
        assert_eq!(utf16(DEFAULT_STREAM), [58, 58, 36, 68, 65, 84, 65]);
        assert_eq!(utf16(STREAM_SUFFIX), [58, 36, 68, 65, 84, 65]);
    }

    #[test]
    fn truncated_and_overlapping_stream_records_are_refused() {
        const HEADER: usize = offset_of!(FILE_STREAM_INFO, StreamName);
        let mut record = [0; HEADER + 4];
        record[4..8].copy_from_slice(&6u32.to_ne_bytes());
        assert!(parse_records(&record).is_err());

        record[..4].copy_from_slice(&8u32.to_ne_bytes());
        record[4..8].copy_from_slice(&4u32.to_ne_bytes());
        assert!(parse_records(&record).is_err());
    }

    #[test]
    fn an_empty_stream_name_is_valid_only_as_the_single_record() {
        const HEADER: usize = offset_of!(FILE_STREAM_INFO, StreamName);
        const NEXT: usize = 40;
        let mut records = [0; NEXT + HEADER];
        assert!(parse_records(&records).unwrap().is_empty());

        let default = utf16(DEFAULT_STREAM);
        records[..4].copy_from_slice(&(NEXT as u32).to_ne_bytes());
        records[4..8].copy_from_slice(&((default.len() * 2) as u32).to_ne_bytes());
        for (offset, code) in default.into_iter().enumerate() {
            let start = HEADER + offset * 2;
            records[start..start + 2].copy_from_slice(&code.to_ne_bytes());
        }
        assert!(parse_records(&records).is_err());
    }

    #[test]
    fn named_stream_is_opened_as_the_same_file_and_kept_on_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file");
        std::fs::write(&path, b"main").unwrap();
        let stream = dir.path().join("file:secret");
        std::fs::write(&stream, b"secret").unwrap();
        let base = crate::platform::windows::open_for_erase(&path).unwrap();
        for code in [32, 33] {
            let err =
                crate::fault::with_failure("create_file", 1, code, || open_named(&path, &base))
                    .unwrap_err();
            let (cause, _, incomplete) = crate::erase::cause(&err);
            assert_eq!(cause.raw_os_error(), Some(code));
            assert!(incomplete);
            assert!(err.to_string().contains(":secret:"), "{err}");
            assert_eq!(Code::of_io(&err, Code::Io), Code::Locked);
        }
        let (names, files) = open_named(&path, &base).unwrap();
        assert_eq!(names, [OsString::from(":secret:$DATA")]);
        assert_eq!(files.len(), 1);
        assert_eq!(file_id_of(&base).unwrap(), file_id_of(&files[0]).unwrap());
        assert!(open_named(&stream, &base).is_err());
        assert_eq!(std::fs::read(&stream).unwrap(), b"secret");
    }

    #[test]
    fn stream_listing_follows_the_handle_after_a_rename() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("original");
        let moved = dir.path().join("moved");
        std::fs::write(&path, b"file").unwrap();
        std::fs::write(dir.path().join("original:retained"), b"stream").unwrap();
        let base = crate::platform::windows::open_for_erase(&path).unwrap();
        std::fs::rename(&path, &moved).unwrap();
        std::fs::write(&path, b"other file").unwrap();
        std::fs::write(dir.path().join("original:other"), b"other stream").unwrap();

        assert_eq!(names(&base).unwrap(), [OsString::from(":retained:$DATA")]);
    }

    #[test]
    fn stream_listing_grows_past_its_initial_buffer() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file");
        std::fs::write(&path, b"file").unwrap();
        let expected: Vec<_> = (0..128)
            .map(|index| {
                let name = format!("stream-{index:03}");
                std::fs::write(dir.path().join(format!("file:{name}")), b"stream").unwrap();
                OsString::from(format!(":{name}:$DATA"))
            })
            .collect();
        let base = crate::platform::windows::open_for_erase(&path).unwrap();
        assert_eq!(names(&base).unwrap(), expected);
    }
}
