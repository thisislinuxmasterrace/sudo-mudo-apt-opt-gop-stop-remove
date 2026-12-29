//! paths given to the tool: the list read with `--files-from` and the normal form of every path.

use std::fs;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

/// how the source of `--files-from` is named in messages: `-` is stdin.
pub fn list_label(source: &Path) -> String {
    if source.as_os_str() == "-" {
        "stdin".to_owned()
    } else {
        crate::ui::shown(source)
    }
}

/// a target as a reader recognizes it wherever the command ran: a relative path is made absolute,
/// links are not resolved. a rooted path stays as given: on windows `absolute` would add the
/// current drive to `\dir`, a drive nobody named.
pub(crate) fn absolute_as_given(path: &Path) -> PathBuf {
    if path.has_root() {
        return path.to_path_buf();
    }
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

/// reads the paths of `--files-from`: one per line, or one per nul byte with `--null`. entries are
/// taken as they are, so spaces stay in the path. one `\r` at the end of every line is dropped, the last
/// line included, so crlf lists work; with `--null` nothing is dropped. empty entries are skipped.
pub fn read_paths(source: &Path, null: bool) -> Result<Vec<PathBuf>, String> {
    let label = list_label(source);
    let bytes = if source.as_os_str() == "-" {
        let mut bytes = Vec::new();
        io::stdin().read_to_end(&mut bytes).map(|_| bytes)
    } else {
        fs::read(source)
    }
    .map_err(|err| format!("{label}: could not read the list of paths: {err}"))?;
    parse_paths(&bytes, null, &label)
}

fn parse_paths(bytes: &[u8], null: bool, label: &str) -> Result<Vec<PathBuf>, String> {
    let separator = if null { b'\0' } else { b'\n' };
    bytes
        .split(|&byte| byte == separator)
        // one rule for every line, the last one too, whether or not it ends in `\n`.
        .map(|entry| {
            if null {
                entry
            } else {
                entry.strip_suffix(b"\r").unwrap_or(entry)
            }
        })
        .filter(|entry| !entry.is_empty())
        .map(|entry| path_from_bytes(entry).map_err(|err| format!("{label}: {err}")))
        .collect()
}

#[cfg(unix)]
fn path_from_bytes(bytes: &[u8]) -> Result<PathBuf, String> {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    Ok(PathBuf::from(OsStr::from_bytes(bytes)))
}

#[cfg(not(unix))]
fn path_from_bytes(bytes: &[u8]) -> Result<PathBuf, String> {
    std::str::from_utf8(bytes).map(PathBuf::from).map_err(|_| {
        format!(
            "a path is not valid utf-8: {}",
            String::from_utf8_lossy(bytes)
        )
    })
}

/// one target per normalized name, in input order. a double leading slash
/// on linux lets the desktop check look up both thumbnail uris for the name.
pub(crate) fn unique(given: &[PathBuf]) -> Vec<PathBuf> {
    use std::collections::hash_map::{Entry, HashMap};

    let mut seen = HashMap::new();
    let mut paths = Vec::new();
    for path in given {
        let path = normalize(path);
        match seen.entry(path.clone()) {
            Entry::Vacant(slot) => {
                slot.insert(paths.len());
                paths.push(path);
            }
            #[cfg(target_os = "linux")]
            Entry::Occupied(slot) if path.as_os_str().as_encoded_bytes().starts_with(b"//") => {
                paths[*slot.get()] = path;
            }
            Entry::Occupied(_) => {}
        }
    }
    paths
}

/// only the drive prefix may contain a colon. check the original spelling, including unc shares.
#[cfg(windows)]
pub(crate) fn check_base_path(path: &Path) -> io::Result<()> {
    use std::path::Prefix;

    for part in path.components() {
        if let Component::Prefix(prefix) = part {
            match prefix.kind() {
                Prefix::Disk(_) | Prefix::VerbatimDisk(_) => continue,
                Prefix::DeviceNS(name) => {
                    if matches!(name.as_encoded_bytes(), [drive, b':'] if drive.is_ascii_alphabetic())
                    {
                        continue;
                    }
                }
                _ => {}
            }
        }
        if part.as_os_str().as_encoded_bytes().contains(&b':') {
            return Err(io::Error::other(
                "name the base file, not an individual data stream",
            ));
        }
    }
    Ok(())
}

#[cfg(windows)]
fn normalized_components(path: &Path) -> PathBuf {
    use std::ffi::OsString;
    use std::path::Prefix;

    // a stream name such as x:notes must never become a drive-relative path.
    if check_base_path(path).is_err() {
        return path.to_path_buf();
    }
    // a partial unc name must not lose a slash and become rooted on the current drive.
    let raw = path.as_os_str().as_encoded_bytes();
    if matches!(raw, [b'\\' | b'/', b'\\' | b'/', ..])
        && !matches!(path.components().next(), Some(Component::Prefix(_)))
    {
        return path.to_path_buf();
    }
    // appending to a PathBuf would parse each component as a new path and could reset its prefix.
    let mut name = OsString::new();
    let mut separator = false;
    for part in path.components() {
        match part {
            Component::Prefix(prefix) => {
                // the implicit root of a device or a bare unc share adds no separator.
                if matches!(prefix.kind(), Prefix::DeviceNS(_))
                    || prefix.as_os_str() == path.as_os_str()
                {
                    return path.to_path_buf();
                }
                // trim trailing separators on a verbatim link without resolving any dot steps.
                if !matches!(prefix.kind(), Prefix::Disk(_) | Prefix::UNC(..)) {
                    return path.components().as_path().to_path_buf();
                }
            }
            Component::CurDir => continue,
            _ => {}
        }
        if separator {
            name.push(r"\");
        }
        name.push(part.as_os_str());
        separator = matches!(part, Component::Normal(_) | Component::ParentDir);
    }
    name.into()
}

/// drops `.` components, so `./a` and `a` are the same path. a path made only of `.` stays `.`,
/// while the empty path stays empty: it must be refused, not turned into the current directory.
pub fn normalize(path: &Path) -> PathBuf {
    #[cfg(windows)]
    let normalized = normalized_components(path);
    #[cfg(not(windows))]
    let normalized: PathBuf = path
        .components()
        .filter(|component| !matches!(component, Component::CurDir))
        .collect();
    if normalized.as_os_str().is_empty() && !path.as_os_str().is_empty() {
        return PathBuf::from(".");
    }
    // gio uses a distinct thumbnail uri for exactly two leading slashes.
    // keep the spelling of named entries without changing the root itself.
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::ffi::OsStrExt;
        let raw = path.as_os_str().as_bytes();
        if raw.starts_with(b"//") && !raw.starts_with(b"///") && normalized.parent().is_some() {
            let mut exact = std::ffi::OsString::from("/");
            exact.push(normalized);
            return exact.into();
        }
    }
    normalized
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn path_lists_round_trip_with_their_delimiter(
            paths in prop::collection::vec("[a-zA-Z0-9 /_.-]{1,40}", 0..32),
            nul in any::<bool>(),
            trailing in any::<bool>(),
        ) {
            let mut bytes = Vec::new();
            let mut expected = Vec::new();
            for (index, path) in paths.into_iter().enumerate() {
                if index != 0 {
                    bytes.extend_from_slice(if nul { b"\0\0" } else { b"\r\n\n" });
                }
                let path = if nul { format!("{path}\r\n") } else { path };
                bytes.extend_from_slice(path.as_bytes());
                expected.push(PathBuf::from(path));
            }
            if trailing {
                bytes.extend_from_slice(if nul { b"\0" } else { b"\r\n" });
            }
            prop_assert_eq!(parse_paths(&bytes, nul, "list").unwrap(), expected);
        }

        #[test]
        fn arbitrary_list_bytes_produce_at_most_one_path_per_entry(
            bytes in prop::collection::vec(any::<u8>(), 0..1024),
            nul in any::<bool>(),
        ) {
            let separator = if nul { 0 } else { b'\n' };
            let entries = bytes.iter().filter(|&&byte| byte == separator).count() + 1;
            if let Ok(paths) = parse_paths(&bytes, nul, "list") {
                prop_assert!(paths.len() <= entries);
                prop_assert!(paths.iter().all(|path| !path.as_os_str().is_empty()));
            }
        }
    }

    #[test]
    fn newline_mode_drops_one_cr_at_the_end_of_every_line() {
        let paths = |bytes: &[u8], null| parse_paths(bytes, null, "list").unwrap();
        assert_eq!(
            paths(b"a\r\nb\r\r\nc\r", false),
            [PathBuf::from("a"), PathBuf::from("b\r"), PathBuf::from("c")]
        );
        assert_eq!(paths(b"\r\n\r", false), Vec::<PathBuf>::new());
        assert_eq!(
            paths(b"a\r\0b\r", true),
            [PathBuf::from("a\r"), PathBuf::from("b\r")]
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn both_orders_retain_the_double_slash_once() {
        for (one, two) in [("/scan", "//scan"), ("//scan", "/scan")] {
            let paths = unique(&[one.into(), "other".into(), two.into()]);
            assert_eq!(paths.len(), 2);
            assert_eq!(paths[0].as_os_str(), "//scan");
            assert_eq!(paths[1], Path::new("other"));
        }
        assert_eq!(normalize(Path::new("///scan")).as_os_str(), "/scan");
        assert_eq!(normalize(Path::new("//.")).as_os_str(), "/");
    }

    #[test]
    fn normalize_drops_dot_components() {
        assert_eq!(
            normalize(Path::new("./a.txt")),
            normalize(Path::new("a.txt"))
        );
        assert_eq!(
            normalize(Path::new("dir/./a.txt")),
            PathBuf::from("dir/a.txt")
        );
        assert_eq!(normalize(Path::new("./")), PathBuf::from("."));
        assert_eq!(normalize(Path::new(".")), PathBuf::from("."));
    }

    #[cfg(windows)]
    #[test]
    fn normalize_keeps_a_device_path_without_a_trailing_separator() {
        assert_eq!(
            normalize(Path::new(r"\\.\PhysicalDrive0")),
            PathBuf::from(r"\\.\PhysicalDrive0")
        );
    }

    #[cfg(windows)]
    #[test]
    fn stream_input_is_refused_without_reinterpreting_a_drive_letter() {
        for raw in [
            r"C:\work\c:notes",
            r"\\server\share\x:stream",
            r"\\?\UNC\server\share\x:stream",
            r"\\?\C:\work\x:stream",
            r"\\.\C:\work\x:stream",
            r"C:\work\report:notes",
            r"C:\work\file::$DATA",
            r"work/x:stream",
            r".\x:stream",
            r"\x:stream",
            r"C:x:stream",
            r"dir:notes\file",
            r"\\server\share:stream",
        ] {
            let path = Path::new(raw);
            assert!(check_base_path(path).is_err(), "{raw}");
            assert_eq!(normalize(path).as_os_str(), raw);
            for null in [false, true] {
                let sep = if null { "\0" } else { "\r\n" };
                let list = format!("c:notes{sep}{raw}{sep}");
                let paths = parse_paths(list.as_bytes(), null, "list").unwrap();
                assert!(check_base_path(&paths[1]).is_err(), "{raw}");
                assert_eq!(unique(&paths)[1].as_os_str(), raw);
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn normalizing_ordinary_windows_paths_preserves_the_root_and_prefix() {
        for (raw, expected) in [
            (r"C:\work\x", r"C:\work\x"),
            (r"c:notes", r"c:notes"),
            (r"c:work\.\x\", r"c:work\x"),
            (r"\\server\share\work\.\x\", r"\\server\share\work\x"),
            (r"\\server\share", r"\\server\share"),
            (r"\\server", r"\\server"),
            (r"\work\x\.", r"\work\x"),
            (r".\work\..\x", r"work\..\x"),
            (r"\\?\C:\work\..\x", r"\\?\C:\work\..\x"),
            (r"\\?\C:\work\link\", r"\\?\C:\work\link"),
            (r"\\.\C:", r"\\.\C:"),
            (r"C:\", r"C:\"),
        ] {
            let path = Path::new(raw);
            assert!(check_base_path(path).is_ok(), "{raw}");
            assert_eq!(normalize(path).as_os_str(), expected);
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_log_cannot_be_a_new_stream_of_a_target() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file");
        fs::write(&path, b"sentinel").unwrap();
        let log = dir.path().join("file:journal");
        let refusal = crate::log::check_path(&log, std::slice::from_ref(&path)).unwrap_err();
        assert_eq!(refusal.code, crate::document::Code::LogCreateFailed);
        assert!(crate::log::Log::create(&log).is_err());
        assert!(!log.exists());
        assert_eq!(fs::read(path).unwrap(), b"sentinel");
    }

    #[test]
    fn normalize_keeps_empty_path_empty() {
        assert_eq!(normalize(Path::new("")), PathBuf::new());
    }
}
