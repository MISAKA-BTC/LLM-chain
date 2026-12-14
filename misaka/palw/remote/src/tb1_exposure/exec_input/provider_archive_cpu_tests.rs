//! Differential checks for the provider's one-pass tile verification.
use super::*;
use kaspa_consensus_core::palw_artifact::artifact_leaf_parts_v1;
use std::time::Instant;

fn original(bytes: &[u8]) -> Hash64 {
    artifact_leaf_parts_v1(TILE_DOMAIN, None, 0, bytes)
}

#[test]
fn prefix_reuse_matches_original_for_all_lengths_and_changed_payloads() {
    let mut leaf = TileLeaf::default();
    let mut payload = vec![0; MAX_TRACE_RECORD_BYTES];
    for len in 0..=payload.len() {
        let bytes = &mut payload[..len];
        for value in [0x55, 0xaa] {
            bytes.fill(value);
            assert_eq!(leaf.hash(bytes), original(bytes), "len={len}");
        }
    }
}

fn scan(
    input: &[u8],
    manifest: &ArchiveFile,
    positions: usize,
    tiles: u64,
    mut leaf: impl FnMut(&[u8]) -> Hash64,
) -> io::Result<Vec<Hash64>> {
    let mut source = BufReader::with_capacity(
        128 * 1024,
        DigestReader { inner: input, digest: blake2b_simd::Params::new().hash_length(64).to_state() },
    );
    let mut operand = Vec::new();
    let mut offset = 0;
    let mut roots = Vec::with_capacity(positions);
    for _ in 0..positions {
        let tree = read_position_tiles(&mut source, tiles, &mut operand, &mut offset, &mut leaf)?;
        roots.push(tree.root().unwrap());
    }
    finish_archive(source, manifest, offset)?;
    Ok(roots)
}

fn manifest(bytes: &[u8]) -> ArchiveFile {
    ArchiveFile { bytes: bytes.len() as u64, digest: Hash64::from_bytes(*blake2b_simd::blake2b(bytes).as_array()) }
}

#[test]
fn prefix_reuse_preserves_odd_trees_and_rejects_invalid_frames() {
    let bytes = [0, 1, 1, 0, 1, 2, 0, 0, 0, 2, 3, 4, 0, 2, 5, 6, 0, 1, 7];
    let file = manifest(&bytes);
    let compare = |input: &[u8], expected: &ArchiveFile| {
        let mut leaf = TileLeaf::default();
        let old = scan(input, expected, 2, 3, original).map_err(|e| e.kind());
        let new = scan(input, expected, 2, 3, |b| leaf.hash(b)).map_err(|e| e.kind());
        assert_eq!(old, new);
        new
    };
    let roots = compare(&bytes, &file).unwrap();
    let mut changed = bytes;
    changed[5] ^= 1;
    assert!(compare(&changed, &file).is_err());
    let altered = compare(&changed, &manifest(&changed)).unwrap();
    assert_ne!(altered[0], roots[0]);
    assert_eq!(altered[1], roots[1]);
    for end in 0..bytes.len() {
        assert!(compare(&bytes[..end], &manifest(&bytes[..end])).is_err());
    }
    let mut oversized = bytes;
    oversized[..2].copy_from_slice(&u16::MAX.to_be_bytes());
    assert!(compare(&oversized, &manifest(&oversized)).is_err());
}

// PLANS.md reports 98 positions, 2,038,400 tiles and 343,216,384 bytes.
// A synthetic fixture matches those totals only. Supply a retained .tiles
// file to measure the real order of frame lengths. Exclude file I/O.
#[test]
#[ignore = "release CPU benchmark, 343 MB in memory and 100 paired samples"]
fn smol_trace_prefix_benchmark() {
    const SIZE: usize = 343_216_384;
    const POSITIONS: usize = 98;
    const TILES: u64 = 20_800;
    let path = std::env::var_os("PALW_SMOL_TILES");
    let bytes = if let Some(path) = &path {
        let file = std::fs::File::open(path).unwrap();
        assert_eq!(file.metadata().unwrap().len(), SIZE as u64);
        let mut bytes = vec![0; SIZE];
        file.take(SIZE as u64).read_exact(&mut bytes).unwrap();
        bytes
    } else {
        let mut bytes = Vec::with_capacity(SIZE);
        for position in 0..POSITIONS {
            for tile in 0..TILES {
                let len: u16 = if tile < 2336 { 280 } else { 152 };
                bytes.extend(len.to_be_bytes());
                bytes.resize(bytes.len() + usize::from(len), (position as u64 + tile) as u8);
            }
        }
        bytes
    };
    assert_eq!(bytes.len(), SIZE);
    let file = manifest(&bytes);
    let run = |cached| {
        let start = Instant::now();
        let roots = if cached {
            let mut leaf = TileLeaf::default();
            scan(&bytes, &file, POSITIONS, TILES, |b| leaf.hash(b))
        } else {
            scan(&bytes, &file, POSITIONS, TILES, original)
        }
        .unwrap();
        (start.elapsed().as_micros(), roots)
    };
    let (_, expected) = run(false);
    assert_eq!(run(true).1, expected);
    let mut samples = [Vec::new(), Vec::new()];
    for i in 0..100 {
        let first = i % 2 == 0;
        for cached in [first, !first] {
            let (elapsed, roots) = run(cached);
            assert_eq!(roots, expected);
            samples[usize::from(cached)].push(elapsed);
        }
    }
    for (variant, mut times) in ["original", "cached"].into_iter().zip(samples) {
        times.sort_unstable();
        eprintln!(
            "variant={variant} real={} bytes={SIZE} digest={} samples=100 p50_us={} p95_us={} p99_us={}",
            path.is_some(),
            file.digest,
            times[49],
            times[94],
            times[98]
        );
    }
}
