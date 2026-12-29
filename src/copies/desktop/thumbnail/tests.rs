use super::*;
use std::ffi::OsStr;

#[test]
fn freedesktop_global_thumbnail_example() {
    let source = uri(Path::new("/home/jens/photos/me.png"));
    assert_eq!(source, b"file:///home/jens/photos/me.png");
    assert_eq!(filename(&source), "c6ee772d9e49320e97ec29a7eb5b1697.png");
}

#[test]
fn local_file_uris_match_gio_byte_for_byte() {
    for (path, expected, name) in [
        (
            "/tmp/é 100% #?.jpg".as_bytes(),
            "file:///tmp/%C3%A9%20100%25%20%23%3F.jpg",
            "312a858807e96163f20e57e92bf6079f.png",
        ),
        (
            b"/tmp/\xff\n#",
            "file:///tmp/%FF%0A%23",
            "7417af394a6db4ac2d3e40812c03843c.png",
        ),
        (
            b"/tmp/!$&'()*+,-.:;=@_~%#?[]\\^\x60{|}",
            "file:///tmp/!$&'()*+,-.:%3B=@_~%25%23%3F%5B%5D%5C%5E%60%7B%7C%7D",
            "bf95ff52d2acd315eb052ab23a5f086e.png",
        ),
        (b"/", "file:///", "03f0716f0d219f8b767d0e5ac6c3da37.png"),
    ] {
        let source = uri(Path::new(OsStr::from_bytes(path)));
        assert_eq!(source, expected.as_bytes());
        assert_eq!(filename(&source), name);
        assert_eq!(confirms(&test_png(&source), &source), Ok(true));
    }
}

#[test]
fn gio_normalization_preserves_exactly_two_leading_slashes() {
    assert_eq!(uri(Path::new("/a//b/../c/./d/")), b"file:///a/c/d");
    assert_eq!(uri(Path::new("//x/../../y")), b"file:////y");
    assert_eq!(uri(Path::new("///a///b///")), b"file:///a/b");
}

#[test]
fn cache_keys_match_glib_at_block_and_padding_boundaries() {
    for (len, expected) in [
        (55, "81f8eb4ff65be7659795658f3101ce2d.png"),
        (56, "638185119a9ba0b98de861e36d99b8f7.png"),
        (63, "265f060f11d40e017499003c844e267a.png"),
        (64, "d1d71ae5520d0e590f017989a18ce6e4.png"),
        (65, "ac0fe44c9d0da03ee1dd788b8544b997.png"),
        (344, "8af32d7ae98539daed460a35a0675838.png"),
    ] {
        let source = format!("file:///{}", "a".repeat(len - 8));
        assert_eq!(filename(source.as_bytes()), expected);
    }
}

// one transparent pixel, with its filter byte and four channels compressed together.
const HEADER: &[u8] = &[0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0];
const PIXEL: &[u8] = b"\x78\x9c\x63\x60\0\x02\0\0\x05\0\x01";
const SOURCE: &[u8] = b"file:///tmp/a";
const TEXT: &[u8] = b"Thumb::URI\0file:///tmp/a";
type Chunk<'a> = (&'a [u8; 4], &'a [u8]);

fn append(png: &mut Vec<u8>, (kind, data): Chunk<'_>) {
    png.extend((data.len() as u32).to_be_bytes());
    let start = png.len();
    png.extend(kind);
    png.extend(data);
    png.extend(crc32(&png[start..]).to_be_bytes());
}

fn png(chunks: &[Chunk<'_>]) -> Vec<u8> {
    let mut png = SIGNATURE.to_vec();
    for &chunk in chunks {
        append(&mut png, chunk);
    }
    png
}

pub(super) fn image(metadata: &[Chunk<'_>]) -> Vec<u8> {
    let mut png = png(&[(b"IHDR", HEADER)]);
    for &chunk in metadata {
        append(&mut png, chunk);
    }
    append(&mut png, (b"IDAT", PIXEL));
    append(&mut png, (b"IEND", b""));
    png
}

#[test]
fn text_after_image_data_and_unrelated_ancillary_chunks_are_allowed() {
    assert_eq!(crc32(b"IEND"), 0xae426082);
    let png = png(&[
        (b"IHDR", HEADER),
        (b"tEXt", b"Thumb::MTime\0\x31"),
        (b"iTXt", b"Comment\0\0\0en\0\0abc"),
        (
            b"zTXt",
            b"Comment\0\0\x78\x9c\x2b\x49\x2d\x2e\x01\0\x04\x5d\x01\xc1",
        ),
        (b"vpAg", TEXT),
        (b"IDAT", &PIXEL[..2]),
        (b"IDAT", &PIXEL[2..]),
        (b"tEXt", TEXT),
        (b"IEND", b""),
    ]);
    assert_eq!(confirms(&png, SOURCE), Ok(true));
    assert_eq!(confirms(&png, b"file:///tmp/ab"), Ok(false));
    assert_eq!(confirms(&test_png(b"file:///tmp/ab"), SOURCE), Ok(false));
}

#[test]
fn missing_ambiguous_or_unsupported_uri_metadata_is_inconclusive() {
    let unrelated = image(&[
        (b"tEXt", b"Comment\0Thumb::URI"),
        (b"tEXt", b"X-Thumb::URI\0file:///tmp/a"),
        (b"vpAg", TEXT),
    ]);
    assert_eq!(confirms(&unrelated, SOURCE), Err(()));
    for &other in &[
        (b"tEXt", TEXT),
        (b"tEXt", b"Thumb::URI\0file:///tmp/b"),
        (b"iTXt", b"Thumb::URI\0\0\0\0\0file:///tmp/a"),
        (
            b"zTXt",
            b"Thumb::URI\0\0\x78\x9c\x2b\x49\x2d\x2e\x01\0\x04\x5d\x01\xc1",
        ),
    ] {
        let png = png(&[
            (b"IHDR", HEADER),
            (b"tEXt", TEXT),
            (b"IDAT", PIXEL),
            other,
            (b"IEND", b""),
        ]);
        assert_eq!(confirms(&png, SOURCE), Err(()));
    }
}

#[test]
fn malformed_metadata_never_confirms_or_rules_out_a_match() {
    for data in [
        b"Thumb::URI".as_slice(),
        b"Thumb::URI\0",
        b"Thumb::URI\0file:///tmp/a\0",
        b"Thumb::URI\0relative",
        b"Thumb::URI\0file:///a b",
        b"Thumb::URI\0file:///tmp/\xff",
        b"Thumb::URI\0file:///tmp/%",
        b"Thumb::URI\0file:///tmp/%0x",
        b"Thumb::URI\0file:///tmp/%00",
    ] {
        assert_eq!(confirms(&image(&[(b"tEXt", data)]), SOURCE), Err(()));
    }
    for data in [
        b"\0".as_slice(),
        b" Thumb::URI\0file:///tmp/b",
        b"Thumb::URI \0file:///tmp/b",
        b"bad  key\0value",
        b"bad\x7fkey\0value",
        b"Comment\0extra\0separator",
    ] {
        let png = image(&[(b"tEXt", TEXT), (b"tEXt", data)]);
        assert_eq!(confirms(&png, SOURCE), Err(()));
    }
}

#[test]
fn every_truncation_and_single_byte_corruption_is_inconclusive() {
    let mut png = test_png(SOURCE);
    for i in 0..png.len() {
        assert_eq!(confirms(&png[..i], SOURCE), Err(()));
        png[i] ^= 0x80;
        assert_eq!(confirms(&png, SOURCE), Err(()));
        png[i] ^= 0x80;
    }
    png.push(0);
    assert_eq!(confirms(&png, SOURCE), Err(()));
}

#[test]
fn chunk_lengths_cannot_extend_past_the_input() {
    let mut png = test_png(SOURCE);
    for length in [i32::MAX as u32, 1 << 31, u32::MAX] {
        png[8..12].copy_from_slice(&length.to_be_bytes());
        assert_eq!(confirms(&png, SOURCE), Err(()));
    }
}

#[test]
fn invalid_critical_chunks_are_inconclusive_even_with_correct_crcs() {
    let header: Chunk = (b"IHDR", HEADER);
    let pixel: Chunk = (b"IDAT", PIXEL);
    let text: Chunk = (b"tEXt", TEXT);
    let end: Chunk = (b"IEND", b"");
    for chunks in [
        vec![text, pixel, end],
        vec![(b"IHDR", &[0; 13]), text, pixel, end],
        vec![header, text, end],
        vec![header, text, (b"IDAT", b""), end],
        vec![header, text, header, pixel, end],
        vec![header, pixel, text, pixel, end],
        vec![header, (b"ABCD", b""), text, pixel, end],
        vec![header, text, pixel, (b"PLTE", &[0; 3]), end],
        vec![header, text, pixel, (b"IEND", b"x")],
    ] {
        assert_eq!(confirms(&png(&chunks), SOURCE), Err(()));
    }
}
