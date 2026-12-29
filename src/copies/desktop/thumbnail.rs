//! freedesktop global thumbnails. the cache key identifies a candidate, and the
//! png metadata can tie it to a path even if the original has since changed.

use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

mod md5;

#[cfg(test)]
mod tests;

/// match gio's lexical normalization of an absolute local path, without following links.
pub(super) fn uri(path: &Path) -> Vec<u8> {
    let mut normalized = PathBuf::from("/");
    for component in path.components() {
        match component {
            Component::Normal(name) => normalized.push(name),
            Component::ParentDir => {
                normalized.pop();
            }
            _ => {}
        }
    }

    let mut uri = b"file://".to_vec();
    let bytes = path.as_os_str().as_bytes();
    // gio preserves exactly two leading slashes on unix.
    if bytes.starts_with(b"//") && !bytes.starts_with(b"///") {
        uri.push(b'/');
    }
    const HEX: &[u8] = b"0123456789ABCDEF";
    for &byte in normalized.as_os_str().as_bytes() {
        if literal(byte) {
            uri.push(byte);
        } else {
            uri.extend([b'%', HEX[(byte >> 4) as usize], HEX[(byte & 15) as usize]]);
        }
    }
    uri
}

fn literal(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"!$&'()*+,-./:=@_~".contains(&byte)
}

pub(super) fn filename(uri: &[u8]) -> String {
    let digest = u128::from_be_bytes(md5::digest(uri));
    format!("{digest:032x}.png")
}

const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

/// check the framing and metadata of the caller's size-limited png. never
/// decompress image data or text. only a single plain Thumb::URI can confirm it.
pub(super) fn confirms(png: &[u8], uri: &[u8]) -> Result<bool, ()> {
    let mut rest = png.strip_prefix(SIGNATURE).ok_or(())?;
    let (b"IHDR", header) = chunk(&mut rest)? else {
        return Err(());
    };
    let (depth, color) = image_format(header)?;
    let mut palette = false;
    let mut image_bytes = None;
    let mut past_image = false;
    let mut source = None;
    loop {
        let (kind, data) = chunk(&mut rest)?;
        if kind == b"IDAT" {
            if past_image || (color == 3 && !palette) {
                return Err(());
            }
            *image_bytes.get_or_insert(0) += data.len();
            continue;
        }
        past_image = image_bytes.is_some();
        match kind {
            b"PLTE" => {
                let max_entries = if color == 3 { 1 << depth } else { 256 };
                if palette
                    || past_image
                    || matches!(color, 0 | 4)
                    || !(3..=3 * max_entries).contains(&data.len())
                    || !data.len().is_multiple_of(3)
                {
                    return Err(());
                }
                palette = true;
            }
            b"tEXt" | b"iTXt" | b"zTXt" => {
                if let Some(value) = thumb_uri(kind, data)?
                    && source.replace(value).is_some()
                {
                    return Err(());
                }
            }
            b"IEND" if rest.is_empty() && data.is_empty() && matches!(image_bytes, Some(1..)) => {
                return Ok(source.ok_or(())? == uri);
            }
            _ if kind[0].is_ascii_lowercase() => {}
            _ => return Err(()),
        }
    }
}

fn image_format(header: &[u8]) -> Result<(u8, u8), ()> {
    let (width, rest) = header.split_first_chunk().ok_or(())?;
    let (height, fields) = rest.split_first_chunk().ok_or(())?;
    if i32::from_be_bytes(*width) <= 0 || i32::from_be_bytes(*height) <= 0 {
        return Err(());
    }
    let &[depth, color, 0, 0, 0..=1] = fields else {
        return Err(());
    };
    match (depth, color) {
        (1 | 2 | 4 | 8, 0 | 3) | (8 | 16, 0 | 2 | 4 | 6) => Ok((depth, color)),
        _ => Err(()),
    }
}

fn chunk<'a>(rest: &mut &'a [u8]) -> Result<(&'a [u8; 4], &'a [u8]), ()> {
    let (length, bytes) = rest.split_first_chunk().ok_or(())?;
    // png limits chunk lengths to 31 bits. the four type bytes precede the payload.
    let length = usize::try_from(i32::from_be_bytes(*length)).map_err(|_| ())?;
    let (body, bytes) = bytes.split_at_checked(length + 4).ok_or(())?;
    let (crc, bytes) = bytes.split_first_chunk().ok_or(())?;
    let (kind, data) = body.split_first_chunk::<4>().ok_or(())?;
    if !kind.iter().all(u8::is_ascii_alphabetic)
        || !kind[2].is_ascii_uppercase()
        || crc32(body) != u32::from_be_bytes(*crc)
    {
        return Err(());
    }
    *rest = bytes;
    Ok((kind, data))
}

fn thumb_uri<'a>(kind: &[u8; 4], data: &'a [u8]) -> Result<Option<&'a [u8]>, ()> {
    // the keyword is always uncompressed, including in iTXt and zTXt.
    let end = data.iter().position(|&b| b == 0).ok_or(())?;
    let key = &data[..end];
    let value = &data[end + 1..];
    if !(1..=79).contains(&key.len())
        || key.starts_with(b" ")
        || key.ends_with(b" ")
        || key.windows(2).any(|pair| pair == b"  ")
        || !key.iter().all(|b| matches!(b, 32..=126 | 161..=255))
        || (kind == b"tEXt" && value.contains(&0))
    {
        return Err(());
    }
    if key != b"Thumb::URI" {
        return Ok(None);
    }
    if kind != b"tEXt" || !local_uri(value) {
        return Err(());
    }
    Ok(Some(value))
}

fn local_uri(value: &[u8]) -> bool {
    let Some(mut path) = value.strip_prefix(b"file:///") else {
        return false;
    };
    while let Some((&byte, rest)) = path.split_first() {
        if byte == b'%' {
            let Some((hex, next)) = rest.split_first_chunk::<2>() else {
                return false;
            };
            if !hex.iter().all(u8::is_ascii_hexdigit) || hex == b"00" {
                return false;
            }
            path = next;
        } else if literal(byte) {
            path = rest;
        } else {
            return false;
        }
    }
    true
}

fn crc32(bytes: &[u8]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut table = [0; 256];
        let mut i = 0;
        while i < 256 {
            let mut crc = i as u32;
            let mut bits = 8;
            while bits > 0 {
                crc = (crc >> 1) ^ if crc & 1 == 1 { 0xedb88320 } else { 0 };
                bits -= 1;
            }
            table[i] = crc;
            i += 1;
        }
        table
    };
    let mut crc = u32::MAX;
    for &byte in bytes {
        crc = (crc >> 8) ^ TABLE[(crc as u8 ^ byte) as usize];
    }
    !crc
}

#[cfg(test)]
pub(super) fn test_png(uri: &[u8]) -> Vec<u8> {
    tests::image(&[(b"tEXt", &[b"Thumb::URI\0".as_slice(), uri].concat())])
}
