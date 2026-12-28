//! Verify provider-local files against the Original on the provider's selected chain.
use super::{Header, Position, header, invalid, open, row};

#[path = "provider_archive_exchange.rs"]
pub mod exchange;
#[path = "provider_archive_staging.rs"]
pub mod staging;
#[path = "provider_archive_transport.rs"]
pub mod transport;
use kaspa_consensus_core::{
    Hash64,
    palw_artifact::{PalwArtifactLeafHasherV1, PalwArtifactMerkleFrontierV1},
    palw_qf1::{
        TreeKind,
        hex64_tiles::{TILE_DOMAIN, position_root},
    },
    palw_tb1::{
        panel_material::{MAX_TRACE_RECORD_BYTES, PublicOpening, authenticate_direct_opening},
        qf1_terminal_carrier::HistoryWork,
    },
};
use std::{
    io::{self, BufReader, Read, Write},
    path::Path,
};

#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct ArchiveFile {
    pub bytes: u64,
    pub digest: Hash64,
}

/// Manifest digest covers the exact contents placed under provider custody.
/// Only the fixed archive names derived from claim are opened.
#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProviderArchiveV1 {
    pub genesis: Hash64,
    pub close: Hash64,
    pub slot: u64,
    pub claim: Hash64,
    pub original_block: Hash64,
    pub journal: ArchiveFile,
    pub tiles: Option<ArchiveFile>,
}

impl ProviderArchiveV1 {
    pub fn from_local(
        directory: &Path,
        genesis: Hash64,
        close: Hash64,
        slot: u64,
        claim: Hash64,
        work: &HistoryWork,
    ) -> io::Result<Self> {
        let _pins = super::managed_archive::read_payloads(directory, claim)?;
        let mut manifest = Self {
            genesis,
            close,
            slot,
            claim,
            original_block: work.original_block,
            journal: ArchiveFile {
                bytes: 0,
                digest: Hash64::default(),
            },
            tiles: None,
        };
        let (journal_limit, tiles_limit) = Self::bounds(work)?;
        manifest.journal =
            exchange::local_file(directory, format!("original-{claim}.jsonl"), journal_limit)?;
        if work.local_cache_until.is_some() {
            manifest.tiles = Some(exchange::local_file(
                directory,
                format!("original-{claim}.tiles"),
                tiles_limit,
            )?);
        }
        manifest.check_sizes(work)?;
        Ok(manifest)
    }

    pub fn commitment(&self) -> Hash64 {
        let mut digest = blake2b_simd::Params::new()
            .hash_length(64)
            .key(b"MISAKA/PALW/QF1/PANEL-ARCHIVE/V1")
            .to_state();
        for id in [self.genesis, self.close, self.claim, self.original_block] {
            digest.update(id.as_byte_slice());
        }
        digest.update(&self.slot.to_le_bytes());
        for file in std::iter::once(Some(&self.journal)).chain(std::iter::once(self.tiles.as_ref()))
        {
            digest.update(&[u8::from(file.is_some())]);
            if let Some(file) = file {
                digest.update(&file.bytes.to_le_bytes());
                digest.update(file.digest.as_byte_slice());
            }
        }
        Hash64::from_bytes(
            digest
                .finalize()
                .as_bytes()
                .try_into()
                .expect("64-byte archive digest"),
        )
    }

    /// Check disk bounds before allocating any storage.
    pub fn check_sizes(&self, work: &HistoryWork) -> io::Result<()> {
        if self.original_block != work.original_block
            || self.tiles.is_some() != work.local_cache_until.is_some()
        {
            return Err(invalid(
                "archive differs from selected Original retention terms",
            ));
        }
        let (journal_limit, tile_limit) = Self::bounds(work)?;
        if self.journal.bytes == 0 || self.journal.bytes > journal_limit {
            return Err(invalid("archive journal exceeds its selected size bound"));
        }
        if self
            .tiles
            .as_ref()
            .is_some_and(|file| file.bytes == 0 || file.bytes > tile_limit)
        {
            return Err(invalid("archive tiles exceed their selected size bound"));
        }
        Ok(())
    }

    fn bounds(work: &HistoryWork) -> io::Result<(u64, u64)> {
        let [inputs, answers, _, trace] = work.counts;
        let positions = trace
            .checked_sub(1)
            .ok_or_else(|| invalid("missing trace positions"))?;
        let header_bytes = inputs.checked_mul(11).and_then(|n| n.checked_add(4096));
        let end_bytes = answers.checked_mul(11).and_then(|n| n.checked_add(4096));
        let row_bytes = 4096 + 8 * u64::from(work.decoder.spec.width);
        let max_journal = positions
            .checked_mul(row_bytes)
            .and_then(|n| n.checked_add(header_bytes?))
            .and_then(|n| n.checked_add(end_bytes?))
            .ok_or_else(|| invalid("archive journal bound overflow"))?;
        let max_tiles = positions
            .checked_mul(u64::from(work.maximum_position_tiles()))
            .and_then(|n| n.checked_mul((MAX_TRACE_RECORD_BYTES + 2) as u64))
            .ok_or_else(|| invalid("archive tile bound overflow"))?;
        Ok((max_journal, max_tiles))
    }

    /// The caller supplies a work view derived from selected, authenticated
    /// Original and EXEC bodies, and additionally binds genesis, close and slot.
    /// The files must be in a private, completed and immutable provider directory.
    pub fn validate(&self, directory: &Path, chain: Hash64, work: &HistoryWork) -> io::Result<()> {
        let _pins = super::managed_archive::read_payloads(directory, self.claim)?;
        self.check_sizes(work)?;
        let (max_journal, max_tiles) = Self::bounds(work)?;
        let positions = work.counts[3] - 1;
        let row_bytes = 4096 + 8 * u64::from(work.decoder.spec.width);
        verify_file(
            directory,
            format!("original-{}.jsonl", self.claim),
            &self.journal,
            max_journal,
        )?;
        let (journal, mut rows): (Header, _) = header(directory, self.claim, work)?;
        if journal.chain != Some(chain)
            || journal.close != Some(self.close)
            || journal.slot != Some(self.slot)
        {
            return Err(invalid("journal differs from selected registration"));
        }
        // Opening one leaf in each stream scans its entire input. Verify each
        // resulting Merkle path under the four selected Original roots.
        for tree in [
            TreeKind::Input,
            TreeKind::Answer,
            TreeKind::Readout,
            TreeKind::Trace,
        ] {
            let query = PublicOpening {
                tree,
                index: 0,
                tile: None,
            };
            let payload =
                super::opening(directory, self.claim, work, query, None)?;
            authenticate_direct_opening(work, query, None, &payload)
                .ok_or_else(|| invalid("archive differs from an Original commitment"))?;
        }
        if let Some(file) = &self.tiles {
            let name = format!("original-{}.tiles", self.claim);
            // Digest the exact bytes consumed by the Trace verifier, including
            // the length prefixes. Do not reopen the path for a second scan.
            let mut source = archive_reader(directory, name, file, max_tiles)?;
            let mut tile_leaf = TileLeaf::default();
            let mut operand = Vec::new();
            let mut offset = 0;
            for index in 0..positions {
                let record: Position = row(&mut rows, row_bytes)?;
                if u64::from(record.position) != index
                    || record.tile_offset != Some(offset)
                    || record.tiles == 0
                    || record.tiles > u64::from(work.maximum_position_tiles())
                {
                    return Err(invalid("invalid archive position or tile offset"));
                }
                let frontier = read_position_tiles(
                    &mut source,
                    record.tiles,
                    &mut operand,
                    &mut offset,
                    |bytes| tile_leaf.hash(bytes),
                )?;
                if frontier.root().map(|root| {
                    position_root(
                        &work.descriptor.as_bytes(),
                        record.position,
                        record.tiles,
                        root,
                    )
                }) != Some(record.root)
                {
                    return Err(invalid(
                        "archive tiles differ from the selected Trace position",
                    ));
                }
            }
            finish_archive(source, file, offset)?;
        }
        Ok(())
    }
}

// The decoder emits runs of equal-width tiles. Keep only the last keyed
// prefix, including its declared length. No operand bytes enter this state.
#[derive(Default)]
struct TileLeaf {
    prefix: Option<(usize, PalwArtifactLeafHasherV1)>,
}

impl TileLeaf {
    fn hash(&mut self, bytes: &[u8]) -> Hash64 {
        let len = bytes.len();
        if self.prefix.as_ref().is_none_or(|(previous, _)| *previous != len) {
            self.prefix = Some((len, PalwArtifactLeafHasherV1::new(TILE_DOMAIN, None, 0, len as u32)));
        }
        let mut leaf = self.prefix.as_ref().expect("initialized tile prefix").1.clone();
        leaf.update(bytes);
        leaf.finish().expect("prefix length matches the bounded tile")
    }
}

fn read_position_tiles(
    source: &mut impl Read,
    tiles: u64,
    operand: &mut Vec<u8>,
    offset: &mut u64,
    mut leaf: impl FnMut(&[u8]) -> Hash64,
) -> io::Result<PalwArtifactMerkleFrontierV1> {
    let mut frontier = PalwArtifactMerkleFrontierV1::default();
    for _ in 0..tiles {
        let mut len = [0; 2];
        source.read_exact(&mut len)?;
        let len = usize::from(u16::from_be_bytes(len));
        if len > MAX_TRACE_RECORD_BYTES {
            return Err(invalid("oversized retained tile"));
        }
        operand.resize(len, 0);
        source.read_exact(operand)?;
        frontier.push(leaf(operand));
        *offset += (len + 2) as u64;
    }
    Ok(frontier)
}

#[cfg(test)]
#[path = "provider_archive_cpu_tests.rs"]
mod cpu_tests;

struct DigestReader<R> {
    inner: R,
    digest: blake2b_simd::State,
}

impl<R: Read> Read for DigestReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.digest.update(&buf[..n]);
        Ok(n)
    }
}

fn finish_archive<R: Read>(
    mut source: BufReader<DigestReader<R>>,
    expected: &ArchiveFile,
    consumed: u64,
) -> io::Result<()> {
    // Check the parser position and buffered EOF separately. Read-ahead
    // may already have hashed a suffix the parser never consumed.
    if consumed != expected.bytes || source.read(&mut [0u8; 1])? != 0 {
        return Err(invalid("archive file length does not match manifest"));
    }
    if source.get_ref().digest.finalize().as_bytes() != expected.digest.as_byte_slice() {
        return Err(invalid("archive file digest does not match manifest"));
    }
    Ok(())
}

fn verify_file(
    directory: &Path,
    name: String,
    expected: &ArchiveFile,
    maximum: u64,
) -> io::Result<()> {
    let mut source = archive_reader(directory, name, expected, maximum)?;
    let n = io::copy(&mut source, &mut io::sink())?;
    finish_archive(source, expected, n)
}

fn archive_reader(
    directory: &Path,
    name: String,
    expected: &ArchiveFile,
    maximum: u64,
) -> io::Result<BufReader<DigestReader<io::Take<std::fs::File>>>> {
    if expected.bytes == 0 || expected.bytes > maximum {
        return Err(invalid("archive file exceeds its authenticated size bound"));
    }
    let file = open(directory, name)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() != expected.bytes {
        return Err(invalid("archive file length does not match manifest"));
    }
    Ok(BufReader::with_capacity(128 * 1024, DigestReader {
        inner: file.take(expected.bytes.saturating_add(1)),
        digest: blake2b_simd::Params::new().hash_length(64).to_state(),
    }))
}

struct DigestWriter<'a>(&'a mut blake2b_simd::State);
impl Write for DigestWriter<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buffered_digest_rejects_unparsed_suffix_and_growth() {
        let bytes = b"abc";
        let file = ArchiveFile {
            bytes: 3,
            digest: Hash64::from_bytes(blake2b_simd::blake2b(bytes).as_bytes().try_into().unwrap()),
        };
        let verify = |input: &[u8], count: usize| {
            let mut reader = BufReader::new(DigestReader {
                inner: input,
                digest: blake2b_simd::Params::new().hash_length(64).to_state(),
            });
            reader.read_exact(&mut [0; 3][..count])?;
            finish_archive(reader, &file, count as u64)
        };
        assert!(verify(bytes, 3).is_ok());
        assert!(verify(bytes, 2).is_err());
        assert!(verify(b"abcd", 3).is_err());
        assert!(verify(b"abd", 3).is_err());
        assert!(verify(b"ab", 3).is_err());
    }

    #[test]
    fn content_commitment_binds_original_slot_and_both_files() {
        let file = ArchiveFile {
            bytes: 3,
            digest: Hash64::from_u64_word(1),
        };
        let original = ProviderArchiveV1 {
            genesis: Hash64::from_u64_word(2),
            close: Hash64::from_u64_word(3),
            slot: 1,
            claim: Hash64::from_u64_word(4),
            original_block: Hash64::from_u64_word(5),
            journal: file.clone(),
            tiles: Some(file),
        };
        let mut other = original.clone();
        other.original_block = Hash64::from_u64_word(6);
        assert_ne!(other.commitment(), original.commitment());
        other = original.clone();
        other.slot += 1;
        assert_ne!(other.commitment(), original.commitment());
        other = original.clone();
        other.tiles.as_mut().unwrap().bytes += 1;
        assert_ne!(other.commitment(), original.commitment());
        other = original.clone();
        other.journal.digest = Hash64::from_u64_word(7);
        assert_ne!(other.commitment(), original.commitment());
    }

    #[test]
    fn provider_local_file_must_match_bound_size_and_digest_and_cannot_be_a_symlink() {
        let root = tempfile::tempdir().unwrap();
        let bytes = b"archive";
        std::fs::write(root.path().join("material"), bytes).unwrap();
        let mut expected = ArchiveFile {
            bytes: bytes.len() as u64,
            digest: Hash64::from_bytes(blake2b_simd::blake2b(bytes).as_bytes().try_into().unwrap()),
        };
        let verify = |file: &str, expected: &ArchiveFile, cap| {
            verify_file(root.path(), file.into(), expected, cap)
        };
        assert!(verify("material", &expected, expected.bytes).is_ok());
        assert!(verify("material", &expected, expected.bytes - 1).is_err());
        std::os::unix::fs::symlink(root.path().join("material"), root.path().join("link")).unwrap();
        assert!(verify("link", &expected, expected.bytes).is_err());
        expected.digest = Hash64::default();
        assert!(verify("material", &expected, expected.bytes).is_err());
    }
}
