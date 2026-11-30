//! the overwrite patterns: the bytes each pass writes, and the fill of a buffer with them.

use rand::Rng;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pattern {
    Zeros,
    Ones,
    Random,
}

impl Pattern {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Pattern::Zeros => "zeros",
            Pattern::Ones => "ones",
            Pattern::Random => "random",
        }
    }
}

/// zeros, then ones, then random data, repeated. the last pass is always random,
/// so the final content is not a recognizable fixed pattern.
pub(crate) fn pattern_for_pass(pass: u32, passes: u32) -> Pattern {
    if pass + 1 == passes {
        return Pattern::Random;
    }
    match pass % 3 {
        0 => Pattern::Zeros,
        1 => Pattern::Ones,
        _ => Pattern::Random,
    }
}

pub(crate) fn fill(buf: &mut [u8], pattern: Pattern) {
    match pattern {
        Pattern::Zeros => buf.fill(0x00),
        Pattern::Ones => buf.fill(0xFF),
        Pattern::Random => rand::rng().fill_bytes(buf),
    }
}

#[cfg(test)]
mod tests {
    use std::hint::black_box;
    use std::time::Instant;

    use super::*;

    #[test]
    fn pattern_sequence_ends_with_random() {
        assert_eq!(pattern_for_pass(0, 1), Pattern::Random);
        assert_eq!(pattern_for_pass(0, 3), Pattern::Zeros);
        assert_eq!(pattern_for_pass(1, 3), Pattern::Ones);
        assert_eq!(pattern_for_pass(2, 3), Pattern::Random);
    }

    #[test]
    #[ignore = "manual throughput measurement"]
    fn random_fill_throughput() {
        const KIB: usize = 1024;
        const MIB: usize = 1024 * KIB;
        const SAMPLE_MIB: usize = 256;

        for buffer_size in [4 * KIB, 64 * KIB, 256 * KIB, MIB, 4 * MIB, 8 * MIB] {
            let mut buffer = vec![0; buffer_size];
            fill(&mut buffer, Pattern::Random);
            black_box(buffer.as_slice());

            for sample in 1..=3 {
                let start = Instant::now();
                for _ in 0..(SAMPLE_MIB * MIB / buffer_size) {
                    fill(&mut buffer, Pattern::Random);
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
