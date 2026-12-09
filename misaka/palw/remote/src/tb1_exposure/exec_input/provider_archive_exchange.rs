//! Send and receive archive bytes over an already established byte stream.
use super::{
    ArchiveFile, ProviderArchiveV1, invalid,
    staging::StagingArchive,
    transport::{
        ArchiveChunk, ArchivePart, ArchiveReceipt, ArchiveSession, CHUNK_BYTES,
        SignedArchiveMessage, Signer,
    },
};
use kaspa_consensus_core::{Hash64, palw_tb1::qf1_terminal_carrier::HistoryWork};
use std::{
    io::{self, Read, Seek, SeekFrom, Write},
    path::Path,
};

pub struct SelectedArchive {
    pub chain: Hash64,
    pub work: HistoryWork,
    pub owner_key: Vec<u8>,
    pub provider_key: Vec<u8>,
}

pub fn read_manifest(stream: &mut impl Read) -> io::Result<ProviderArchiveV1> {
    let mut length = [0; 2];
    stream.read_exact(&mut length)?;
    let len = u16::from_be_bytes(length) as usize;
    if !(1..=4096).contains(&len) {
        return Err(invalid("malformed provider archive manifest"));
    }
    let mut bytes = vec![0; len];
    stream.read_exact(&mut bytes)?;
    Ok(serde_json::from_slice(&bytes)?)
}

pub fn receive(
    stream: &mut (impl Read + Write),
    root: &Path,
    manifest: ProviderArchiveV1,
    selection: SelectedArchive,
    nonce: [u8; 32],
    sign: Signer<'_>,
    still_selected: impl Fn() -> io::Result<()>,
) -> io::Result<()> {
    manifest.check_sizes(&selection.work)?;
    let session = ArchiveSession::new(selection.chain, &manifest, nonce)?;
    let challenge = SignedArchiveMessage::challenge(&session, sign)?;
    challenge.verify_challenge(selection.chain, &manifest, &selection.provider_key)?;
    challenge.write_frame(stream)?;
    SignedArchiveMessage::read_frame(stream)?.verify_authorize(&session, &selection.owner_key)?;
    still_selected()?;
    let journal_bytes = manifest.journal.bytes;
    let tile_bytes = manifest.tiles.as_ref().map_or(0, |file| file.bytes);
    let store = StagingArchive::open(root, manifest.clone(), &selection.work)?;
    loop {
        let mut receipt = store.receipt(session.clone())?;
        if !receipt.complete
            && receipt.journal_offset == journal_bytes
            && receipt.tiles_offset == tile_bytes
        {
            store.finish(selection.chain, &selection.work, &still_selected)?;
            receipt = store.receipt(session.clone())?;
        }
        if receipt.complete {
            still_selected()?;
        }
        SignedArchiveMessage::receipt(&receipt, sign)?.write_frame(stream)?;
        if receipt.complete {
            return Ok(());
        }
        let chunk = SignedArchiveMessage::read_frame(stream)?.verify_upload(
            &session,
            &manifest,
            &selection.owner_key,
        )?;
        let expected = match chunk.part {
            ArchivePart::Journal => receipt.journal_offset,
            ArchivePart::Tiles => receipt.tiles_offset,
        };
        if chunk.offset != expected {
            return Err(invalid(
                "archive chunk differs from the provider's requested offset",
            ));
        }
        store.accept(&session, chunk)?;
    }
}

pub fn send(
    stream: &mut (impl Read + Write),
    directory: &Path,
    manifest: &ProviderArchiveV1,
    chain: Hash64,
    provider_key: &[u8],
    sign: Signer<'_>,
) -> io::Result<()> {
    let bytes = serde_json::to_vec(manifest)?;
    if bytes.len() > 4096 {
        return Err(invalid("oversized provider archive manifest"));
    }
    stream.write_all(&(bytes.len() as u16).to_be_bytes())?;
    stream.write_all(&bytes)?;
    let session = SignedArchiveMessage::read_frame(stream)?.verify_challenge(
        chain,
        manifest,
        provider_key,
    )?;
    SignedArchiveMessage::authorize(&session, sign)?.write_frame(stream)?;
    let mut journal = super::super::open(directory, format!("original-{}.jsonl", manifest.claim))?;
    let mut tiles = manifest
        .tiles
        .as_ref()
        .map(|_| super::super::open(directory, format!("original-{}.tiles", manifest.claim)))
        .transpose()?;
    let mut expected_receipt = None;
    loop {
        let receipt = SignedArchiveMessage::read_frame(stream)?.verify_receipt(
            &session,
            manifest,
            provider_key,
        )?;
        if expected_receipt.is_some_and(|expected| expected != offsets(&receipt)) {
            return Err(invalid("provider receipt skipped or rewound an upload"));
        }
        if receipt.complete {
            return Ok(());
        }
        let (source, part, offset, total) = if receipt.journal_offset < manifest.journal.bytes {
            (
                &mut journal,
                ArchivePart::Journal,
                receipt.journal_offset,
                manifest.journal.bytes,
            )
        } else {
            let total = manifest
                .tiles
                .as_ref()
                .ok_or_else(|| invalid("missing archive completion receipt"))?
                .bytes;
            if receipt.tiles_offset >= total {
                return Err(invalid("missing archive completion receipt"));
            }
            (
                tiles
                    .as_mut()
                    .ok_or_else(|| invalid("missing tile source"))?,
                ArchivePart::Tiles,
                receipt.tiles_offset,
                total,
            )
        };
        let len = (total - offset).min(CHUNK_BYTES as u64) as usize;
        source.seek(SeekFrom::Start(offset))?;
        let mut bytes = vec![0; len];
        source.read_exact(&mut bytes)?;
        let chunk = ArchiveChunk {
            session: session.clone(),
            part,
            offset,
            bytes,
        };
        let end = chunk.check_bounds(&session, manifest)?;
        expected_receipt = Some(match part {
            ArchivePart::Journal => (end, receipt.tiles_offset),
            ArchivePart::Tiles => (receipt.journal_offset, end),
        });
        SignedArchiveMessage::upload(&chunk, sign)?.write_frame(stream)?;
    }
}

pub fn local_file(directory: &Path, name: String, maximum: u64) -> io::Result<ArchiveFile> {
    let file = super::super::open(directory, name)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > maximum {
        return Err(invalid(
            "local file exceeds the selected archive size bound",
        ));
    }
    let mut digest = blake2b_simd::Params::new().hash_length(64).to_state();
    let bytes = io::copy(
        &mut file.take(meta.len() + 1),
        &mut super::DigestWriter(&mut digest),
    )?;
    if bytes != meta.len() {
        return Err(invalid("local file changed while preparing the archive"));
    }
    let digest = Hash64::from_bytes(
        digest
            .finalize()
            .as_bytes()
            .try_into()
            .expect("64-byte file digest"),
    );
    Ok(ArchiveFile { bytes, digest })
}

fn offsets(receipt: &ArchiveReceipt) -> (u64, u64) {
    (receipt.journal_offset, receipt.tiles_offset)
}
