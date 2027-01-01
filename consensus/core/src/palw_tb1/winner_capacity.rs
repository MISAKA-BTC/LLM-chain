//! Non-contextual native block Mass for the fee-funded stages of a qualified
//! HEX64 attempt. Each stage's carriers are included together. The actual
//! transaction's UTXO storage mass remains checked at inclusion.
use crate::{
    config::params::Params,
    mldsa87_primitives::{MLDSA87_PUBKEY_LEN, MLDSA87_SIGNATURE_LEN, p2pkh_mldsa87_spk},
    palw_model_market_v1::moe2::award_reference::LENGTH,
    palw_native_carriage_v22::{NativeCarriageMassParamsV22, NativeCarrierEnvelopeV22},
    palw_tb1::qf1_original_carrier::QF1_ORIGINAL_BODY_BYTES,
};

mod local_evidence;
mod deadline_calendar;
pub mod gc2_budget;
pub mod court_packing;
pub mod fast_court;
pub(super) use deadline_calendar::check_periodic_deadlines;
pub use local_evidence::LocalEvidencePolicy;

/// Fixed-size description of the last admissible notice and its serial tail.
/// Each stage uses distinct complete turns of the slot's immutable phase.
/// Relative to earlier notices these positions are still reserved capacity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub struct PeriodicCourtStages {
    pub notice: u64,
    pub windows: [u64; 4], // data, reexecution, filing and adjudication, in DAA
    pub markers: [u64; 3], // acquisition, filing and decisions
}

crate::palw_native_resource_v1::wire::wire_struct!(PeriodicCourtStages; u64, [u64; 4], [u64; 3]);

/// Independent paid witness transport reserved at the original EXEC close.
/// The bytes and fees never come from the shared opening quota.
#[derive(Clone, Copy, Debug, PartialEq, Eq, borsh::BorshSerialize, borsh::BorshDeserialize, serde::Serialize, serde::Deserialize)]
pub struct SplitFilingPolicy {
    pub from_daa: u64,
    pub cases_per_claim: u32,
    pub witness_bytes: u32,
    pub chunk_bytes: u32,
    pub min_fee_per_part: u64,
}

crate::palw_native_resource_v1::native_struct!(SplitFilingPolicy;from_daa,cases_per_claim,witness_bytes,chunk_bytes,min_fee_per_part);
crate::palw_native_resource_v1::wire::wire_struct!(SplitFilingPolicy;u64,u32,u32,u32,u64);

impl SplitFilingPolicy {
    pub const WIRE_BYTES: usize = 8 + 3 * 4 + 8;
    pub fn reserved_bytes(self) -> Result<u64, &'static str> {
        if !self.valid() { return Err("invalid independent witness policy"); }
        crate::palw_state_v2::split_case_stock_bytes(self.witness_bytes, self.chunk_bytes)
            .and_then(|n| n.checked_mul(u64::from(self.cases_per_claim)))
            .ok_or("independent witness reservations overflow")
    }

    pub fn valid(self) -> bool {
        self.from_daa != u64::MAX && self.cases_per_claim > 0 && self.min_fee_per_part > 0
            && self.chunk_bytes > 0 && self.chunk_bytes <= self.witness_bytes
            && self.witness_bytes as usize <= crate::palw_qf1::hex64_history::MAX_LOCAL_FILING_BYTES
            && self.chunk_bytes as usize <= crate::palw_qf1::hex64_history::PARAM_FRAGMENT_BYTES
            && self.min_fee_per_part.checked_mul(u64::from(self.witness_bytes.div_ceil(self.chunk_bytes))).is_some()
    }
}
mod service_rate;
pub use service_rate::{ServiceVector, winner_service_rate, winner_service_rate_gc2};
pub(super) use service_rate::covered_filing_fits;

/// One funded lifecycle transaction, one ML-DSA-87 input and one change output.
pub(crate) fn funded_control_envelope() -> NativeCarrierEnvelopeV22 {
    let signature = MLDSA87_SIGNATURE_LEN as u64;
    let key = MLDSA87_PUBKEY_LEN as u64;
    NativeCarrierEnvelopeV22 {
        max_payload_bytes: 0,
        max_inputs: 1,
        max_outputs: 1,
        // Two PUSHDATA2 prefixes, signature+sighash and public key.
        max_signature_script_bytes: 3 + signature + 1 + 3 + key,
        max_output_script_bytes: p2pkh_mldsa87_spk(&[0; 64]).script().len() as u64,
        max_sig_ops: 1,
        max_storage_mass: 0,
    }
}

fn carrier_stage(params: &Params, name: &'static str, payloads: &[u64], require_standard: bool) -> Result<(&'static str, u64, u64), &'static str> {
    let native = NativeCarriageMassParamsV22::from_consensus_params(params);
    let envelope = funded_control_envelope();
    let mut compute = 0u64;
    let mut transient = 0u64;
    for &size in payloads {
        let mass = native
            .non_contextual_envelope(&NativeCarrierEnvelopeV22 { max_payload_bytes: size, ..envelope })
            .map_err(|_| "invalid winner carrier Mass envelope")?;
        if require_standard && mass.max() > crate::palw_mode_v2::PALW_MIRRORED_STANDARD_TX_MASS {
            return Err("winner carrier exceeds standard transaction Mass");
        }
        compute = compute.checked_add(mass.compute_mass).ok_or("winner stage Mass overflow")?;
        transient = transient.checked_add(mass.transient_mass).ok_or("winner stage Mass overflow")?;
    }
    if compute.max(transient) > native.max_block_mass {
        return Err("winner stage exceeds native block Mass");
    }
    Ok((name, compute, transient))
}

/// Worst reply and its native reference, spending the two named inputs with
/// change to their authenticated P2PKH script. Check all three block Mass axes.
pub(super) fn supplier_pair_fits(params: &Params, amounts: [u64; 2], fees: [u64; 2],
    policy: super::material_supplier::AttributionPolicy) -> bool {
    supplier_pair_turns_fit(params, amounts, fees, policy, 1)
}

pub(super) fn supplier_pair_turns_fit(params: &Params, amounts: [u64; 2], fees: [u64; 2],
    policy: super::material_supplier::AttributionPolicy, turns: u64) -> bool {
    use crate::{mass::{calc_storage_mass, UtxoCell}, tx::TransactionOutput};
    if turns == 0 || !policy.valid(params.max_block_mass) { return false; }
    let reply = super::panel_material::material_reply_max_bytes(super::panel_material::MAX_TRACE_PATH_DEPTH) as u64;
    let script = p2pkh_mldsa87_spk(&[0; 64]);
    let total = [reply, LENGTH as u64].into_iter().enumerate().try_fold(0u64, |sum, (i, bytes)| {
        let fee = fees[i];
        let change = amounts[i].checked_sub(fee.checked_mul(turns)?).filter(|value| *value > 0)?;
        let source = TransactionOutput::new(amounts[i], script.clone());
        let output = TransactionOutput::new(change, script.clone());
        let output_cell = UtxoCell::from(&output);
        let storage = if turns == 1 {
            calc_storage_mass(false, std::iter::once(UtxoCell::from(&source)), std::iter::once(output_cell), params.storage_mass_parameter)?
        } else {
            // Every intermediate payer change is >= the final change. The harmonic
            // output term bounds contextual Mass independently of input credit and
            // native integer rounding. No loop over a potentially large signed quota.
            let p = output_cell.plurality;
            if change.checked_add(fee)? < p { return None; }
            params.storage_mass_parameter.checked_mul(p)?.checked_mul(p)?.checked_div(change)?
        };
        let (_, compute, transient) = carrier_stage(params, "supplierResponse", &[bytes], true).ok()?;
        let mass = compute.max(transient).max(storage);
        if mass > crate::palw_mode_v2::PALW_MIRRORED_STANDARD_TX_MASS { return None; }
        let required = (u128::from(mass) * u128::from(policy.relay_sompi_per_kg)).div_ceil(1000);
        if u128::from(fee) < required { return None; }
        sum.checked_add(mass)
    });
    total.is_some_and(|mass| mass <= policy.protected_pair_mass)
}

pub fn direct_history_fits(params: &Params, disclosure_bytes: usize) -> bool {
    disclosure_bytes <= crate::palw_qf1::hex64_history::MAX_FILING_BYTES
        && carrier_stage(params, "historyFiling", &[super::qf1_terminal_carrier::TAG.len() as u64 + 65 + disclosure_bytes as u64,
            LENGTH as u64], true).is_ok()
}

pub fn check_supplier_original_mass(params: &Params, context_bytes: usize, close_daa: u64) -> Result<(), &'static str> {
    let funded = params.palw_qf1_supplier_attribution.is_some_and(|policy| close_daa >= policy.from_daa);
    supplier_original_stage(params, context_bytes, funded).map(|_| ())
}

/// The GC2 annex is on the Original transaction, never its reference packet.
pub fn check_supplier_original_mass_gc2(params: &Params, context_bytes: usize, job_tokens: u32, close_daa: u64) -> Result<(), &'static str> {
    let funded = params.palw_qf1_supplier_attribution.is_some_and(|policy| close_daa >= policy.from_daa);
    supplier_original_stage_for(params, context_bytes, funded, Some(job_tokens)).map(|_| ())
}

fn original_payloads(context_bytes: usize) -> Result<[u64; 3], &'static str> {
    original_payloads_for(context_bytes, None)
}

fn original_payloads_for(context_bytes: usize, gc2_job_tokens: Option<u32>) -> Result<[u64; 3], &'static str> {
    let reference = (LENGTH as u64).checked_add(u64::try_from(context_bytes).map_err(|_| "winner reference overflow")?)
        .ok_or("winner reference overflow")?;
    let signature = MLDSA87_SIGNATURE_LEN as u64;
    let annex = gc2_job_tokens.map(crate::palw_gc2::original::annex_bytes_for_job).transpose()?.unwrap_or(0) as u64;
    Ok([8 + QF1_ORIGINAL_BODY_BYTES as u64 + signature + annex, reference, 8 + 64 + 4 + signature])
}

/// Fixed funded carrier sizes in the order used by the normal miner.
pub fn miner_original_carrier_masses(params: &Params, context_bytes: usize, supplier: bool)
    -> Result<Vec<crate::mass::NonContextualMasses>, &'static str> {
    miner_original_carrier_masses_for(params, context_bytes, supplier, None)
}

pub fn miner_original_carrier_masses_gc2(params: &Params, context_bytes: usize, job_tokens: u32, supplier: bool)
    -> Result<Vec<crate::mass::NonContextualMasses>, &'static str> {
    miner_original_carrier_masses_for(params, context_bytes, supplier, Some(job_tokens))
}

// W13 requires both complete FastCourt envelopes for this GC2 group.
// Each wraps the already priced legacy consent. Keep the old wire estimates
// for all prior contracts. See fast_court_consent::DutyTermsV1::wrap.
const ORIGINAL_TERMS_BYTES: u64 = 2 + 7 * 64 + 1 + 68 + 3 * 8 + 1;
fn original_wrapping(params: &Params, gc2: Option<u32>) -> u64 {
    if gc2.is_some() && params.palw_tb1_carriage.is_some_and(|r| r.paid_transport()) {
        8 + 4 + ORIGINAL_TERMS_BYTES + MLDSA87_SIGNATURE_LEN as u64
    } else {
        0
    }
}

fn miner_original_carrier_masses_for(params: &Params, context_bytes: usize, supplier: bool, gc2_job_tokens: Option<u32>)
    -> Result<Vec<crate::mass::NonContextualMasses>, &'static str> {
    let wrap = original_wrapping(params, gc2_job_tokens);
    let [original, reference, producer] = original_payloads_for(context_bytes, gc2_job_tokens)?;
    [original, reference, producer + wrap].into_iter().chain(supplier.then_some(super::material_supplier::FUNDED_PAYLOAD_BYTES as u64 + wrap))
        .map(|size| carrier_stage(params, "original", &[size], true)
            .map(|(_, compute, transient)| crate::mass::NonContextualMasses::new(compute, transient))).collect()
}

fn supplier_original_stage(params: &Params, context_bytes: usize, funded: bool) -> Result<(&'static str, u64, u64), &'static str> {
    supplier_original_stage_for(params, context_bytes, funded, None)
}

fn supplier_original_stage_for(params: &Params, context_bytes: usize, funded: bool, gc2_job_tokens: Option<u32>) -> Result<(&'static str, u64, u64), &'static str> {
    let [original, reference, producer] = original_payloads_for(context_bytes, gc2_job_tokens)?;
    let consent = if funded { super::material_supplier::FUNDED_PAYLOAD_BYTES } else { super::material_supplier::PAYLOAD_BYTES };
    let wrap = original_wrapping(params, gc2_job_tokens);
    carrier_stage(params, "supplierOriginal", &[
        original, reference, producer + wrap, consent as u64 + wrap,
    ], true)
}

pub fn winner_stage_masses(
    params: &Params,
    context_bytes: usize,
    job_tokens: u32,
    trace_leaves: u64,
) -> Result<[(&'static str, u64, u64); 10], &'static str> {
    winner_contract_stage_masses(params, context_bytes, job_tokens, trace_leaves, false)
}

/// A clocked winner contract promises timely public Court service. Every packet
/// must fit standard relay as well as its stage's aggregate block Mass.
pub fn winner_contract_stage_masses(
    params: &Params,
    context_bytes: usize,
    job_tokens: u32,
    trace_leaves: u64,
    clocked: bool,
) -> Result<[(&'static str, u64, u64); 10], &'static str> {
    winner_contract_stage_masses_for(params, context_bytes, job_tokens, trace_leaves, clocked, false)
}

pub fn winner_contract_stage_masses_gc2(
    params: &Params, context_bytes: usize, job_tokens: u32, trace_leaves: u64, clocked: bool,
) -> Result<[(&'static str, u64, u64); 10], &'static str> {
    winner_contract_stage_masses_for(params, context_bytes, job_tokens, trace_leaves, clocked, true)
}

fn winner_contract_stage_masses_for(
    params: &Params, context_bytes: usize, job_tokens: u32, trace_leaves: u64, clocked: bool, gc2: bool,
) -> Result<[(&'static str, u64, u64); 10], &'static str> {
    if trace_leaves == 0 {
        return Err("empty winner Trace");
    }
    let signature = MLDSA87_SIGNATURE_LEN as u64;
    let key = MLDSA87_PUBKEY_LEN as u64;
    let reference = LENGTH as u64;
    let original = original_payloads_for(context_bytes, gc2.then_some(job_tokens))?;
    let depth = trace_leaves.checked_next_power_of_two().ok_or("winner Trace depth exceeds wire")?.ilog2() as usize;
    // Court can require a committed record even when the producer's computation was incorrect.
    let material_reply = super::panel_material::material_reply_max_bytes(depth) as u64;
    let panel = [8 + key + signature, reference];
    let request = [8 + 8 + key + signature, reference];
    let reply = [material_reply, reference];
    let final_packets = [8, reference, 8 + 4 * u64::from(job_tokens)];
    let stage = |name, packets: &[u64]| carrier_stage(params, name, packets, clocked);
    use crate::palw_qf1::hex64_history::PARAM_FRAGMENT_BYTES;
    let indexed_request = 8 + 64 + 2 + 9 * crate::palw_carriage::PALW_CARRIAGE_MAX_OPENINGS_PER_CALL as u64;
    Ok([
        stage("original", &original)?,
        stage("panelApproval", &panel)?,
        stage("materialRequest", &request)?,
        stage("materialReply", &reply)?,
        stage("final", &final_packets)?,
        stage("panelMismatch", &[super::panel_mismatch::TAG.len() as u64 + 1 + 64 + key + signature, reference])?,
        stage("indexedMaterialRequest", &[indexed_request.max(11 + super::panel_material::material_reply_max_bytes(super::panel_material::MAX_TRACE_PATH_DEPTH) as u64), reference])?,
        stage("indexedMaterialReply", &[super::panel_material::material_reply_max_bytes(super::panel_material::MAX_TRACE_PATH_DEPTH) as u64, reference])?,
        stage("historyParameter", &[super::qf1_terminal_carrier::PARAMETER_TAG.len() as u64 + PARAM_FRAGMENT_BYTES as u64, reference])?,
        stage("historyFiling", &[super::qf1_terminal_carrier::TAG.len() as u64 + 65 + PARAM_FRAGMENT_BYTES as u64, reference])?,
    ])
}

/// Use the signed disclosure, registered TIR program and job length at both
/// wallet preparation and native EXEC intake to price the same Court service.
pub fn check_registered_winner(
    params: &Params, decoder: &crate::palw_qf1::decoder_spec::RegisteredDecoder, job: u32,
    disclosure: &[u8], program: &[u8], policy: Option<super::winner_clock::Policy>,
    local: Option<LocalEvidencePolicy>, split: Option<SplitFilingPolicy>,
) -> Result<(u64, (u64, u64)), &'static str> {
    let direct = check_direct_disclosures(params, decoder, job, disclosure, policy.is_some())?;
    if let Some(clock) = policy {
        check_evidence_stock(clock, decoder, job, program, disclosure.len(), local, split)?;
    }
    Ok((decoder.winner_reserved_bytes(job, policy, local, split)?, direct))
}

/// Bound the direct refutations whose descriptor or Merkle depth depends on the signed
/// execution. The fee-paying filing and its award reference must fit the same block.
pub fn check_direct_disclosures(params: &Params, decoder: &crate::palw_qf1::decoder_spec::RegisteredDecoder,
    job: u32, program: &[u8], clocked: bool) -> Result<(u64, u64), &'static str> {
    use super::qf1_terminal_carrier::{Qf1TerminalRelation as Relation, TAG};
    use crate::palw_qf1::hex64_tiles::MAX_TICKET_TILE_BYTES;
    let (_, base, frame) = super::mad2_admission::registration::split_hex64_program(program).ok_or("missing decoder preimages")?;
    let descriptor = 8 + base.len() as u64 + frame.len() as u64;
    let answers = u64::from(decoder.spec.max_new_tokens);
    let trace = decoder.required_trace_capacity(job, true);
    let readout = answers * u64::from(decoder.spec.width.div_ceil(64));
    let path = |count: u64| -> Result<u64, &'static str> {
        let n = u32::try_from(count).map_err(|_| "work tree exceeds indexed Court transport")?;
        if n == 0 { return Err("empty work tree"); }
        Ok(u64::from(u32::BITS - (n - 1).leading_zeros()) * 64)
    };
    let answer_path = path(answers)?;
    let trace_path = path(trace)?;
    let tile = MAX_TICKET_TILE_BYTES as u64;
    let headers = 4 * (8 + 64);
    let mut peak = (0u64, 0u64);
    for (relation, size) in [
        (Relation::End, 8 + headers + descriptor + 4 + 210 + answer_path + trace_path),
        (Relation::EarlyEos, 8 + headers + descriptor + 4 + 4 + answer_path),
        (Relation::DecodeDecision, 12 + 2 * (4 + tile) + answer_path),
        (Relation::ReadoutChunk, 12 + tile + 8 + descriptor + 4 * u64::from(decoder.spec.width.min(64)) + path(readout)?),
        (Relation::TraceGeometry, (15 + crate::palw_qf1::hex64_tiles::MAX_GEOMETRY_TILE_BYTES as u64).max(12 + headers + 4096 + trace_path.max(answer_path).max(path(readout)?))),
        (Relation::ExecInput, 4 * u64::from(job)),
    ] {
        if size > relation.max_disclosure_bytes() as u64 { return Err("direct Court relation exceeds its disclosure codec"); }
        let (_, compute, transient) = carrier_stage(params, "directCourt", &[TAG.len() as u64 + 65 + size, LENGTH as u64], clocked)?;
        peak = (peak.0.max(compute), peak.1.max(transient));
    }
    Ok(peak)
}

fn opening_depth(count: u64) -> Result<usize, &'static str> {
    if count == 0 { return Err("empty winner work tree"); }
    let depth = (u64::BITS - (count - 1).leading_zeros()) as usize;
    if depth > super::panel_material::MAX_TRACE_PATH_DEPTH { return Err("winner tree exceeds opening depth"); }
    Ok(depth)
}

fn trace_opening_stock(positions: u64, max_tiles: u32) -> Result<u128, &'static str> {
    use super::panel_material::material_reply_max_bytes;
    let depth = opening_depth(positions.checked_add(1).ok_or("winner Trace count overflow")?)?;
    let pending = material_reply_max_bytes(depth) as u128;
    // opened_tile_root only installs a child root from a 78- or 86-byte Trace
    // opening. At that point OPENING_BYTES holds its u16 length, record and path,
    // even if the deposit was late and the original supplier remains liable.
    // A malformed position can still use its full parent reservation on its own.
    let supplied = (2 + 86 + depth * 64) as u128;
    let child_bytes = material_reply_max_bytes(opening_depth(u64::from(max_tiles))?) as u128;
    let position_peak = pending.max(supplied + u128::from(max_tiles) * child_bytes);
    // End has no child tree and can use the full pending reservation.
    Ok(u128::from(positions) * position_peak + pending)
}

/// Protect enough stock even if different requesters select disjoint coordinates.
pub fn check_evidence_stock(policy: super::winner_clock::Policy, decoder: &crate::palw_qf1::decoder_spec::RegisteredDecoder,
    job: u32, program: &[u8], descriptor_bytes: usize, local: Option<LocalEvidencePolicy>, split: Option<SplitFilingPolicy>) -> Result<(), &'static str> {
    use crate::palw_qf1::hex64_tiles::greedy::DecisionLogits;
    let p = misaka_palw_tir::TirProgramV1::decode_canonical(program).map_err(|_| "invalid Court program")?;
    let info = misaka_palw_tir::validate::validate(&p).map_err(|_| "invalid Court program layout")?;
    let positions = decoder.required_trace_capacity(job, true).checked_sub(1).ok_or("empty decoder execution")?;
    let last = u32::try_from(positions.checked_sub(1).ok_or("empty work")?).map_err(|_| "position overflow")?;
    let logits = DecisionLogits::for_node(&[0; 64], last, &p, &info, p.schedule.layers.len()+1, p.logits)
        .map_err(|_| "maximum position cannot be opened")?;
    if logits.position_layout().0 > u64::from(policy.max_position_tiles) { return Err("position exceeds adopted Court service"); }
    let inventory = crate::palw_tir_court_v1::PalwTirInventoryIndexV1::new(&p).ok_or("missing weight inventory")?;
    let headers = 8usize.checked_add(3 * 4 + 1).and_then(|n| n.checked_add(descriptor_bytes))
        .and_then(|n| n.checked_add(program.len())).ok_or("Court header size overflows")?;

    let answers = u64::from(decoder.spec.max_new_tokens);
    let trees = [positions + 1 - answers, answers, answers * u64::from(decoder.spec.width.div_ceil(64)), positions + 1];
    // A numeric tile opens its outer Trace position and index within that
    // position. The codec charges 32 siblings on each path at its global cap.
    let outer = opening_depth(trees[3])?.min(32);
    let inner = opening_depth(u64::from(policy.max_position_tiles))?.min(32);
    let operand_bytes = crate::palw_qf1::hex64_tiles::MAX_TICKET_TILE_BYTES - (64 - outer - inner) * 64;
    let bounds = crate::palw_qf1::hex64_history_bounds::check(&p, &info, last, inventory.leaf_count(), headers, operand_bytes as u64)?;
    if split.is_some() && local.is_none() { return Err("independent witness requires local Court terms"); }
    if let Some(local) = local {
        return local_evidence::check(policy, local, trees, bounds, split);
    }
    let full_replay = bounds.full_replay;
    let mut bytes = inventory.parameter_fragment_stock_bytes() + trace_opening_stock(positions, policy.max_position_tiles)?;
    let records = u128::from(positions) * u128::from(policy.max_position_tiles)
        + trees.iter().copied().map(u128::from).sum::<u128>();
    for count in &trees[..3] {
        let charge = super::panel_material::material_reply_max_bytes(opening_depth(*count)?) as u128;
        bytes += u128::from(*count) * charge;
    }
    let delay = u128::from(policy.daa_per_service_unit);
    let data_turns = records.checked_mul(2).and_then(|n| n.checked_mul(delay)).ok_or("winner service time overflow")?;
    // The independent worker may replay to a requested tile after each acquisition.
    let replay = full_replay.checked_mul(records + 1)
        .ok_or("winner replay time overflow")?;
    if data_turns > u128::from(policy.data)
        || replay > u128::from(policy.reexecution) * u128::from(policy.replay_units_per_daa)
        || (1 + u128::from(inventory.leaf_count().min(crate::palw_qf1::hex64_history::MAX_PIECES as u32))) * delay > u128::from(policy.filing)
        || delay > u128::from(policy.adjudication) {
        return Err("maximum winner work cannot finish inside the adopted Court clocks");
    }
    if bytes > u128::from(policy.evidence_bytes) { return Err("reserved stock cannot serve all bounded winner openings"); }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signed_original_envelopes_match_the_reserved_wire_size() {
        use crate::{Hash64, palw_state_v2::PalwBondKeyV2, tx::TransactionOutpoint};
        use super::super::fast_court_consent::{DutyRoleV1, DutyTermsV1, native_terms};
        let h = Hash64::from_u64_word(1);
        let sig = libcrux_ml_dsa::ml_dsa_87::MLDSA87Signature::new([1; MLDSA87_SIGNATURE_LEN]);
        for (role, raw) in [(DutyRoleV1::Miner, b"FOW1PR01"), (DutyRoleV1::Supplier, b"G14SUP02")] {
            let terms = DutyTermsV1 {
                version: 1, network: h, profile: h, cycle_terms: h, registration: h, claim: h, role, actor: h,
                bond: PalwBondKeyV2(TransactionOutpoint::new(h, 0)), lot: 1, principal: 1,
                native_terms: native_terms(raw), public_window_ms: 1, preserve_unresolved: true,
            };
            let wrapped = terms.wrap(raw, &[&sig]).unwrap();
            assert_eq!((wrapped.len() - raw.len() - 12 - sig.as_slice().len()) as u64, ORIGINAL_TERMS_BYTES);
        }
    }

    #[test]
    fn trace_stock_protects_pending_parent_or_supplied_parent_with_all_children() {
        use super::super::panel_material::material_reply_max_bytes;
        let pending = material_reply_max_bytes(7) as u128;
        let children = 20_800 * material_reply_max_bytes(15) as u128;
        let supplied = 2 + 86 + 7 * 64;
        let peak = trace_opening_stock(98, 20_800).unwrap();
        assert_eq!(peak, pending + 98 * (supplied + children));
        assert!(peak >= 99 * pending); // All malformed or unanswered parent records.
        assert_eq!(99 * pending + 98 * children - peak, 400_036);
        assert!(trace_opening_stock(98, 0).is_err());
        assert!(trace_opening_stock(u64::MAX, 1).is_err());
    }

    #[test]
    fn clocked_contract_checks_each_carrier_against_the_relay_limit() {
        let params = crate::config::params::TESTNET_PARAMS.clone();
        let envelope = funded_control_envelope();
        let native = NativeCarriageMassParamsV22::from_consensus_params(&params);
        let packet_mass = |payload| native.non_contextual_envelope(
            &NativeCarrierEnvelopeV22 { max_payload_bytes: payload, ..envelope }
        ).unwrap().max();
        let limit = crate::palw_mode_v2::PALW_MIRRORED_STANDARD_TX_MASS;
        let mut low = 0;
        let mut high = limit;
        while low < high {
            let mid = low + (high - low).div_ceil(2);
            if packet_mass(mid) <= limit { low = mid; } else { high = mid - 1; }
        }
        assert!(carrier_stage(&params, "court", &[low], true).is_ok());
        assert!(carrier_stage(&params, "court", &[low + 1], false).is_ok());
        assert!(carrier_stage(&params, "court", &[low + 1], true).is_err());
    }

    #[test]
    fn each_stage_must_fit_together_in_one_native_block() {
        let mut params = crate::config::params::TESTNET_PARAMS.clone();
        let stages = winner_stage_masses(&params, 4000, 100, 102).unwrap();
        // The existing testnet funding-carrier measurement has 37,575
        // compute / 107,460 transient Mass at 19,374 payload bytes.
        let panel_payloads = 8 + 2592 + 4627 + LENGTH as u64;
        assert_eq!(
            stages[1],
            ("panelApproval", 2 * (37_575 - 19_374) + panel_payloads, 2 * (107_460 - 4 * 19_374) + 4 * panel_payloads)
        );
        // The production Court decoder accepts a 4096-byte record. A committed
        // record can exceed the honest End size while still requiring service.
        let max_reply = 8 + 64 + 2 + 4096 + 7 * 64;
        let reply_bytes = max_reply + LENGTH as u64;
        assert_eq!(stages[3], ("materialReply", 2 * (37_575 - 19_374) + reply_bytes,
            2 * (107_460 - 4 * 19_374) + 4 * reply_bytes));
        assert_eq!(stages[5].1 - stages[1].1, 65);
        assert_eq!(stages[5].2 - stages[1].2, 4 * 65);
        let peak = stages.iter().map(|&(_, c, t)| c.max(t)).max().unwrap();
        params.max_block_mass = peak;
        assert_eq!(winner_stage_masses(&params, 4000, 100, 102).unwrap(), stages);
        params.max_block_mass = peak - 1;
        assert!(winner_stage_masses(&params, 4000, 100, 102).is_err());
    }
}


#[cfg(test)]
mod gc2_mass_tests {
    use super::*;

    #[test]
    fn gc2_mass_prices_the_annex_on_original_and_preserves_other_carriers() {
        let params = &crate::config::params::TESTNET_PARAMS;
        let context = 700;
        let old_payloads = original_payloads(context).unwrap();
        let new_payloads = original_payloads_for(context, Some(3)).unwrap();
        assert_eq!(new_payloads[0] - old_payloads[0], crate::palw_gc2::original::annex_bytes_for_job(3).unwrap() as u64);
        assert_eq!(&new_payloads[1..], &old_payloads[1..]);
        let old = miner_original_carrier_masses(params, context, true).unwrap();
        let new = miner_original_carrier_masses_gc2(params, context, 3, true).unwrap();
        assert_eq!(new.len(), 4);
        for (before, after) in old.iter().zip(&new).skip(1) {
            assert_eq!((before.compute_mass, before.transient_mass), (after.compute_mass, after.transient_mass));
        }
        let (_, compute, transient) = carrier_stage(params, "Original", &[new_payloads[0]], true).unwrap();
        assert_eq!((new[0].compute_mass, new[0].transient_mass), (compute, transient));
        assert!(new[0].compute_mass > old[0].compute_mass);
        assert!(new[0].transient_mass > old[0].transient_mass);
        assert!(original_payloads_for(usize::MAX, Some(3)).is_err());
    }
}
