//! json written by hand for `--log` and the `--json` document. strings are escaped here, in one
//! place.

use std::fmt::Write;
use std::path::Path;

/// the version of each erase-log record. the `--json` document has its own (`document`).
pub const SCHEMA_VERSION: u64 = 1;

pub fn push_schema_version(out: &mut String) {
    out.push_str("\"schema_version\":");
    push_u64(out, SCHEMA_VERSION);
    out.push(',');
}

/// appends `text` as a json string, quotes included. `"` and `\` are escaped, control characters
/// become `\u00XX`; everything else, including non-ascii text, is written as it is.
pub fn push_str(out: &mut String, text: &str) {
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            // writing to a string cannot fail.
            ch if u32::from(ch) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", u32::from(ch));
            }
            ch => out.push(ch),
        }
    }
    out.push('"');
}

/// appends a path as a json string. bytes that are not utf-8 become `U+FFFD`.
pub fn push_path(out: &mut String, path: &Path) {
    push_str(out, &path.to_string_lossy());
}

/// appends the `path` field, and on unix a `path_bytes` field with the raw bytes in lowercase hex
/// when the path is not utf-8, so such a name can still be told apart from others.
pub fn push_path_fields(out: &mut String, path: &Path) {
    push_named_path(out, "path", path);
}

/// like `push_path_fields` for a path under another key: `key` and, when needed, `key_bytes`.
pub fn push_named_path(out: &mut String, key: &str, path: &Path) {
    out.push('"');
    out.push_str(key);
    out.push_str("\":");
    push_path(out, path);
    #[cfg(unix)]
    if path.to_str().is_none() {
        out.push_str(",\"");
        out.push_str(key);
        out.push_str("_bytes\":");
        push_path_bytes(out, path);
    }
}

/// appends `"key":value`; keys are fixed ascii names and need no escaping.
pub fn push_u64_field(out: &mut String, key: &str, value: u64) {
    out.push('"');
    out.push_str(key);
    out.push_str("\":");
    push_u64(out, value);
}

pub fn bool_str(value: bool) -> &'static str {
    if value { "true" } else { "false" }
}

/// appends the original unix path bytes as a quoted lowercase hex string.
#[cfg(unix)]
pub fn push_path_bytes(out: &mut String, path: &Path) {
    use std::os::unix::ffi::OsStrExt;

    out.push('"');
    for byte in path.as_os_str().as_bytes() {
        let _ = write!(out, "{byte:02x}");
    }
    out.push('"');
}

pub fn push_u64(out: &mut String, value: u64) {
    out.push_str(&value.to_string());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quoted(text: &str) -> String {
        let mut out = String::new();
        push_str(&mut out, text);
        out
    }

    #[test]
    fn quotes_and_backslashes_are_escaped() {
        assert_eq!(quoted(r#"a"b\c"#), r#""a\"b\\c""#);
    }

    #[test]
    fn control_characters_become_unicode_escapes() {
        assert_eq!(
            quoted("\u{0}\u{1}\n\t\u{1f}"),
            r#""\u0000\u0001\u000a\u0009\u001f""#
        );
    }

    #[test]
    fn non_ascii_text_is_written_as_it_is() {
        assert_eq!(quoted("ä€😀"), "\"ä€😀\"");
    }

    #[test]
    fn delete_character_is_not_escaped() {
        assert_eq!(quoted("\u{7f}"), "\"\u{7f}\"");
    }

    #[test]
    fn empty_text_is_two_quotes() {
        assert_eq!(quoted(""), "\"\"");
    }

    #[cfg(unix)]
    #[test]
    fn names_that_are_not_utf8_are_lossy() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let mut out = String::new();
        push_path(&mut out, Path::new(OsStr::from_bytes(b"a\xffb")));

        assert_eq!(out, "\"a\u{fffd}b\"");
    }

    #[cfg(unix)]
    #[test]
    fn path_that_is_not_utf8_also_gets_its_bytes_in_hex() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let mut out = String::new();
        push_path_fields(&mut out, Path::new(OsStr::from_bytes(b"a\xffb")));

        assert_eq!(out, "\"path\":\"a\u{fffd}b\",\"path_bytes\":\"61ff62\"");
    }

    #[test]
    fn utf8_path_has_no_bytes_field() {
        let mut out = String::new();
        push_path_fields(&mut out, Path::new("dir/ä.txt"));

        assert_eq!(out, "\"path\":\"dir/ä.txt\"");
    }

    #[test]
    fn integers_are_plain_digits() {
        let mut out = String::new();
        push_u64(&mut out, 0);
        out.push(',');
        push_u64(&mut out, u64::MAX);

        assert_eq!(out, "0,18446744073709551615");
    }
}
