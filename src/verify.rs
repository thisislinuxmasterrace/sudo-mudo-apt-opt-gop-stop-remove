//! `--verify`: the last overwrite pass writes bytes that are reproduced from a random seed, so after the
//! pass the file can be read back and compared with them, without keeping a copy of the data.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::ops::Range;

use rand::Rng;

use crate::document::{Code, Refusal};
use crate::erase::check_interrupted;

pub(crate) const SEED_LEN: usize = 32;
const BUFFER_SIZE: usize = 1024 * 1024;
const GAMMA: u64 = 0x9E37_79B9_7F4A_7C15;

/// the bytes the last pass should have written. byte `i` depends only on the seed and `i`, so the check
/// can read the file in chunks, in any order.
///
/// this is not a cryptographic generator, and erasing does not need one: the bytes only have to differ
/// from the old contents. the seed is random for each file, lives in memory during one erase and is
/// never written anywhere.
pub struct Expected {
    key: [u64; 4],
    zero: bool,
}

impl Expected {
    pub fn new(zero: bool) -> Self {
        if zero {
            return Self {
                key: [0; 4],
                zero: true,
            };
        }
        let mut seed = [0u8; SEED_LEN];
        rand::rng().fill_bytes(&mut seed);
        Self::from_seed(seed)
    }

    pub(crate) fn from_seed(seed: [u8; SEED_LEN]) -> Self {
        let (words, _) = seed.as_chunks::<8>();
        let mut key = [0u64; 4];
        for (word, bytes) in key.iter_mut().zip(words) {
            *word = u64::from_le_bytes(*bytes);
        }
        Self { key, zero: false }
    }

    /// fills `buf` with the bytes at file offsets `offset..offset + buf.len()`.
    pub fn fill_at(&self, offset: u64, buf: &mut [u8]) {
        if self.zero {
            buf.fill(0);
            return;
        }
        let mut index = offset / 8;
        let skip = (offset % 8) as usize;
        let aligned = if skip == 0 || buf.is_empty() {
            buf
        } else {
            let (head, rest) = buf.split_at_mut((8 - skip).min(buf.len()));
            let bytes = self.word(index).to_le_bytes();
            head.copy_from_slice(&bytes[skip..skip + head.len()]);
            index += 1;
            rest
        };
        let (words, tail) = aligned.as_chunks_mut::<8>();
        for word in words {
            *word = self.word(index).to_le_bytes();
            index += 1;
        }
        if !tail.is_empty() {
            tail.copy_from_slice(&self.word(index).to_le_bytes()[..tail.len()]);
        }
    }

    /// the 64-bit word with index `index`: the key is mixed in four times, so every key word matters.
    fn word(&self, index: u64) -> u64 {
        let [a, b, c, d] = self.key;
        let mut z = mix(a.wrapping_add(index.wrapping_mul(GAMMA)));
        for word in [b, c, d] {
            z = mix(z ^ word);
        }
        z
    }
}

/// the splitmix64 finalizer: a bijection on u64 that spreads every input bit over the output.
fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// compares the first `len` bytes of `file` with `expected`. it runs right after the last pass, through the
/// same handle. the caller keeps the file under its name when this fails, and reports the error.
#[cfg(any(test, windows))]
pub fn check(file: &mut File, expected: &Expected, len: u64) -> io::Result<()> {
    check_ranges(file, expected, len, std::slice::from_ref(&(0..len)))
}

/// checks seeded data ranges and zero-filled holes across the entire logical length.
/// ranges come from the checked descriptor, ordered, disjoint and within `len`.
pub(crate) fn check_ranges(
    file: &mut File,
    expected: &Expected,
    len: u64,
    ranges: &[Range<u64>],
) -> io::Result<()> {
    match first_difference_ranges(file, expected, len, ranges) {
        Ok(None) => Ok(()),
        Ok(Some(_)) => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "verify failed: contents differ after the last pass",
        )),
        Err(err) if err.kind() == io::ErrorKind::Interrupted => Err(err),
        Err(err) => Err(Refusal::new(
            Code::ReadBackFailed,
            format!("verify could not read the file back: {err}"),
        )
        .into_io_kind(err.kind())),
    }
}

/// offset of the first byte that differs from `expected`, or `None` when the file matches. a file that is
/// shorter or longer than `len` differs at its first missing or extra byte.
#[cfg(test)]
fn first_difference(file: &mut File, expected: &Expected, len: u64) -> io::Result<Option<u64>> {
    first_difference_ranges(file, expected, len, std::slice::from_ref(&(0..len)))
}

fn first_difference_ranges(
    file: &mut File,
    expected: &Expected,
    len: u64,
    ranges: &[Range<u64>],
) -> io::Result<Option<u64>> {
    drop_cache(file);
    file.seek(SeekFrom::Start(0))?;
    let mut actual = vec![0u8; BUFFER_SIZE];
    let mut want = vec![0u8; BUFFER_SIZE];
    let mut offset = 0u64;
    let mut range_index = 0;
    while offset < len {
        check_interrupted()?;
        let chunk = (len - offset).min(BUFFER_SIZE as u64) as usize;
        let read = read_up_to(file, &mut actual[..chunk])?;
        want[..chunk].fill(0);
        let end = offset + chunk as u64;
        while range_index < ranges.len() && ranges[range_index].end <= offset {
            range_index += 1;
        }
        for range in &ranges[range_index..] {
            if range.start >= end {
                break;
            }
            let start = range.start.max(offset);
            let stop = range.end.min(end);
            if start < stop {
                expected.fill_at(
                    start,
                    &mut want[(start - offset) as usize..(stop - offset) as usize],
                );
            }
        }
        if let Some(at) = actual[..read]
            .iter()
            .zip(&want[..read])
            .position(|(got, wanted)| got != wanted)
        {
            return Ok(Some(offset + at as u64));
        }
        if read < chunk {
            return Ok(Some(offset + read as u64));
        }
        offset += chunk as u64;
    }
    let mut extra = [0u8; 1];
    Ok(match read_up_to(file, &mut extra)? {
        0 => None,
        _ => Some(len),
    })
}

/// reads into `buf` until it is full or the file ends; returns the number of bytes read.
fn read_up_to(file: &mut File, buf: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match fault_io!("read", file.read(&mut buf[filled..])) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => check_interrupted()?,
            Err(err) => return Err(err),
        }
    }
    Ok(filled)
}

/// asks the kernel to drop the cached pages of `file`, so the read-back comes from the disk. a hint only:
/// its failure is ignored. elsewhere the read may still be served from the cache, so the check is weaker.
#[cfg(target_os = "linux")]
fn drop_cache(file: &File) {
    use nix::fcntl::{PosixFadviseAdvice, posix_fadvise};

    let _ = posix_fadvise(file, 0, 0, PosixFadviseAdvice::POSIX_FADV_DONTNEED);
}

#[cfg(not(target_os = "linux"))]
fn drop_cache(_file: &File) {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{self, OpenOptions};
    use std::path::Path;

    fn expected(seed: u8) -> Expected {
        Expected::from_seed([seed; SEED_LEN])
    }

    fn bytes(expected: &Expected, offset: u64, len: usize) -> Vec<u8> {
        let mut buf = vec![0u8; len];
        expected.fill_at(offset, &mut buf);
        buf
    }

    fn write_expected(path: &Path, expected: &Expected, len: u64) {
        let mut data = vec![0u8; len as usize];
        expected.fill_at(0, &mut data);
        fs::write(path, data).unwrap();
    }

    #[test]
    fn same_seed_gives_the_same_bytes_and_another_seed_others() {
        assert_eq!(bytes(&expected(7), 0, 4096), bytes(&expected(7), 0, 4096));
        assert_ne!(bytes(&expected(7), 0, 4096), bytes(&expected(8), 0, 4096));
    }

    #[test]
    fn keyed_words_match_reference_vectors() {
        let stream = Expected {
            key: [
                0x0123_4567_89ab_cdef,
                0xfedc_ba98_7654_3210,
                0x4849_5051_5253_5455,
                0xc3c4_c5c6_c7c8_c9ca,
            ],
            zero: false,
        };

        assert_eq!(stream.word(0), 0x1306_c136_75f0_f3d3);
        assert_eq!(stream.word(1), 0xa327_60d3_1712_57da);
        assert_eq!(stream.word(301), 0x8c2a_6846_7965_ac1e);
    }

    #[test]
    fn read_failure_retains_its_kind_and_gets_verification_context() {
        #[cfg(unix)]
        let failure = libc::EIO;
        #[cfg(windows)]
        let failure = windows_sys::Win32::Foundation::ERROR_CRC as i32;

        let mut file = tempfile::tempfile().unwrap();
        let error =
            crate::fault::with_failure("read", 1, failure, || check(&mut file, &expected(3), 1))
                .unwrap_err();
        assert_eq!(error.kind(), io::Error::from_raw_os_error(failure).kind());
        assert!(
            error
                .to_string()
                .starts_with("verify could not read the file back:")
        );
    }

    #[cfg(unix)]
    #[test]
    fn read_interrupted_without_cancellation_is_retried() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data");
        let stream = expected(5);
        write_expected(&path, &stream, 17);
        let mut file = File::open(path).unwrap();

        crate::fault::with_failure("read", 1, libc::EINTR, || check(&mut file, &stream, 17))
            .unwrap();
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    #[test]
    #[ignore = "requires strace and tracing permission on linux"]
    fn readback_requests_cache_eviction_and_uses_bounded_reads() {
        const CHILD: &str = "MUDO_TEST_READBACK_TRACE_PATH";
        const SIZE: u64 = (1 << 20) + 17;
        if let Some(path) = std::env::var_os(CHILD) {
            let mut file = File::open(path).unwrap();
            check(&mut file, &Expected::new(true), SIZE).unwrap();
            return;
        }

        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("readback-data");
        File::create(&data).unwrap().set_len(SIZE).unwrap();
        let trace = dir.path().join("readback.trace");
        let output = std::process::Command::new("strace")
            .args([
                "-f",
                "-qq",
                "-yy",
                "-s",
                "0",
                "-e",
                "trace=read,fadvise64",
                "-o",
            ])
            .arg(&trace)
            .arg(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "verify::tests::readback_requests_cache_eviction_and_uses_bounded_reads",
            ])
            .env(CHILD, &data)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{stdout}{stderr}");
        assert!(stdout.contains("1 passed; 0 failed"), "{stdout}{stderr}");

        let trace = fs::read_to_string(trace).unwrap();
        let calls: Vec<_> = trace
            .lines()
            .filter(|line| line.contains("readback-data>"))
            .collect();
        assert!(
            calls.iter().any(|line| {
                line.contains("fadvise64(") && line.contains("POSIX_FADV_DONTNEED")
            })
        );
        let requests: Vec<usize> = calls
            .iter()
            .filter(|line| line.contains("read("))
            .map(|line| {
                line.split_once(") = ")
                    .unwrap()
                    .0
                    .rsplit_once(", ")
                    .unwrap()
                    .1
                    .parse()
                    .unwrap()
            })
            .collect();
        assert_eq!(requests, [1 << 20, 17, 1]);
    }

    #[test]
    fn byte_depends_only_on_its_offset() {
        let stream = expected(3);
        let whole = bytes(&stream, 0, 5000);

        assert_eq!(bytes(&stream, 1234, 77), whole[1234..1311]);
        assert_eq!(bytes(&stream, 3, 1000), whole[3..1003]);
        assert_eq!(bytes(&stream, 4999, 1), whole[4999..]);
    }

    #[test]
    fn fills_whole_and_partial_words_in_order() {
        let stream = expected(3);
        let words: Vec<u8> = (0..16)
            .flat_map(|index| stream.word(index).to_le_bytes())
            .collect();
        for offset in 0..16 {
            for end in offset..=words.len() {
                assert_eq!(
                    bytes(&stream, offset as u64, end - offset),
                    words[offset..end]
                );
            }
        }
    }

    #[test]
    fn matching_file_passes_and_empty_file_passes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data.bin");
        let stream = expected(5);
        let len = 3 * BUFFER_SIZE as u64 + 5;
        write_expected(&path, &stream, len);
        let mut file = OpenOptions::new().read(true).open(&path).unwrap();

        assert_eq!(first_difference(&mut file, &stream, len).unwrap(), None);
        assert!(check(&mut file, &stream, len).is_ok());

        let empty = dir.path().join("empty.bin");
        fs::write(&empty, b"").unwrap();
        let mut file = OpenOptions::new().read(true).open(&empty).unwrap();
        assert!(check(&mut file, &stream, 0).is_ok());
    }

    #[test]
    fn one_changed_byte_is_found_at_its_offset() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data.bin");
        let stream = expected(9);
        let len = 2 * BUFFER_SIZE as u64;
        write_expected(&path, &stream, len);
        let changed = BUFFER_SIZE + 1234;
        let mut data = fs::read(&path).unwrap();
        data[changed] ^= 0xFF;
        fs::write(&path, &data).unwrap();
        let mut file = OpenOptions::new().read(true).open(&path).unwrap();

        assert_eq!(
            first_difference(&mut file, &stream, len).unwrap(),
            Some(changed as u64)
        );
        let err = check(&mut file, &stream, len).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert_eq!(
            err.to_string(),
            "verify failed: contents differ after the last pass"
        );
    }

    #[test]
    fn sparse_data_and_holes_cross_read_buffer_boundaries() {
        let stream = expected(5);
        let len = (3 * BUFFER_SIZE + 19) as u64;
        let ranges = [
            13..BUFFER_SIZE as u64 - 3,
            BUFFER_SIZE as u64 + 5..2 * BUFFER_SIZE as u64 + 7,
        ];
        let mut contents = vec![0; len as usize];
        for range in &ranges {
            stream.fill_at(
                range.start,
                &mut contents[range.start as usize..range.end as usize],
            );
        }
        let mut file = tempfile::tempfile().unwrap();
        use std::io::Write;
        file.write_all(&contents).unwrap();
        check_ranges(&mut file, &stream, len, &ranges).unwrap();
        for offset in [
            0,
            13,
            BUFFER_SIZE - 1,
            BUFFER_SIZE + 4,
            2 * BUFFER_SIZE,
            len as usize - 1,
        ] {
            file.seek(SeekFrom::Start(offset as u64)).unwrap();
            file.write_all(&[contents[offset] ^ 0xff]).unwrap();
            assert_eq!(
                first_difference_ranges(&mut file, &stream, len, &ranges).unwrap(),
                Some(offset as u64)
            );
            file.seek(SeekFrom::Start(offset as u64)).unwrap();
            file.write_all(&[contents[offset]]).unwrap();
        }
        check_ranges(&mut file, &stream, len, &ranges).unwrap();
    }

    #[test]
    fn shorter_or_longer_file_differs_at_the_first_missing_or_extra_byte() {
        let dir = tempfile::tempdir().unwrap();
        let stream = expected(4);
        let len = 100u64;
        let path = dir.path().join("data.bin");
        write_expected(&path, &stream, len);

        let mut data = fs::read(&path).unwrap();
        data.pop();
        fs::write(&path, &data).unwrap();
        let mut file = OpenOptions::new().read(true).open(&path).unwrap();
        assert_eq!(first_difference(&mut file, &stream, len).unwrap(), Some(99));

        write_expected(&path, &stream, len);
        let mut data = fs::read(&path).unwrap();
        data.push(0);
        fs::write(&path, &data).unwrap();
        let mut file = OpenOptions::new().read(true).open(&path).unwrap();
        assert_eq!(
            first_difference(&mut file, &stream, len).unwrap(),
            Some(100)
        );
    }
}
