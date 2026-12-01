//! the bytes an overwrite writes: one pass of random data. a fixed pattern or more passes reach
//! nothing that one pass misses, and random final bytes are not a recognizable pattern.

use rand::Rng;

/// the line `-v` prints before the bytes are written. it keeps the 0.3 form, with its pass count.
/// the signal tests (`tests/signals.rs`, `tests/interrupts/linux.py` and the windows console test)
/// wait for `pass 1/` to signal mid-write: a new `-v` form must keep a line printed after the file
/// is hidden and before its first write, and move the three harnesses to it.
pub(crate) const PASS_LINE: &str = "  pass 1/1: random";

pub(crate) fn fill(buf: &mut [u8]) {
    rand::rng().fill_bytes(buf);
}

#[cfg(test)]
mod tests {
    use std::hint::black_box;
    use std::time::Instant;

    use super::*;

    #[test]
    fn the_fill_is_not_a_fixed_pattern() {
        let mut buf = [0u8; 4096];
        fill(&mut buf);
        assert!(buf.iter().any(|&b| b != 0));
        assert!(buf.iter().any(|&b| b != 0xff));
    }

    #[test]
    #[ignore = "manual throughput measurement"]
    fn random_fill_throughput() {
        const KIB: usize = 1024;
        const MIB: usize = 1024 * KIB;
        const SAMPLE_MIB: usize = 256;

        for buffer_size in [4 * KIB, 64 * KIB, 256 * KIB, MIB, 4 * MIB, 8 * MIB] {
            let mut buffer = vec![0; buffer_size];
            fill(&mut buffer);
            black_box(buffer.as_slice());

            for sample in 1..=3 {
                let start = Instant::now();
                for _ in 0..(SAMPLE_MIB * MIB / buffer_size) {
                    fill(&mut buffer);
                    black_box(buffer.as_slice());
                }
                let throughput = SAMPLE_MIB as f64 / start.elapsed().as_secs_f64();
                println!(
                    "{} kib buffer, {SAMPLE_MIB} mib sample {sample}: {throughput:.2} mib/s",
                    buffer_size / KIB
                );
            }
        }
    }
}
