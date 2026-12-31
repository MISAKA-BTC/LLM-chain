//! Open a requested work leaf directly from a retained HEX64 Original journal.
use std::{
    fs::OpenOptions,
    io::{self, Read},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};
fn invalid(why: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why.to_string())
}
use super::material_request::LocalOriginalBody;
use kaspa_consensus_core::{
    Hash64,
    palw_artifact::PalwArtifactMultiproofStreamV1,
    palw_qf1::{TreeKind, hex64_terminal::hash},
    palw_tb1::{panel_material::PublicOpening, qf1_terminal_carrier::HistoryWork},
};

#[path = "managed_archive.rs"]
pub mod managed_archive;
#[path = "payload_retirement.rs"]
pub mod payload_retirement;
#[path = "provider_archive.rs"]
pub mod provider_archive;
use std::io::{BufRead, BufReader};

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Header {
    version: u32,
    chain: Option<Hash64>,
    close: Option<Hash64>,
    slot: Option<u64>,
    descriptor: Hash64,
    attempt: String,
    input_tokens: Vec<u32>,
    decode_limit: u32,
    eos: Option<u32>,
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Position {
    position: u32,
    token: u32,
    tiles: u64,
    tile_offset: Option<u64>,
    root: Hash64,
    readout_first_tile: Option<u64>,
    readout_hex: Option<String>,
}
#[derive(serde::Deserialize)]
struct End {
    claim: Hash64,
    body: LocalOriginalBody,
    answer: Vec<u32>,
}

fn row<T: serde::de::DeserializeOwned>(source: &mut impl BufRead, limit: u64) -> io::Result<T> {
    let mut bytes = Vec::new();
    source.take(limit + 1).read_until(b'\n', &mut bytes)?;
    if bytes.len() as u64 > limit || bytes.last() != Some(&b'\n') {
        return Err(invalid("oversized or incomplete Original journal row"));
    }
    Ok(serde_json::from_slice(&bytes)?)
}

fn open(directory: &Path, name: String) -> io::Result<std::fs::File> {
    OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(directory.join(name))
}

fn header(directory: &Path, claim: Hash64, work: &HistoryWork) -> io::Result<(Header, BufReader<std::fs::File>)> {
    payload_retirement::require_available(directory, claim)?;
    let file = match open(directory, format!("original-{claim}.jsonl")) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => open(directory, format!("panel-{claim}.jsonl"))?,
        file => file?,
    };
    if !file.metadata()?.is_file() {
        return Err(invalid("expected regular HEX64 Original journal"));
    }
    let mut reader = BufReader::new(file);
    let header: Header = row(&mut reader, 4096 + 11 * work.counts[0])?;
    if header.version != 1
        || header.descriptor != work.descriptor
        || header.attempt != faster_hex::hex_string(&work.attempt)
        || header.decode_limit != work.limit
        || header.eos != work.eos
        || header.input_tokens.len() as u64 != work.counts[0]
    {
        return Err(invalid("journal header differs from certified work"));
    }
    Ok((header, reader))
}

/// A supplier's journal contains the full rendered input. Authenticate the
/// selected job once against the owner's frozen job commitment.
pub(super) fn signed_job(directory: &Path, claim: Hash64, work: &HistoryWork) -> io::Result<Vec<u32>> {
    use kaspa_consensus_core::palw_prompt_ids_v1::prompt_token_ids_root_v1;
    let (header, _) = header(directory, claim, work)?;
    let first = usize::try_from(work.job_input_offset()?).map_err(invalid)?;
    let after = first.checked_add(work.job_tokens as usize).ok_or_else(|| invalid("job range overflow"))?;
    let job = header.input_tokens.get(first..after).ok_or_else(|| invalid("job outside Original input"))?;
    if job.iter().any(|id| *id >= work.decoder.vocab) || prompt_token_ids_root_v1(job).map_err(invalid)? != work.job {
        return Err(invalid("archived job differs from signed registration"));
    }
    // A journal's label32 and JSON metadata never select GC2 work. Rebuild
    // the complete input from the immutable native source before using this
    // optional local acquisition shortcut. The returned owner keeps its lease
    // through this comparison; replay later acquires its own cache owner.
    let expected = work.replay_input_tokens(job)?;
    if &*expected != header.input_tokens.as_slice() {
        return Err(invalid("archived input differs from full selected execution input"));
    }
    Ok(job.to_vec())
}

fn retained_tile(file: &mut impl Read, descriptor: Hash64, record: &Position, index: u32) -> io::Result<Vec<u8>> {
    use kaspa_consensus_core::{
        palw_artifact::artifact_leaf_parts_v1,
        palw_qf1::hex64_tiles::{TILE_DOMAIN, position_root},
    };
    let count = u32::try_from(record.tiles).map_err(invalid)?;
    let mut stream = PalwArtifactMultiproofStreamV1::new(count, &[index]).ok_or_else(|| invalid("invalid tile index"))?;
    let mut selected = None;
    let mut bytes = Vec::new();
    let mut payload = Vec::new();
    for at in 0..count {
        let mut len = [0; 2];
        file.read_exact(&mut len)?;
        let n = usize::from(u16::from_be_bytes(len));
        if n > kaspa_consensus_core::palw_tb1::panel_material::MAX_TRACE_RECORD_BYTES {
            return Err(invalid("oversized retained tile"));
        }
        bytes.resize(n, 0);
        file.read_exact(&mut bytes)?;
        let leaf = artifact_leaf_parts_v1(TILE_DOMAIN, None, 0, &bytes);
        stream.push(leaf);
        if at == index {
            selected = Some(leaf);
            payload.extend(len);
            payload.extend_from_slice(&bytes);
        }
    }
    if stream.root().map(|root| position_root(&descriptor.as_bytes(), record.position, record.tiles, root)) != Some(record.root) {
        return Err(invalid("tile archive differs from retained position"));
    }
    let leaf = selected.ok_or_else(|| invalid("missing retained tile"))?;
    for hash in stream.single_hash_path(index, leaf).ok_or_else(|| invalid("missing tile path"))? {
        payload.extend(hash.as_bytes());
    }
    Ok(payload)
}

pub fn opening(
    directory: &Path,
    claim: Hash64,
    work: &HistoryWork,
    query: PublicOpening,
    model: Option<&Path>,
) -> io::Result<Vec<u8>> {
    let (header, mut reader) = header(directory, claim, work)?;
    if let Some(index) = query.tile {
        use misaka_palw_tir_exec::{
            NoSink, TirExecutor,
            node::{TirArtifactV1, decoder_spec::DecoderSpec, decoder_trace::DecoderPositionTrace},
        };
        if query.tree != TreeKind::Trace || query.index >= work.counts[3] - 1 {
            return Err(invalid("invalid nested opening"));
        }
        if work.local_cache_until.is_some() {
            use std::io::{Seek, SeekFrom};
            let mut pos = 0;
            let record = loop {
                let r: Position = row(&mut reader, 4096 + 8 * u64::from(work.decoder.spec.width))?;
                if u64::from(r.position) != pos {
                    return Err(invalid("out-of-order archived position"));
                }
                if pos == query.index {
                    break r;
                }
                pos += 1;
            };
            let count = u32::try_from(record.tiles).map_err(invalid)?;
            if count > work.maximum_position_tiles() || index >= count {
                return Err(invalid("tile outside signed archive bound"));
            }
            let file = open(directory, format!("original-{claim}.tiles"))?;
            if !file.metadata()?.is_file() {
                return Err(invalid("expected regular tile archive"));
            }
            let mut file = BufReader::new(file);
            file.seek(SeekFrom::Start(record.tile_offset.ok_or_else(|| invalid("missing tile offset"))?))?;
            return retained_tile(&mut file, work.descriptor, &record, index);
        }
        let artifact = TirArtifactV1::open(model.ok_or(io::ErrorKind::NotFound)?).map_err(invalid)?;
        let spec = DecoderSpec::from_artifact(&artifact, work.limit, work.eos).map_err(invalid)?;
        DecoderSpec::from_hex64_preimages(&work.descriptor.as_bytes(), &spec.encode(), &work.frame).map_err(invalid)?;
        let mut exec = TirExecutor::new(artifact.plan(), artifact.params()).map_err(invalid)?;
        for pos in 0..=query.index {
            let r: Position = row(&mut reader, 4096 + 8 * u64::from(work.decoder.spec.width))?;
            if u64::from(r.position) != pos {
                return Err(invalid("out-of-order retained position"));
            }
            if pos < query.index {
                exec.step(r.token, &mut NoSink).map_err(invalid)?;
                continue;
            }
            let count = u32::try_from(r.tiles).map_err(invalid)?;
            let mut trace = DecoderPositionTrace::with_opening(r.position, count, index).map_err(invalid)?;
            exec.step(r.token, &mut trace).map_err(invalid)?;
            artifact.check_weights_unmodified().map_err(invalid)?;
            if trace.commitment(&work.descriptor.as_bytes()).map_err(invalid)? != (r.tiles, r.root) {
                return Err(invalid("independent tile differs from retained Original position"));
            }
            let proof = trace.into_opening().map_err(invalid)?;
            let (_, operand) = proof.opened.into_iter().next().ok_or_else(|| invalid("empty tile opening"))?;
            let mut payload = u16::try_from(operand.bytes.len()).map_err(invalid)?.to_be_bytes().to_vec();
            payload.extend(operand.bytes);
            for sibling in proof.siblings {
                payload.extend(sibling.as_bytes());
            }
            return Ok(payload);
        }
        return Err(invalid("absent nested opening"));
    }
    let tree = query.tree;
    let count = u32::try_from(work.counts[tree as usize - 1]).map_err(invalid)?;
    let index = u32::try_from(query.index).map_err(invalid)?;
    let mut stream = PalwArtifactMultiproofStreamV1::new(count, &[index]).ok_or_else(|| invalid("index outside retained work"))?;
    let mut target = None;
    let mut at = 0u64;
    let mut push = |bytes: &[u8]| {
        let digest = hash(b"MISAKA/PALW/TIR/hex64-work/leaf/v1", &[&[tree as u8], &at.to_le_bytes(), bytes]);
        stream.push(digest);
        if at == query.index {
            target = Some((digest, bytes.to_vec()));
        }
        at += 1;
    };
    if tree == TreeKind::Input {
        for id in header.input_tokens {
            push(&id.to_le_bytes());
        }
    }
    let positions = work.counts[3] - 1;
    let width = u64::from(work.decoder.spec.width);
    for pos in 0..positions {
        let r: Position = row(&mut reader, 4096 + 8 * width)?;
        if u64::from(r.position) != pos {
            return Err(invalid("out-of-order Original journal position"));
        }
        if tree == TreeKind::Trace {
            let mut bytes = vec![1];
            bytes.extend(r.position.to_le_bytes());
            bytes.extend(r.tiles.to_le_bytes());
            bytes.extend(r.root.as_bytes());
            bytes.push(u8::from(r.readout_first_tile.is_some()));
            if let Some(first) = r.readout_first_tile {
                bytes.extend(first.to_le_bytes());
            }
            push(&bytes);
        }
        if tree == TreeKind::Readout && pos + 1 >= work.counts[0] {
            let decision = u32::try_from(pos + 1 - work.counts[0]).map_err(invalid)?;
            let hex = r.readout_hex.ok_or_else(|| invalid("missing retained Readout row"))?;
            if hex.len() as u64 != width * 8 {
                return Err(invalid("incorrect retained Readout width"));
            }
            for (chunk, hex) in hex.as_bytes().chunks(512).enumerate() {
                let mut bytes = vec![0; 8 + hex.len() / 2];
                bytes[..4].copy_from_slice(&decision.to_le_bytes());
                bytes[4..8].copy_from_slice(&((chunk as u32) * 64).to_le_bytes());
                faster_hex::hex_decode(hex, &mut bytes[8..]).map_err(invalid)?;
                push(&bytes);
            }
        }
    }
    let end: End = row(&mut reader, 4096 + 11 * work.counts[1])?;
    if !reader.fill_buf()?.is_empty()
        || end.claim != claim
        || end.body.ticket != work.ticket
        || end.body.roots != work.roots
        || end.body.counts != work.counts
        || end.answer.len() as u64 != work.counts[1]
    {
        return Err(invalid("different retained Original"));
    }
    if tree == TreeKind::Answer {
        for id in &end.answer {
            push(&id.to_le_bytes());
        }
    }
    if tree == TreeKind::Trace {
        let last = *end.answer.last().ok_or_else(|| invalid("missing retained Answer"))?;
        let mut bytes = vec![2, u8::from(Some(last) == work.eos)];
        for value in [u32::try_from(positions).map_err(invalid)?, u32::try_from(end.answer.len()).map_err(invalid)?, work.limit, last]
        {
            bytes.extend(value.to_le_bytes());
        }
        for root in &work.roots[..3] {
            bytes.extend(root.as_bytes());
        }
        push(&bytes);
    }
    let (leaf, bytes) = target.ok_or_else(|| invalid("journal omitted requested leaf"))?;
    let path = stream.single_hash_path(index, leaf).ok_or_else(|| invalid("incorrect journal leaf count"))?;
    let mut payload = u16::try_from(bytes.len()).map_err(invalid)?.to_be_bytes().to_vec();
    payload.extend(bytes);
    for sibling in path {
        payload.extend(sibling.as_bytes());
    }
    Ok(payload)
}

#[cfg(test)]
mod retained_tests {
    use super::*;
    use kaspa_consensus_core::{
        palw_artifact::{PalwArtifactOperandV1, artifact_leaf_v1, artifact_root_v1, palw_artifact_multiproof_v1},
        palw_qf1::hex64_tiles::{TILE_DOMAIN, position_root},
    };

    #[test]
    fn retained_tile_bytes_match_materialized_paths_and_check_unselected_bytes() {
        let descriptor = Hash64::from_u64_word(7);
        let tiles: Vec<_> = [17, 1, 40, 2, 7]
            .into_iter()
            .map(|n| PalwArtifactOperandV1 { tensor_name: TILE_DOMAIN.into(), layer: None, row_start: 0, bytes: vec![n as u8; n] })
            .collect();
        let leaves: Vec<_> = tiles.iter().map(artifact_leaf_v1).collect();
        let mut archive = Vec::new();
        for (i, tile) in tiles.iter().enumerate() {
            archive.extend((tile.bytes.len() as u16).to_be_bytes());
            archive.extend_from_slice(&tile.bytes);
            let count = (i + 1) as u64;
            let root = position_root(&descriptor.as_bytes(), 3, count, artifact_root_v1(&leaves[..=i]).unwrap());
            let record = Position {
                position: 3,
                token: 0,
                tiles: count,
                tile_offset: Some(0),
                root,
                readout_first_tile: None,
                readout_hex: None,
            };
            for (at, selected) in tiles[..=i].iter().enumerate() {
                let proof = palw_artifact_multiproof_v1(&leaves[..=i], &[(at as u32, selected.clone())]).unwrap();
                let mut expected = (selected.bytes.len() as u16).to_be_bytes().to_vec();
                expected.extend_from_slice(&selected.bytes);
                for sibling in proof.siblings {
                    expected.extend(sibling.as_bytes());
                }
                assert_eq!(retained_tile(&mut archive.as_slice(), descriptor, &record, at as u32).unwrap(), expected);
            }
            assert!(retained_tile(&mut &archive[..archive.len() - 1], descriptor, &record, 0).is_err());
            let mut bad = archive.clone();
            *bad.last_mut().unwrap() ^= 1;
            assert_eq!(retained_tile(&mut bad.as_slice(), descriptor, &record, 0).unwrap_err().kind(), io::ErrorKind::InvalidData);
        }
    }
}
