//! Selected PANEL material requests use the committed Original envelope and seat key.
use super::{ConsensusApi, Hash64, MLDSA87Signature, invalid, io};
use kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardReference;
use kaspa_consensus_core::palw_tb1::qf1_original_carrier::{QF1_ORIGINAL_BODY_BYTES, Qf1OriginalCarrier};
use kaspa_consensus_core::tx::{TransactionOutpoint, UtxoEntry};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy)]
pub enum EndOpening {
    LastReadoutChunk,
    End,
}

fn on_material_branch(native: &dyn ConsensusApi, block: Hash64, tip: Hash64) -> io::Result<bool> {
    use kaspa_consensus_core::errors::consensus::ConsensusError;
    native.is_chain_ancestor_of(block, tip).map_err(|error| match error {
        ConsensusError::BlockNotFound(_) | ConsensusError::MissingData(_) => io::Error::new(io::ErrorKind::WouldBlock, error),
        other => io::Error::other(other),
    })
}

fn original_material_terms(
    native: &dyn ConsensusApi,
    tip: Hash64,
    claim: Hash64,
    block: Hash64,
) -> io::Result<(Moe2AwardReference, u64)> {
    match material_reference::available_body(native, block)? {
        Some(block) => {
            let reference =
                Moe2AwardReference::from_transactions(block.transactions.iter()).map_err(|error| invalid(error.reason()))?;
            Ok((reference, decode_published_qf1_original(&block)?.0.counts[3]))
        }
        None => material_reference::retained_terms(native, tip, claim, block),
    }
}

/// Prepare a shared request from a discovered claim ID. No selected-seat credential is required.
pub fn public_end_material_request(
    native: &dyn ConsensusApi,
    tip: Hash64,
    claim: Hash64,
    record: kaspa_consensus_core::palw_tb1::panel_material::PublicEndRecord,
) -> io::Result<Option<[Vec<u8>; 2]>> {
    let epoch = crate::tb1_exposure::stable_import_epoch(native)?;
    let Some(block) = native.palw_qf1_public_end_original(tip, claim, record)? else { return Ok(None) };
    if !on_material_branch(native, block, tip)? {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    let (reference, count) = original_material_terms(native, tip, claim, block)?;
    let index = count.checked_sub(record as u64).ok_or_else(|| invalid("public End position outside trace"))?;
    if reference.claim != claim {
        return Err(invalid("public End request belongs to another claim"));
    }
    if native.get_sink() != tip || crate::tb1_exposure::stable_import_epoch(native)? != epoch {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    if native.palw_qf1_deadlines(tip, claim)?.is_some() {
        use kaspa_consensus_core::{palw_qf1::TreeKind, palw_tb1::panel_material::PublicOpening};
        return native.palw_qf1_public_opening_request(tip, claim, &[PublicOpening { tree: TreeKind::Trace, index, tile: None }]);
    }
    Ok(Some([record.encode(claim, index), reference.encode().to_vec()]))
}

/// Prepare both carriers of a material request from a local EXEC slot and seat key.
/// The selected ledger supplies the Original, draw and one-request-per-actor status.
pub fn end_material_request(
    native: &dyn ConsensusApi,
    close: Hash64,
    slot: u64,
    opening: EndOpening,
    key: &libcrux_ml_dsa::ml_dsa_87::MLDSA87KeyPair,
    entropy: [u8; 32],
) -> io::Result<Option<(Vec<u8>, Moe2AwardReference)>> {
    let tip = native.get_sink();
    let actor = kaspa_consensus_core::palw_tb1::panel_reply_carrier::actor_id(&key.verification_key);
    let Some(draw) = native.palw_qf1_material_duty(tip, close, slot, actor)? else { return Ok(None) };
    let signed = end_material_request_for_draw(native, tip, &draw, opening, key, entropy)?;
    if (signed.1.close, signed.1.slot) != (close, slot) {
        return Err(invalid("QF1 material request differs from the admitted EXEC slot"));
    }
    Ok(Some(signed))
}

/// Prepare a request discovered by scanning the selected draw rows. Resolve the
/// slot and close from the accepted Original and recheck the duty before signing.
pub fn end_material_request_for_draw(
    native: &dyn ConsensusApi,
    tip: Hash64,
    draw: &kaspa_consensus_core::palw_tb1::panel_reply_carrier::PanelReplayDuty,
    opening: EndOpening,
    key: &libcrux_ml_dsa::ml_dsa_87::MLDSA87KeyPair,
    entropy: [u8; 32],
) -> io::Result<(Vec<u8>, Moe2AwardReference)> {
    use kaspa_consensus_core::palw_tb1::{
        panel_material::{MATERIAL_REQUEST_DOMAIN, encode_material_request, material_request_message},
        panel_reply_carrier::actor_id,
    };
    let epoch = crate::tb1_exposure::stable_import_epoch(native)?;
    if native.get_sink() != tip {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    let actor = actor_id(&key.verification_key);
    if !on_material_branch(native, draw.original_block, tip)? {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    let (reference, count) = original_material_terms(native, tip, draw.original, draw.original_block)?;
    if reference.claim != draw.original {
        return Err(invalid("QF1 material request differs from the admitted Original"));
    }
    if native.palw_qf1_material_duty(tip, reference.close, reference.slot, actor)?.as_ref() != Some(draw) {
        return Err(invalid("QF1 material duty is no longer assigned to this seat"));
    }
    let offset = match opening {
        EndOpening::LastReadoutChunk => 2,
        EndOpening::End => 1,
    };
    let index = count.checked_sub(offset).ok_or_else(|| invalid("QF1 terminal opening outside trace"))?;
    let mut service = draw.clone();
    if let Some(clocks) = native.palw_qf1_deadlines(tip, draw.original)? {
        service.deadline = clocks.hard_until.checked_add(1).ok_or(io::ErrorKind::InvalidData)?;
    }
    let message = material_request_message(&service, actor, index);
    let signature = libcrux_ml_dsa::ml_dsa_87::sign(&key.signing_key, &message, MATERIAL_REQUEST_DOMAIN, entropy)
        .map_err(|_| invalid("QF1 material request signing failed"))?;
    if native.get_sink() != tip || crate::tb1_exposure::stable_import_epoch(native)? != epoch {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok((encode_material_request(&key.verification_key, index, &signature), reference))
}

/// Answer from the source's retained terminal disclosure and the selected
/// request. Admission binds its settlement reference to the accepted Original.
pub fn end_material_reply<D: AsRef<[u8]>>(
    native: &dyn ConsensusApi,
    tip: Hash64,
    original: Hash64,
    actor: Hash64,
    load: impl FnOnce() -> io::Result<D>,
) -> io::Result<Option<(Vec<u8>, Moe2AwardReference)>> {
    material_reply(native, tip, original, actor, |case| case.end_reply(actor, load()?.as_ref()))
}

/// Assemble the existing Court tile format from two separately paid public
/// responses. The two paths are read against one selected Original.
pub fn public_history_tile(
    native: &dyn ConsensusApi,
    tip: Hash64,
    claim: Hash64,
    descriptor: Hash64,
    position: u32,
    tile: u32,
) -> io::Result<Option<Vec<u8>>> {
    let epoch = crate::tb1_exposure::stable_import_epoch(native)?;
    let Some(block) = native.palw_qf1_original_block(tip, claim)? else { return Ok(None) };
    let block = material_reference::available_body(native, block)?.ok_or(io::ErrorKind::WouldBlock)?;
    let reference = Moe2AwardReference::from_transactions(block.transactions.iter()).map_err(|e| invalid(e.reason()))?;
    if reference.claim != claim {
        return Err(invalid("incorrect selected Original"));
    }
    let (body, _) = decode_published_qf1_original(&block)?;
    let wire = read_history_tile(native, tip, claim, descriptor, &reference.attempt, &body, position, tile)?;
    super::check_audit_view(native, tip, epoch)?;
    Ok(wire)
}

/// The live auditor has already authenticated the Original and EXEC close on
/// this tip and checks its import epoch after assembling the entire result.
#[cfg(unix)]
pub(super) fn audit_history_tile(
    native: &dyn ConsensusApi,
    tip: Hash64,
    claim: Hash64,
    work: &kaspa_consensus_core::palw_tb1::qf1_terminal_carrier::HistoryWork,
    position: u32,
    tile: u32,
    directory: Option<&std::path::Path>,
) -> io::Result<Option<Vec<u8>>> {
    let body = LocalOriginalBody { counts: work.counts, roots: work.roots, ticket: work.ticket };
    assemble_history_tile(work.descriptor, &work.attempt, &body, position, tile, |query, parent| {
        super::registered_audit::acquire_with_parent(native, tip, claim, work, directory, query, parent)
    })
}

fn read_history_tile(
    native: &dyn ConsensusApi,
    tip: Hash64,
    claim: Hash64,
    descriptor: Hash64,
    attempt: &[u8; 32],
    body: &LocalOriginalBody,
    position: u32,
    tile: u32,
) -> io::Result<Option<Vec<u8>>> {
    assemble_history_tile(descriptor, attempt, body, position, tile, |query, _| native.palw_qf1_public_opening(tip, claim, query))
}

fn assemble_history_tile(
    descriptor: Hash64,
    attempt: &[u8; 32],
    body: &LocalOriginalBody,
    position: u32,
    tile: u32,
    mut read: impl FnMut(
        kaspa_consensus_core::palw_tb1::panel_material::PublicOpening,
        Option<&[u8]>,
    ) -> io::Result<Option<(Vec<u8>, Vec<[u8; 64]>)>>,
) -> io::Result<Option<Vec<u8>>> {
    use kaspa_consensus_core::{
        palw_qf1::{TreeKind, hex64_tiles::authenticate_ticket_tile},
        palw_tb1::panel_material::PublicOpening,
    };
    let outer = PublicOpening { tree: TreeKind::Trace, index: u64::from(position), tile: None };
    let Some((record, path)) = read(outer, None)? else { return Ok(None) };
    let Some((bytes, siblings)) = read(PublicOpening { tile: Some(tile), ..outer }, Some(&record))? else { return Ok(None) };
    if !matches!(record.len(), 78 | 86) || record[0] != 1 || record[1..5] != position.to_le_bytes() {
        return Err(invalid("invalid ticket position framing"));
    }
    let count = u32::try_from(u64::from_le_bytes(record[5..13].try_into().unwrap())).map_err(|_| invalid("tile count overflow"))?;
    let mut wire = b"PALWTOP1".to_vec();
    for (n, root) in body.counts.iter().zip(&body.roots) {
        wire.extend(n.to_le_bytes());
        wire.extend(root.as_byte_slice());
    }
    wire.extend(count.to_le_bytes());
    wire.extend(&record[13..]);
    for sibling in path {
        wire.extend(sibling);
    }
    wire.extend(u16::try_from(bytes.len()).map_err(|_| invalid("tile length overflow"))?.to_le_bytes());
    wire.extend(bytes);
    for sibling in siblings {
        wire.extend(sibling);
    }
    authenticate_ticket_tile(&descriptor.as_bytes(), attempt, &body.ticket, position, tile, &wire)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    Ok(Some(wire))
}

/// Any holder may supply the indexed record and its ordered Merkle siblings.
pub fn public_opening_reply(
    native: &dyn ConsensusApi,
    tip: Hash64,
    original: Hash64,
    opening: kaspa_consensus_core::palw_tb1::panel_material::PublicOpening,
    load: impl FnOnce() -> io::Result<Vec<u8>>,
) -> io::Result<Option<(Vec<u8>, Moe2AwardReference)>> {
    use kaspa_consensus_core::palw_tb1::panel_material::REPLY_TAG;
    let actor = opening.key(original);
    material_reply(native, tip, original, actor, |case| {
        if case.public_position(original, actor) != Some(opening) {
            return Err(invalid("pending material coordinates changed"));
        }
        let bytes = load()?;
        let packet = [REPLY_TAG.as_slice(), actor.as_byte_slice(), &bytes].concat();
        if !native.palw_qf1_check_public_material_reply(tip, original, actor, &packet)? {
            return Err(invalid("supplied opening differs from the selected Original commitment"));
        }
        Ok(Some(packet))
    })
}

/// Serve any requested TRACE leaf from a locally retained generation.
#[cfg(any(feature = "qf1-archive", feature = "private-tb1-tir"))]
pub fn archive_material_reply(
    native: &dyn ConsensusApi,
    tip: Hash64,
    original: Hash64,
    actor: Hash64,
    generation: &std::path::Path,
) -> io::Result<Option<(Vec<u8>, Moe2AwardReference)>> {
    use kaspa_consensus_core::palw_tb1::panel_material::encode_material_reply;
    use misaka_palw_tir_exec::node::qf1::RetainedTrace;
    material_reply(native, tip, original, actor, |case| {
        let archive = RetainedTrace::open(generation, case.trace_root().map_err(invalid)?)?;
        let opening = archive.opening(case.trace_index())?;
        let reply = encode_material_reply(actor, &opening.record, &opening.siblings)
            .ok_or_else(|| invalid("retained TRACE opening exceeds reply bounds"))?;
        Ok(Some(reply))
    })
}

fn material_reply(
    native: &dyn ConsensusApi,
    tip: Hash64,
    original: Hash64,
    actor: Hash64,
    prepare: impl FnOnce(&kaspa_consensus_core::palw_tb1::panel_material::PanelMaterialCase) -> io::Result<Option<Vec<u8>>>,
) -> io::Result<Option<(Vec<u8>, Moe2AwardReference)>> {
    let epoch = crate::tb1_exposure::stable_import_epoch(native)?;
    let Some(case) = native.palw_qf1_pending_material_case(tip, original, actor)? else { return Ok(None) };
    if !on_material_branch(native, case.request_block(), tip)? {
        return Ok(None);
    }
    let Some(reply) = prepare(&case)? else { return Ok(None) };
    let reference = material_reply_reference(native, tip, case.request_block(), original, case.attempt(), || {
        let Some(block) = native.palw_qf1_original_block(tip, original)? else { return Ok(None) };
        Ok(on_material_branch(native, block, tip)?.then_some(block))
    })?;
    if native.get_sink() != tip || crate::tb1_exposure::stable_import_epoch(native)? != epoch {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok(Some((reply, reference)))
}

#[path = "material_reference.rs"]
mod material_reference;
use material_reference::material_reply_reference;

/// Find the two direct change outputs of an authorized request pair in recent
/// selected history. Never follow descendants of change or search the wallet.
pub fn material_pair_change(
    native: &dyn ConsensusApi,
    tip: Hash64,
    history_boundary: Hash64,
    points: [TransactionOutpoint; 2],
    packets: [&[u8]; 2],
) -> io::Result<Option<[(TransactionOutpoint, UtxoEntry); 2]>> {
    recover_pair_inputs(native, tip, history_boundary, points, packets, false)
}

/// Rebuild an explicitly authorized pair after at least one input was spent.
/// Keep an untouched input and recover only direct change of a matching selected carrier.
pub fn material_pair_retry_inputs(
    native: &dyn ConsensusApi,
    tip: Hash64,
    history_boundary: Hash64,
    points: [TransactionOutpoint; 2],
    packets: [&[u8]; 2],
) -> io::Result<Option<[(TransactionOutpoint, UtxoEntry); 2]>> {
    recover_pair_inputs(native, tip, history_boundary, points, packets, true)
}

fn recover_pair_inputs(
    native: &dyn ConsensusApi,
    tip: Hash64,
    history_boundary: Hash64,
    points: [TransactionOutpoint; 2],
    packets: [&[u8]; 2],
    allow_unspent: bool,
) -> io::Result<Option<[(TransactionOutpoint, UtxoEntry); 2]>> {
    use kaspa_consensus_core::subnets::SUBNETWORK_ID_PALW_LIFECYCLE;
    let epoch = crate::tb1_exposure::stable_import_epoch(native)?;
    if native.get_sink() != tip {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    let mut found = points.map(|point| native.get_virtual_utxo_entry(point).map(|utxo| (point, utxo)));
    let untouched = found.iter().filter(|point| point.is_some()).count();
    if points[0] == points[1] || untouched == 2 || (!allow_unspent && untouched != 0) {
        return Ok(None);
    }
    // The bounded walk can find both inputs before it reaches its lower bound.
    // Establish that the bound is on this selected chain before trusting those matches.
    if !on_material_branch(native, history_boundary, tip)? {
        return Ok(None);
    }
    let mut cursor = tip;
    for _ in 0..32 {
        if cursor == history_boundary {
            break;
        }
        let block = read_accepted_block(native, cursor)?;
        for tx in block.transactions.iter() {
            let ([input], [output]) = (tx.inputs.as_slice(), tx.outputs.as_slice()) else { continue };
            let Some(i) = points.iter().position(|p| *p == input.previous_outpoint) else { continue };
            if found[i].is_some()
                || tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
                || tx.payload != packets[i]
                || !tx.id_is_current()
            {
                return Ok(None);
            }
            let change = TransactionOutpoint::new(tx.id(), 0);
            let Some(utxo) = native.get_virtual_utxo_entry(change) else { return Ok(None) };
            if utxo.is_coinbase || utxo.amount != output.value || utxo.script_public_key != output.script_public_key {
                return Ok(None);
            }
            found[i] = Some((change, utxo));
        }
        if found.iter().all(Option::is_some) {
            break;
        }
        cursor = native.get_ghostdag_data(cursor).map_err(io::Error::other)?.selected_parent;
    }
    if native.get_sink() != tip || crate::tb1_exposure::stable_import_epoch(native)? != epoch {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok(match found {
        [Some(a), Some(b)] => Some([a, b]),
        _ => None,
    })
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, borsh::BorshSerialize, borsh::BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalOriginalBody {
    pub counts: [u64; 4],
    pub roots: [Hash64; 4],
    pub ticket: [u8; 32],
}

pub const LOCAL_ORIGINAL_DOMAIN: &[u8] = b"MISAKA/private/QF1/local-original-signature/v1";

impl LocalOriginalBody {
    /// Encode the body and its existing owner signature for a lifecycle
    /// transaction. The header's Original ID has its existing meaning.
    pub fn publication_payload(&self, signature: &MLDSA87Signature) -> Vec<u8> {
        let mut body = [0; QF1_ORIGINAL_BODY_BYTES];
        borsh::BorshSerialize::serialize(self, &mut body.as_mut_slice()).expect("fixed-size QF1 Original body");
        Qf1OriginalCarrier {
            gc2: None,
            body: &body,
            signature: signature.as_slice().try_into().expect("fixed-size ML-DSA-87 signature"),
        }
        .encode()
    }
}

pub(super) use crate::tb1_exposure::read_accepted_block;

pub(super) fn decode_published_qf1_original(
    source: &kaspa_consensus_core::block::Block,
) -> io::Result<(LocalOriginalBody, MLDSA87Signature)> {
    let carrier = Qf1OriginalCarrier::from_block(source)
        .map_err(|why| io::Error::new(io::ErrorKind::InvalidData, format!("QF1 Original carrier: {why:?}")))?;
    Ok((borsh::from_slice(carrier.body)?, MLDSA87Signature::new(*carrier.signature)))
}

#[test]
fn retained_tile_assembly_reuses_position_and_rejects_modified_child() {
    use kaspa_consensus_core::{
        palw_artifact::{artifact_leaf_parts_v1, artifact_node_v1},
        palw_qf1::{
            hex64_terminal::{hash, hex64_work_ticket},
            hex64_tiles::{TILE_DOMAIN, authenticate_ticket_tile, position_root},
        },
    };
    let descriptor = Hash64::from_u64_word(9);
    let spec = descriptor.as_bytes();
    let attempt = [5u8; 32];
    let tile = [3u8, 4, 5];
    let tile_leaf = artifact_leaf_parts_v1(TILE_DOMAIN, None, 0, &tile);
    let mut record = vec![1];
    record.extend(0u32.to_le_bytes());
    record.extend(1u64.to_le_bytes());
    record.extend(position_root(&spec, 0, 1, tile_leaf).as_bytes());
    record.push(1);
    record.extend(0u64.to_le_bytes());
    let leaf = hash(b"MISAKA/PALW/TIR/hex64-work/leaf/v1", &[&[4], &0u64.to_le_bytes(), &record]);
    let end = Hash64::from_u64_word(8);
    let top = artifact_node_v1(&leaf, &end);
    let mut roots = [end; 4];
    roots[3] = hash(b"MISAKA/PALW/TIR/hex64-work/root/v1", &[&spec, &attempt, &[4], &2u64.to_le_bytes(), &top.as_bytes()]);
    let counts = [1, 1, 1, 2];
    let body = LocalOriginalBody { counts, roots, ticket: hex64_work_ticket(&spec, &attempt, &counts, &roots).unwrap() };
    for corrupt in [false, true] {
        let mut reads = Vec::new();
        let result = assemble_history_tile(descriptor, &attempt, &body, 0, 0, |query, parent| {
            reads.push(query.tile);
            if query.tile.is_none() {
                assert!(parent.is_none());
                return Ok(Some((record.clone(), vec![end.as_bytes()])));
            }
            assert_eq!(parent, Some(record.as_slice()));
            let mut bytes = tile.to_vec();
            bytes[0] ^= u8::from(corrupt);
            Ok(Some((bytes, vec![])))
        });
        assert_eq!(reads, [None, Some(0)]);
        if corrupt {
            assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidData);
        } else {
            let wire = result.unwrap().unwrap();
            assert_eq!(authenticate_ticket_tile(&spec, &attempt, &body.ticket, 0, 0, &wire).unwrap(), &tile);
        }
    }
}
