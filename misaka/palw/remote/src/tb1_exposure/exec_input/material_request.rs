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

fn original_material_terms(native: &dyn ConsensusApi, tip: Hash64, claim: Hash64, block: Hash64) -> io::Result<(Moe2AwardReference, u64)> {
    match material_reference::available_body(native, block)? {
        Some(block) => {
            let reference = Moe2AwardReference::from_transactions(block.transactions.iter()).map_err(|error| invalid(error.reason()))?;
            Ok((reference, decode_published_qf1_original(&block)?.0.counts[3]))
        }
        None => material_reference::retained_terms(native, tip, claim, block),
    }
}

/// Prepare a shared request from a discovered claim ID. No selected-seat credential is required.
pub fn public_end_material_request(
    native: &dyn ConsensusApi, tip: Hash64, claim: Hash64, record: kaspa_consensus_core::palw_tb1::panel_material::PublicEndRecord,
) -> io::Result<Option<[Vec<u8>; 2]>> {
    let epoch = crate::tb1_exposure::stable_import_epoch(native)?;
    let Some(block) = native.palw_qf1_public_end_original(tip, claim, record)? else { return Ok(None) };
    if !on_material_branch(native, block, tip)? { return Err(io::ErrorKind::WouldBlock.into()); }
    let (reference, count) = original_material_terms(native, tip, claim, block)?;
    let index = count.checked_sub(record as u64).ok_or_else(|| invalid("public End position outside trace"))?;
    if reference.claim != claim { return Err(invalid("public End request belongs to another claim")); }
    if native.get_sink() != tip || crate::tb1_exposure::stable_import_epoch(native)? != epoch {
        return Err(io::ErrorKind::WouldBlock.into());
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
    let message = material_request_message(draw, actor, index);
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
    let epoch = crate::tb1_exposure::stable_import_epoch(native)?;
    let Some(case) = native.palw_qf1_pending_material_case(tip, original, actor)? else { return Ok(None) };
    if !on_material_branch(native, case.request_block(), tip)? {
        return Ok(None);
    }
    let Some(reply) = case.end_reply(actor, load()?.as_ref())? else { return Ok(None) };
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
            if found[i].is_some() || tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE || tx.payload != packets[i] || !tx.id_is_current() {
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
        Qf1OriginalCarrier { body: &body, signature: signature.as_slice().try_into().expect("fixed-size ML-DSA-87 signature") }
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
