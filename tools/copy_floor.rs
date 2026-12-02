//! Harness calibration only: hot byte copies, not Luau snapshots or ticks.
use std::{hint::black_box, time::Instant};

fn nearest_rank(sorted: &[u128], percentile: usize) -> u128 {
    sorted[(sorted.len() * percentile).div_ceil(100) - 1]
}

// Counter-based fixture: identical byte representation on every host.
fn fixture(mib: usize) -> Vec<u8> {
    let mut bytes = vec![0; mib * 1024 * 1024];
    for (i, chunk) in bytes.chunks_exact_mut(4).enumerate() {
        chunk.copy_from_slice(&(i as u32).to_le_bytes());
    }
    bytes
}

fn main() {
    println!("case,mib,samples,p50_ns,p95_ns");
    for mib in [1, 2, 4, 8, 16] {
        let src = fixture(mib);
        let mut dst = vec![0; src.len()];
        let mut copy = || {
            let start = Instant::now();
            black_box(&mut dst[..]).copy_from_slice(black_box(&src[..]));
            start.elapsed().as_nanos()
        };
        for _ in 0..8 {
            black_box(copy());
        }
        let mut samples: Vec<_> = (0..101).map(|_| copy()).collect();
        assert_eq!(dst, src);
        samples.sort_unstable();
        println!(
            "hot-copy-v1,{mib},{},{},{}",
            samples.len(),
            nearest_rank(&samples, 50),
            nearest_rank(&samples, 95)
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calibration_payload_matches_same_golden_on_every_host() {
        let bytes = fixture(1);
        assert_eq!(&bytes[..8], &[0, 0, 0, 0, 1, 0, 0, 0]);
        assert_eq!(&bytes[1020..1028], &[255, 0, 0, 0, 0, 1, 0, 0]);
        assert_eq!(&bytes[bytes.len() - 4..], &[255, 255, 3, 0]);
    }

    #[test]
    fn nearest_rank_handles_single_even_and_nonintegral_ranks() {
        assert_eq!(nearest_rank(&[7], 95), 7);
        assert_eq!(nearest_rank(&[1, 9], 50), 1);
        let values: Vec<_> = (1..=101).collect();
        assert_eq!(nearest_rank(&values, 50), 51);
        assert_eq!(nearest_rank(&values, 95), 96);
    }
}
