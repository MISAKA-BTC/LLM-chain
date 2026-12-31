//! Bounded public disclosure for a QF1 terminal Court case. The case and
//! verdict commitments and the Original's openings are checked by the reader.
use super::{
    exec_registration::ExecRegistration,
    qf1_original_carrier::{
        Qf1OriginalCarrier, authenticate_certified_original, authenticate_original, certified_hex64_descriptor, qf1_marker,
    },
};
use crate::{
    Hash64,
    block::Block,
    palw_model_market_v1::moe2::award_reference::{Moe2AwardReference, Moe2AwardSource},
    palw_qf1::{
        readout_court::ReadoutRegistration,
        terminal::{END_BYTES, LAST_CHUNK_BYTES},
    },
    palw_state_v2::PalwChainStateV2,
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
};

use crate::palw_native_resource_v1::{NativeDecodeErrorV1, NativeDemandLeaseV1};
use crate::palw_qf1::hex64_input::selected_gc2::SelectedGc2Input;
mod replay;
pub use replay::HistoryInputTokens;

pub const TAG: &[u8; 8] = b"TB1QFC01";
// A paid scheduling hint for template builders. The native Court alone
// determines the pending verdict, its marker and its original expiry.
const VERDICT_REQUEST: &[u8; 8] = b"QF1VREQ1";

pub fn encode_verdict_request(marker: [u8; 64]) -> Vec<u8> {
    [VERDICT_REQUEST.as_slice(), &marker].concat()
}

pub fn requested_verdict(txs: &[crate::tx::Transaction]) -> Option<[u8; 64]> {
    let mut requests = txs
        .iter()
        .filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE)
        .filter_map(|tx| tx.payload.strip_prefix(VERDICT_REQUEST.as_slice()));
    let marker = requests.next()?.try_into().ok()?;
    requests.next().is_none().then_some(marker)
}

pub const EARLY_EOS_CASE_DOMAIN: &[u8] = b"MISAKA/private/QF1/court/early-eos/v1";
pub const READOUT_CASE_DOMAIN: &[u8] = b"MISAKA/private/QF1/court/readout-chunk/v1";
pub const READOUT_VERDICT_DOMAIN: &[u8] = b"MISAKA/private/QF1/court/readout-chunk/verdict/v1";
pub const EARLY_EOS_VERDICT_DOMAIN: &[u8] = b"MISAKA/private/QF1/court/early-eos/verdict/v1";
pub const TIR_LANE_CASE_DOMAIN: &[u8] = b"MISAKA/private/QF1/court/tir-lane/v1";
pub const TIR_LANE_VERDICT_DOMAIN: &[u8] = b"MISAKA/private/QF1/court/tir-lane/verdict/v1";
const DECISION_CASE_DOMAIN: &[u8] = b"MISAKA/private/QF1/court/decode-decision/v1";
const DECISION_VERDICT_DOMAIN: &[u8] = b"MISAKA/private/QF1/court/decode-decision/verdict/v1";
const INPUT_CASE_DOMAIN: &[u8] = b"MISAKA/private/QF1/court/exec-input/v1";
const INPUT_VERDICT_DOMAIN: &[u8] = b"MISAKA/private/QF1/court/exec-input/verdict/v1";
const GEOMETRY_CASE_DOMAIN: &[u8] = b"MISAKA/private/QF1/court/trace-geometry/v1";
const GEOMETRY_VERDICT_DOMAIN: &[u8] = b"MISAKA/private/QF1/court/trace-geometry/verdict/v1";
// The larger End disclosure has 377 record bytes and two paths of at most
// 63 digests each. The particular Original fixes the exact lengths.
const MAX_DISCLOSURE_BYTES: usize = END_BYTES + LAST_CHUNK_BYTES + 2 * 63 * 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Qf1TerminalRelation {
    Stop,
    End,
    EarlyEos,
    ReadoutChunk,
    TirLane,
    DecodeDecision,
    ExecInput,
    TraceGeometry,
}

impl Qf1TerminalRelation {
    pub(crate) fn code(self) -> u8 {
        match self {
            Self::Stop => 0,
            Self::End => 1,
            Self::EarlyEos => 2,
            Self::ReadoutChunk => 3,
            Self::TirLane => 4,
            Self::DecodeDecision => 5,
            Self::ExecInput => 6,
            Self::TraceGeometry => 7,
        }
    }

    pub fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Stop),
            1 => Some(Self::End),
            2 => Some(Self::EarlyEos),
            3 => Some(Self::ReadoutChunk),
            4 => Some(Self::TirLane),
            5 => Some(Self::DecodeDecision),
            6 => Some(Self::ExecInput),
            7 => Some(Self::TraceGeometry),
            _ => None,
        }
    }

    pub fn allows_mismatch_notice(self) -> bool {
        matches!(self, Self::Stop | Self::End | Self::EarlyEos)
    }

    pub fn certified_case_domains(self) -> Option<(&'static [u8], &'static [u8])> {
        match self {
            Self::Stop | Self::End => None,
            Self::EarlyEos => Some((EARLY_EOS_CASE_DOMAIN, EARLY_EOS_VERDICT_DOMAIN)),
            Self::ReadoutChunk => Some((READOUT_CASE_DOMAIN, READOUT_VERDICT_DOMAIN)),
            Self::TirLane => Some((TIR_LANE_CASE_DOMAIN, TIR_LANE_VERDICT_DOMAIN)),
            Self::DecodeDecision => Some((DECISION_CASE_DOMAIN, DECISION_VERDICT_DOMAIN)),
            Self::ExecInput => Some((INPUT_CASE_DOMAIN, INPUT_VERDICT_DOMAIN)),
            Self::TraceGeometry => Some((GEOMETRY_CASE_DOMAIN, GEOMETRY_VERDICT_DOMAIN)),
        }
    }

    /// Maximum disclosure accepted by the on-chain carrier for this relation.
    pub fn max_disclosure_bytes(self) -> usize {
        match self {
            Self::ReadoutChunk => crate::palw_qf1::readout_court::MAX_DISCLOSURE_BYTES,
            Self::TirLane => crate::palw_qf1::tir_court::MAX_DISCLOSURE_BYTES,
            Self::DecodeDecision => crate::palw_qf1::decision_court::MAX_DISCLOSURE_BYTES,
            Self::ExecInput => crate::palw_qf1::input_court::MAX_DISCLOSURE_BYTES,
            Self::TraceGeometry => crate::palw_qf1::readout_court::MAX_PROGRAM_DISCLOSURE_BYTES,
            _ => MAX_DISCLOSURE_BYTES,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Qf1TerminalCarrierError {
    Missing,
    Multiple,
    Encoding,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Qf1TerminalCarrier<'a> {
    pub relation: Qf1TerminalRelation,
    pub original_block: Hash64,
    pub disclosure: &'a [u8],
}

/// Worst additional key/value bytes for one retained local parameter piece:
/// body key, metadata key with count/digest, and Claim-to-inventory reference.
pub const SHARED_PARAMETER_OVERHEAD_BYTES: u64 = 76 + (76 + 8 + 64) + (76 + 64);
pub const PARAMETER_TAG: &[u8; 8] = b"QF1HPAR1";

#[derive(Clone)]
pub struct ParameterPiece {
    pub(crate) shared_reference: bool,
    pub(crate) original: Hash64,
    pub(crate) reservation: Hash64,
    pub(crate) index: u32,
    pub(crate) bytes: Vec<u8>,
    pub(crate) block: Hash64,
    pub(crate) parent: Hash64,
}

impl ParameterPiece {
    pub fn transaction(block: &Block) -> Option<&crate::tx::Transaction> {
        let mut txs = block
            .transactions
            .iter()
            .filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && tx.payload.starts_with(PARAMETER_TAG));
        let tx = txs.next()?;
        txs.next().is_none().then_some(tx)
    }

    pub fn encode(piece: &[u8]) -> Vec<u8> {
        [PARAMETER_TAG.as_slice(), piece].concat()
    }

    /// Recheck the signed fragment payload against the selected state before submission.
    pub fn can_submit(
        chain: [u8; 64],
        state: &PalwChainStateV2,
        reference: Moe2AwardReference,
        parent: Hash64,
        candidate_daa: u64,
        origin: &Block,
        close: &Block,
        payload: &[u8],
    ) -> bool {
        Self::can_submit_native_v1(chain, state, reference, parent, candidate_daa, origin, close, payload).unwrap_or(false)
    }

    pub fn can_submit_native_v1(
        chain: [u8; 64],
        state: &PalwChainStateV2,
        reference: Moe2AwardReference,
        parent: Hash64,
        candidate_daa: u64,
        origin: &Block,
        close: &Block,
        payload: &[u8],
    ) -> Result<bool, NativeDecodeErrorV1<&'static str>> {
        Self::validated_fragment_native_v1(
            &chain,
            state,
            Moe2AwardSource::archived(reference),
            parent,
            candidate_daa,
            origin,
            close,
            payload,
        )
        .map(|part| part.is_some())
    }

    fn validated_fragment_native_v1<'a>(
        chain: &[u8; 64],
        state: &'a PalwChainStateV2,
        source: Moe2AwardSource<'_>,
        parent: Hash64,
        candidate_daa: u64,
        origin: &Block,
        close: &Block,
        payload: &'a [u8],
    ) -> Result<Option<(Hash64, u32, &'a [u8])>, NativeDecodeErrorV1<&'static str>> {
        let mut resource = None;
        let result = (|| -> Option<(Hash64, u32, &'a [u8])> {
            let bytes = payload.strip_prefix(PARAMETER_TAG)?;
            if bytes.len() < 4 || bytes.len() > crate::palw_qf1::hex64_history::PARAM_FRAGMENT_BYTES {
                return None;
            }
            let reference = source.reference;
            let (block, _) = state.qf1_original_receipt(reference.claim)?;
            if state.last_point()?.block != parent
                || block != origin.hash()
                || !state.qf1_parameter_window_open(reference.claim, candidate_daa)
                || state.qf1_court_outcome(reference.claim) == Some(crate::palw_state_v2::Qf1CourtOutcome::Refuted)
                || Moe2AwardReference::from_transactions(origin.transactions.iter()).ok()? != reference
            {
                return None;
            }
            let (_, registration, _, _) = match authenticate_certified_original(chain, state, source, close, origin) {
                Ok(value) => value,
                Err(why) => {
                    if let NativeDecodeErrorV1::Resource(why) = crate::palw_qf1::hex64_input::selected_gc2::authentication_error(why) {
                        resource = Some(why);
                    }
                    return None;
                }
            };
            if !registration.ticket_qualified_panel {
                return None;
            }
            let descriptor = certified_hex64_descriptor(state, close.hash(), &registration).ok()??;
            let class = state.tir_class_v1(&registration.class_id)?;
            let local = state.qf1_local_evidence_policy(reference.claim).is_some();
            if local && state.qf1_local_artifact_root(reference.claim) != Some(registration.model_root) {
                return None;
            }
            // A four-byte index is a paid reference to a previously authenticated
            // shared fragment. The new Claim rechecks it against its own program.
            let bytes = if let Ok(index) = <[u8; 4]>::try_from(bytes) {
                if !local {
                    return None;
                }
                state.qf1_shared_parameter_piece(reference.claim, u32::from_le_bytes(index))?
            } else {
                bytes
            };
            let index =
                match crate::palw_qf1::hex64_history::verify_parameter_piece_native_v1(&class.program, registration.model_root, bytes)
                {
                    Ok(index) => index,
                    Err(NativeDecodeErrorV1::Decode(_)) => return None,
                    Err(NativeDecodeErrorV1::Resource(why)) => {
                        resource = Some(why);
                        return None;
                    }
                };
            if state.qf1_parameter_piece(reference.claim, index).is_some()
                || !state.qf1_parameter_count_fits(reference.claim, 1)
                || state.qf1_shared_parameter_piece(reference.claim, index).is_some_and(|prior| prior != bytes)
                || !state.qf1_has_fragment_room(
                    reference.claim,
                    reference.reservation,
                    state.qf1_parameter_bytes(reference.claim, bytes.len())?,
                )
            {
                return None;
            }
            Some((descriptor, index, bytes))
        })();
        match resource {
            Some(why) => Err(NativeDecodeErrorV1::Resource(why)),
            None => Ok(result),
        }
    }

    pub fn prepare(
        params: &crate::config::params::Params,
        chain: [u8; 64],
        state: &PalwChainStateV2,
        parent: Hash64,
        candidate: &Block,
        origin: &Block,
        close: &Block,
        lookup: impl FnOnce(&crate::tx::TransactionOutpoint) -> Option<crate::tx::UtxoEntry>,
    ) -> Option<(Self, [u8; 64])> {
        Self::prepare_native_v1(params, chain, state, parent, candidate, origin, close, lookup).ok().flatten()
    }

    pub fn prepare_native_v1(
        params: &crate::config::params::Params,
        chain: [u8; 64],
        state: &PalwChainStateV2,
        parent: Hash64,
        candidate: &Block,
        origin: &Block,
        close: &Block,
        lookup: impl FnOnce(&crate::tx::TransactionOutpoint) -> Option<crate::tx::UtxoEntry>,
    ) -> Result<Option<(Self, [u8; 64])>, NativeDecodeErrorV1<&'static str>> {
        use sha3::{Digest, Sha3_512};
        let Some((source, tx)) = (|| {
            let (source, reference_tx) = Moe2AwardSource::from_transactions_with_carrier(candidate.transactions.iter()).ok()?;
            let reference = source.reference;
            if !candidate.header.direct_parents().contains(&parent) {
                return None;
            }
            let tx = Self::transaction(candidate)?;
            Qf1TerminalCarrier::check_signed_filing_capacity(params, state, reference.claim, tx, reference_tx).ok()?;
            if tx.payload.len() > PARAMETER_TAG.len() + crate::palw_qf1::hex64_history::PARAM_FRAGMENT_BYTES {
                return None;
            }
            if Qf1FilingSource::from_transaction(tx, lookup).funding.is_none() {
                return None;
            }
            Some((source, tx))
        })() else {
            return Ok(None);
        };
        let reference = source.reference;
        let Some((descriptor, index, bytes)) =
            Self::validated_fragment_native_v1(&chain, state, source, parent, candidate.header.daa_score, origin, close, &tx.payload)?
        else {
            return Ok(None);
        };
        let block = origin.hash();
        let piece = Self {
            shared_reference: tx.payload.len() == PARAMETER_TAG.len() + 4,
            original: reference.claim,
            reservation: reference.reservation,
            bytes: bytes.to_vec(),
            index,
            block: candidate.hash(),
            parent,
        };
        let marker = Sha3_512::new()
            .chain_update(b"MISAKA/PALW/HEX64/parameter-part/v1")
            .chain_update(chain)
            .chain_update(reference.claim.as_bytes())
            .chain_update(block.as_bytes())
            .chain_update(descriptor.as_bytes())
            .chain_update(tx.id().as_bytes())
            .finalize()
            .into();
        Ok(Some((piece, marker)))
    }
}

pub struct HistoryWork {
    pub local_cache_until: Option<u64>,
    pub original_block: Hash64,
    pub job: Hash64,
    pub job_tokens: u32,
    pub decoder: crate::palw_qf1::decoder_spec::RegisteredDecoder,
    pub counts: [u64; 4],
    pub roots: [Hash64; 4],
    pub descriptor: Hash64,
    pub attempt: [u8; 32],
    pub ticket: [u8; 32],
    pub limit: u32,
    pub eos: Option<u32>,
    service_policy: Option<super::winner_clock::Policy>,
    pub frame: Vec<u8>,
    gc2_input: Option<SelectedGc2Input>,
    _frame_native: Option<NativeDemandLeaseV1>,
}

impl HistoryWork {
    pub fn maximum_position_tiles(&self) -> u32 {
        self.service_policy.map_or(0, |p| p.max_position_tiles)
    }

    pub fn from_original(
        chain: [u8; 64],
        state: &PalwChainStateV2,
        claim: Hash64,
        block: &Block,
        close: &Block,
    ) -> Result<Option<Self>, &'static str> {
        Self::from_original_native_v1(chain, state, claim, block, close).map_err(replay::legacy_reason)
    }

    pub fn from_original_native_v1(
        chain: [u8; 64],
        state: &PalwChainStateV2,
        claim: Hash64,
        block: &Block,
        close: &Block,
    ) -> Result<Option<Self>, NativeDecodeErrorV1<&'static str>> {
        let until = if state.qf1_split_open(claim) { state.qf1_hard_end(claim) } else { state.qf1_filing_end(claim) };
        use NativeDecodeErrorV1::Decode;
        let deadline = until.ok_or(Decode("missing QF1 original contract window"))?;
        let daa = state.last_point().ok_or(Decode("missing selected Court point"))?.daa_score;
        if !state.qf1_case_window_open_at(claim, deadline, daa)
            || (!state.qf1_split_open(claim) && !state.qf1_filing_open_at(claim, daa))
        {
            return Ok(None);
        }
        Self::from_authenticated_original(chain, state, claim, block, close)
    }

    /// Reopen a retained award while its selected material contract or any
    /// ordinary ongoing hold still owns the full external evidence.
    pub fn for_retention_audit_v1(
        chain: [u8; 64],
        state: &PalwChainStateV2,
        claim: Hash64,
        block: &Block,
        close: &Block,
    ) -> Result<Option<Self>, NativeDecodeErrorV1<&'static str>> {
        use NativeDecodeErrorV1::{Decode, Resource};
        let held = state.qf1_material_required_at_tip(claim).map_err(|e| {
            if e.kind() == std::io::ErrorKind::WouldBlock {
                Resource(crate::palw_native_resource_v1::NativeCoverageV1::unsupported::<HistoryWork>(
                    "retained QF1 material",
                    &e.to_string(),
                ))
            } else {
                Decode("malformed original material retention state")
            }
        })?;
        if !held {
            return Ok(None);
        }
        Self::from_authenticated_original(chain, state, claim, block, close)
    }
    /// Anonymous provider acquisition and ordinary-cache cleanup authenticate
    /// the same signed Original, even after its ordinary filing window.
    pub fn for_gc2_trace_archive_v3(
        chain: [u8; 64],
        state: &PalwChainStateV2,
        claim: Hash64,
        block: &Block,
        close: &Block,
    ) -> Result<Option<Self>, NativeDecodeErrorV1<&'static str>> {
        use NativeDecodeErrorV1::Decode;
        let daa = state.last_point().ok_or(Decode("missing selected TRACE point"))?.daa_score;
        if state.gc2_trace_retention(claim, daa).map_err(|_| Decode("invalid signed TRACE policy"))?.is_none() {
            return Ok(None);
        }
        Self::from_authenticated_original(chain, state, claim, block, close)
    }

    /// Gate C's signed independent replay reservation provides its own window.
    /// Reopen the entire numerical job at the selected native point.
    pub fn for_gate_c_assignment_v2(
        state: &PalwChainStateV2,
        freeze: &crate::palw_state_v2::gc2_panel_v2::Gc2PanelFreeze,
        block: &Block,
        close: &Block,
    ) -> Result<Option<Self>, NativeDecodeErrorV1<&'static str>> {
        use NativeDecodeErrorV1::Decode;
        let point = state.last_point().ok_or(Decode("missing Gate C native point"))?;
        let selection = freeze.selection();
        if !(selection.replay_from_daa..selection.replay_until_daa_exclusive).contains(&point.daa_score) {
            return Ok(None);
        }
        let subject = freeze.subject();
        if block.hash() != freeze.history().original || close.hash() != freeze.work().execution_anchor {
            return Err(Decode("Gate C replay source locator mismatch"));
        }
        let work = Self::from_authenticated_original(freeze.work().network_id.as_bytes(), state, subject.original_id, block, close)?
            .ok_or(Decode("Gate C signed Original lacks its historical numerical job"))?;
        if work.canonical_attempt() != Some(subject.attempt)
            || work.original_block != block.hash()
            || work.counts != subject.counts
            || work.roots != subject.roots
            || work.ticket != subject.ticket
            || work.descriptor != freeze.work().model_descriptor
        {
            return Err(Decode("Gate C selected replay differs from canonical Original job"));
        }
        Ok(Some(work))
    }
    /// Both minimal-review roles use the immutable Original's complete
    /// numerical job, gated by their actual native allocation and deadline.
    pub fn for_minimal_review_v2(
        state: &PalwChainStateV2,
        claim: Hash64,
        role: crate::palw_minimal_review_v1::ReviewRoleV1,
        allocation: Hash64,
        block: &Block,
        close: &Block,
    ) -> Result<Option<Self>, NativeDecodeErrorV1<&'static str>> {
        use NativeDecodeErrorV1::Decode;
        let Some((origin, exec)) = crate::palw_fast_worker_v1::minimal_review::replay_locator(state, claim, role, allocation)
            .map_err(|_| Decode("invalid native minimal-review allocation"))?
        else {
            return Ok(None);
        };
        if origin != block.hash() || exec != close.hash() {
            return Err(Decode("minimal replay source locator mismatch"));
        }
        let source = state
            .gc2_original_source(claim)
            .map_err(|_| Decode("invalid minimal Original source"))?
            .ok_or(Decode("missing minimal Original source"))?;
        let work = Self::from_authenticated_original(source.work.network_id.as_bytes(), state, claim, block, close)?
            .ok_or(Decode("minimal Original lacks its historical numerical job"))?;
        if work.canonical_attempt() != Some(source.subject.attempt)
            || work.counts != source.subject.counts
            || work.roots != source.subject.roots
            || work.ticket != source.subject.ticket
            || work.descriptor != source.work.model_descriptor
        {
            return Err(Decode("minimal replay differs from original committed numerical job"));
        }
        Ok(Some(work))
    }
    /// Actual native Original used by its owner accounting worker, before the
    /// independent reviewer draw exists. No reviewer authority is created here.
    pub fn for_minimal_original_v2(
        state: &PalwChainStateV2,
        claim: Hash64,
        block: &Block,
        close: &Block,
    ) -> Result<Option<Self>, NativeDecodeErrorV1<&'static str>> {
        use NativeDecodeErrorV1::Decode;
        let Some((origin, exec)) = crate::palw_fast_worker_v1::minimal_review::original_locator(state, claim)
            .map_err(|_| Decode("invalid native minimal Original"))?
        else {
            return Ok(None);
        };
        if origin != block.hash() || exec != close.hash() {
            return Err(Decode("minimal Original historical source mismatch"));
        }
        let source = state
            .gc2_original_source(claim)
            .map_err(|_| Decode("invalid actual minimal source"))?
            .ok_or(Decode("minimal Original source missing"))?;
        let work = Self::from_authenticated_original(source.work.network_id.as_bytes(), state, claim, block, close)?
            .ok_or(Decode("minimal Original lost numerical history"))?;
        if work.canonical_attempt() != Some(source.subject.attempt)
            || work.counts != source.subject.counts
            || work.roots != source.subject.roots
            || work.ticket != source.subject.ticket
            || work.descriptor != source.work.model_descriptor
        {
            return Err(Decode("minimal Original history changed committed work"));
        }
        Ok(Some(work))
    }
    fn from_authenticated_original(
        chain: [u8; 64],
        state: &PalwChainStateV2,
        claim: Hash64,
        block: &Block,
        close: &Block,
    ) -> Result<Option<Self>, NativeDecodeErrorV1<&'static str>> {
        use NativeDecodeErrorV1::Decode;
        let (origin, _) = state.qf1_original_receipt(claim).ok_or(Decode("missing Original receipt"))?;
        if origin != block.hash() {
            return Ok(None);
        }
        let source = Moe2AwardSource::from_transactions(block.transactions.iter()).map_err(|e| Decode(e.reason()))?;
        let reference = source.reference;
        if reference.claim != claim || reference.close != close.hash() {
            return Err(Decode("incorrect Original reference"));
        }
        let (original, registration, _, _) = authenticate_certified_original(&chain, state, source, close, block)
            .map_err(crate::palw_qf1::hex64_input::selected_gc2::authentication_error)?;
        if !registration.ticket_qualified_panel {
            return Ok(None);
        }
        let descriptor = certified_hex64_descriptor(state, close.hash(), &registration)
            .map_err(Decode)?
            .ok_or(Decode("missing HEX64 descriptor"))?;
        let gc2_input = if registration.gc2_terms.is_some() {
            Some(SelectedGc2Input::open(state, reference, origin, &original, close, descriptor, &registration)?)
        } else {
            None
        };
        let (decoder, frame) = match &gc2_input {
            Some(input) => {
                (input.decoder.clone(), crate::palw_qf1::hex64_input::certified_hex64_program(close, descriptor).map_err(Decode)?.2)
            }
            None => crate::palw_qf1::hex64_input::certified_decoder(close, descriptor, &registration).map_err(Decode)?,
        };
        let (frame, frame_native) = if gc2_input.is_some() { replay::clone_gc2_frame(frame)? } else { (frame.to_vec(), None) };
        let local_cache_until = state.qf1_local_evidence_policy(claim).and_then(|_| state.qf1_hard_end(claim));
        Ok(Some(Self {
            local_cache_until,
            original_block: origin,
            descriptor,
            attempt: reference.attempt,
            ticket: *original.ticket(),
            limit: decoder.spec.max_new_tokens,
            service_policy: registration.court_policy,
            eos: decoder.spec.eos,
            job: registration.job,
            job_tokens: registration.job_tokens,
            counts: original.counts_and_roots().0,
            roots: original.counts_and_roots().1,
            decoder,
            frame,
            gc2_input,
            _frame_native: frame_native,
        }))
    }
}

/// Decide whether a selected-branch parameter fragment still needs a paid carrier.
fn needs_parameter_piece(selected: Option<&[u8]>, expected: &[u8]) -> Result<bool, &'static str> {
    match selected {
        None => Ok(true),
        Some(prior) if prior == expected => Ok(false),
        Some(_) => Err("conflicting authenticated parameter piece"),
    }
}

#[cfg(test)]
mod parameter_preflight_tests {
    use super::needs_parameter_piece;

    #[test]
    fn selected_fragment_must_match_before_funding_an_opening() {
        assert_eq!(needs_parameter_piece(None, b"piece"), Ok(true));
        assert_eq!(needs_parameter_piece(Some(b"piece"), b"piece"), Ok(false));
        assert!(needs_parameter_piece(Some(b"other"), b"piece").is_err());
    }
}

impl<'a> Qf1TerminalCarrier<'a> {
    pub fn check_filing_capacity(
        params: &crate::config::params::Params,
        state: &PalwChainStateV2,
        claim: Hash64,
        disclosure_bytes: usize,
    ) -> Result<(), &'static str> {
        if let Some(rate) = state.qf1_winner_service_rate(claim)?
            && !super::winner_capacity::covered_filing_fits(params, disclosure_bytes, rate)
        {
            return Err("Court filing exceeds its reserved transport rate");
        }
        Ok(())
    }

    /// The actual signed pair can contain extra fields beyond the canonical
    /// funding envelope. Validate the pair used by the candidate or submitter.
    pub fn check_signed_filing_capacity(
        params: &crate::config::params::Params,
        state: &PalwChainStateV2,
        claim: Hash64,
        filing: &crate::tx::Transaction,
        reference: &crate::tx::Transaction,
    ) -> Result<(), &'static str> {
        if let Some(rate) = state.qf1_winner_service_rate(claim)? {
            let calc = crate::mass::MassCalculator::new_with_consensus_params(params);
            let first = calc.calc_non_contextual_masses(filing);
            let second = calc.calc_non_contextual_masses(reference);
            let compute = first.compute_mass.checked_add(second.compute_mass).ok_or("Court filing Mass overflow")?;
            let transient = first.transient_mass.checked_add(second.transient_mass).ok_or("Court filing Mass overflow")?;
            if !rate.includes_transport(compute, transient) {
                return Err("signed filing exceeds Court transport reservation");
            }
        }
        Ok(())
    }

    /// Preflight a public history filing using the same signed Original,
    /// certificate and arithmetic relation used at block inclusion.
    pub fn next_history_step(
        chain: [u8; 64],
        state: &PalwChainStateV2,
        claim: Hash64,
        block: &Block,
        close: &Block,
        params: &[u8],
        evidence: &[u8],
        network_params: &crate::config::params::Params,
        candidate_daa: u64,
    ) -> Result<Option<[Vec<u8>; 2]>, &'static str> {
        Self::next_history_step_native_v1(chain, state, claim, block, close, params, evidence, network_params, candidate_daa)
            .map_err(replay::legacy_reason)
    }

    pub fn next_history_step_native_v1(
        chain: [u8; 64],
        state: &PalwChainStateV2,
        claim: Hash64,
        block: &Block,
        close: &Block,
        params: &[u8],
        evidence: &[u8],
        network_params: &crate::config::params::Params,
        candidate_daa: u64,
    ) -> Result<Option<[Vec<u8>; 2]>, NativeDecodeErrorV1<&'static str>> {
        Self::next_history_step_impl_v1(chain, state, claim, block, close, params, evidence, network_params, candidate_daa)
            .map_err(replay::ReplayFailure::into_native)
    }

    fn next_history_step_impl_v1(
        chain: [u8; 64],
        state: &PalwChainStateV2,
        claim: Hash64,
        block: &Block,
        close: &Block,
        params: &[u8],
        evidence: &[u8],
        network_params: &crate::config::params::Params,
        candidate_daa: u64,
    ) -> Result<Option<[Vec<u8>; 2]>, replay::ReplayFailure> {
        if evidence.starts_with(b"PALWHCR2") {
            let Some(work) = HistoryWork::from_original_native_v1(chain, state, claim, block, close)? else { return Ok(None) };
            let reference = Moe2AwardReference::from_transactions(block.transactions.iter()).map_err(|e| e.reason())?;
            let pieces = crate::palw_qf1::hex64_history::split_parameters_native_v1(params, &work.descriptor.as_bytes())
                .map_err(|why| replay::history_failure(why, "invalid history preparation fragments"))?;
            let count = pieces.len();
            if evidence.len() != 21 + 4 * count + 64 || usize::from(evidence[20]) != count {
                return Err("history manifest shape differs from parameter stream".into());
            }
            let mut missing = None;
            let mut missing_pieces = 0;
            let mut steps = if work.service_policy.is_some() { 1u64 } else { 2 };
            let mut bytes = 0u64;
            for ((index, data), field) in pieces.into_iter().zip(evidence[21..21 + count * 4].chunks_exact(4)) {
                if field != index.to_le_bytes() {
                    return Err("history parameter references differ".into());
                }
                if needs_parameter_piece(state.qf1_parameter_piece(claim, index), data)? {
                    steps += 1;
                    missing_pieces += 1;
                    bytes = bytes
                        .checked_add(state.qf1_parameter_bytes(claim, data.len()).ok_or("parameter charge overflow")?)
                        .ok_or("parameter charge overflow")?;
                    match state.qf1_shared_parameter_piece(claim, index) {
                        Some(prior) if prior != data => return Err("shared fragment differs from selected model".into()),
                        Some(_) => {
                            missing.get_or_insert(&data[..4]);
                        }
                        None => {
                            missing.get_or_insert(data);
                        }
                    }
                }
            }
            if let Some(data) = missing {
                let (origin, _) = state.qf1_original_receipt(claim).ok_or("missing Original receipt")?;
                let deadline = state.qf1_hard_end(claim).ok_or("missing Court adjudication window")?;
                let delay = work.service_policy.map_or(1, |p| p.daa_per_service_unit);
                steps.checked_mul(delay).ok_or("history service duration overflow")?;
                let current = candidate_daa;
                if !state.qf1_parameter_window_open(claim, current)
                    || !state.qf1_parameter_count_fits(claim, missing_pieces)
                    || origin != block.hash()
                    || !state.qf1_data_steps_fit_at(claim, current, steps, delay, deadline)
                    || !state.qf1_has_fragment_room(claim, reference.reservation, bytes)
                {
                    return Ok(None);
                }
                let selected =
                    crate::palw_qf1::hex64_history::SelectedParts { state, claim, close, counts: work.counts, roots: work.roots };
                if !selected
                    .checks_staged_filing_native_v1(work.descriptor.as_bytes(), work.attempt, work.ticket, params, evidence)
                    .map_err(|why| replay::history_failure(why, "invalid staged history disclosure"))?
                {
                    return Ok(None);
                }
                return Ok(Some([ParameterPiece::encode(data), reference.encode().to_vec()]));
            }
        }
        Self::checked_history_filing_impl_v1(chain, state, claim, block, close, evidence, network_params, candidate_daa)
    }

    /// Prepare the next paid transaction from a complete, locally held witness. Only
    /// the individual authenticated openings and the final ordinary filing enter blocks.
    pub fn prepared_history_filing(
        chain: [u8; 64],
        state: &PalwChainStateV2,
        claim: Hash64,
        block: &Block,
        close: &Block,
        evidence: &[u8],
        network_params: &crate::config::params::Params,
        candidate_daa: u64,
    ) -> Result<Option<[Vec<u8>; 2]>, &'static str> {
        Self::prepared_history_filing_for(chain, state, claim, block, close, evidence, network_params, candidate_daa, None)
    }

    pub fn prepared_history_filing_for(
        chain: [u8; 64],
        state: &PalwChainStateV2,
        claim: Hash64,
        block: &Block,
        close: &Block,
        evidence: &[u8],
        network_params: &crate::config::params::Params,
        candidate_daa: u64,
        payer: Option<Hash64>,
    ) -> Result<Option<[Vec<u8>; 2]>, &'static str> {
        Self::prepared_history_filing_for_native_v1(chain, state, claim, block, close, evidence, network_params, candidate_daa, payer)
            .map_err(replay::legacy_reason)
    }

    pub fn prepared_history_filing_for_native_v1(
        chain: [u8; 64],
        state: &PalwChainStateV2,
        claim: Hash64,
        block: &Block,
        close: &Block,
        evidence: &[u8],
        network_params: &crate::config::params::Params,
        candidate_daa: u64,
        payer: Option<Hash64>,
    ) -> Result<Option<[Vec<u8>; 2]>, NativeDecodeErrorV1<&'static str>> {
        Self::prepared_history_filing_for_impl_v1(chain, state, claim, block, close, evidence, network_params, candidate_daa, payer)
            .map_err(replay::ReplayFailure::into_native)
    }

    fn prepared_history_filing_for_impl_v1(
        chain: [u8; 64],
        state: &PalwChainStateV2,
        claim: Hash64,
        block: &Block,
        close: &Block,
        evidence: &[u8],
        network_params: &crate::config::params::Params,
        candidate_daa: u64,
        payer: Option<Hash64>,
    ) -> Result<Option<[Vec<u8>; 2]>, replay::ReplayFailure> {
        use crate::palw_qf1::hex64_history::{
            split_parameters_native_v1 as split_parameters, unpack_direct_filing_native_v1 as unpack_direct_filing,
        };
        let raw = if evidence.starts_with(TAG) {
            let header = TAG.len() + 65;
            if evidence.len() < header || evidence[TAG.len()] != Qf1TerminalRelation::TirLane.code() {
                return Self::checked_history_filing_impl_v1(
                    chain,
                    state,
                    claim,
                    block,
                    close,
                    evidence,
                    network_params,
                    candidate_daa,
                );
            }
            if &evidence[TAG.len() + 1..header] != block.hash().as_byte_slice() {
                return Err("different public Original".into());
            }
            &evidence[header..]
        } else {
            evidence
        };
        if !state.qf1_filing_open_at(claim, candidate_daa) {
            return match payer.filter(|_| state.qf1_split_open(claim)) {
                Some(owner) => super::split_filing::next_native_v1(chain, state, claim, block, close, raw, owner, candidate_daa)
                    .map_err(replay::ReplayFailure::from),
                None => Ok(None),
            };
        }
        let rate = state.qf1_winner_service_rate(claim)?;
        if let Some(rate) = rate
            && raw.starts_with(b"PALWHCW1")
            && state.qf1_split_filing_policy(claim).is_some()
        {
            let Some(work) = HistoryWork::from_original_native_v1(chain, state, claim, block, close)? else { return Ok(None) };
            let class = state.tir_class_v1(&work.decoder.class_id).ok_or("missing certified Court class")?;
            if let Some(packed) = crate::palw_qf1::hex64_history::packed::pack(&work, &class.program, raw)
                .map_err(|_| "invalid inline opening for packed Court filing")?
                && super::winner_capacity::covered_filing_fits(network_params, packed.len(), rate)
            {
                return Self::checked_history_filing_impl_v1(
                    chain,
                    state,
                    claim,
                    block,
                    close,
                    &packed,
                    network_params,
                    candidate_daa,
                );
            }
        }
        let direct = match rate {
            Some(rate) => {
                raw.len() <= crate::palw_qf1::hex64_history::MAX_FILING_BYTES
                    && super::winner_capacity::covered_filing_fits(network_params, raw.len(), rate)
            }
            None => super::winner_capacity::direct_history_fits(network_params, raw.len()),
        };
        if !raw.starts_with(b"PALWHCW1") || direct || state.qf1_deadlines(claim).is_none() {
            return Self::checked_history_filing_impl_v1(chain, state, claim, block, close, evidence, network_params, candidate_daa);
        }
        if let Some(payer) = payer
            && state.qf1_split_filing_policy(claim).is_some()
            && let Some(pair) = super::split_filing::next_native_v1(chain, state, claim, block, close, raw, payer, candidate_daa)?
        {
            return Ok(Some(pair));
        }
        let Some(work) = HistoryWork::from_original_native_v1(chain, state, claim, block, close)? else { return Ok(None) };
        let policy = work.service_policy.ok_or("missing direct filing policy")?;
        let reference = Moe2AwardReference::from_transactions(block.transactions.iter()).map_err(|e| e.reason())?;
        let mut seen = std::collections::HashSet::new();
        let mut next = None;
        let mut needed = 0u64;
        let mut stock = 0i128;
        let mut peak = 0i128;
        let local = state.qf1_local_evidence_policy(claim).is_some();
        let mut nodes = std::collections::BTreeMap::new();
        let mut position_counts = std::collections::BTreeMap::new();
        let result = unpack_direct_filing(&work, raw, |opening, record, path| {
            if local && let Some((position, count, _)) = super::panel_material::opened_tile_root(opening, work.counts[3], record) {
                position_counts.insert(position, count);
            }
            if !seen.insert(opening) {
                return Ok(());
            }
            if let Some((prior, siblings)) = state.qf1_retained_opening(claim, opening) {
                if (prior, siblings.as_ref()) != (record, path) {
                    return Err("different selected opening".into());
                }
                return Ok(());
            }
            let actor = opening.key(claim);
            let mut bytes = u16::try_from(record.len()).map_err(|_| "oversized local opening")?.to_be_bytes().to_vec();
            bytes.extend(record);
            bytes.extend(path);
            let pending = state.qf1_material_request_exists(claim, actor);
            if local {
                let count = if opening.tile.is_some() {
                    let pos = u32::try_from(opening.index).map_err(|_| "invalid nested opening position")?;
                    u64::from(*position_counts.get(&pos).ok_or("nested opening lacks authenticated position")?)
                } else {
                    work.counts[opening.tree as usize - 1]
                };
                stock += state.qf1_quote_shared_opening_delta(claim, opening, count, &bytes, &mut nodes)?;
            } else if !pending {
                stock += bytes.len() as i128;
            }
            peak = peak.max(stock);
            needed += 1;
            if next.is_none() {
                next = Some(
                    if pending && state.qf1_pending_material_case_at(claim, actor, candidate_daa).map_err(|e| e.to_string())?.is_some()
                    {
                        let packet = [super::panel_material::REPLY_TAG.as_slice(), actor.as_byte_slice(), bytes.as_slice()].concat();
                        if !state.qf1_check_public_material_reply(claim, actor, &packet).map_err(|e| e.to_string())? {
                            return Err("ineligible prepared material response".into());
                        }
                        packet
                    } else {
                        opening.supplied_packet(claim, &bytes).ok_or("oversized prepared material")?
                    },
                );
            }
            Ok(())
        })
        .map_err(|why| replay::history_failure(why, "invalid ordered local arithmetic disclosure"))?;
        let Some((params, filing)) = result else { return Ok(None) };
        if let Some(packet) = next {
            if filing.starts_with(b"PALWHCR2") {
                let mut missing_pieces = 0;
                for (leaf, data) in split_parameters(params, &work.descriptor.as_bytes())
                    .map_err(|why| replay::history_failure(why, "invalid local parameters"))?
                {
                    if needs_parameter_piece(state.qf1_parameter_piece(claim, leaf), data)? {
                        missing_pieces += 1;
                        needed += 1;
                        stock = stock
                            .checked_add(i128::from(state.qf1_parameter_bytes(claim, data.len()).ok_or("parameter charge overflow")?))
                            .ok_or("parameter charge overflow")?;
                    }
                }
                if !state.qf1_parameter_count_fits(claim, missing_pieces) {
                    return Ok(None);
                }
            }
            let now = candidate_daa;
            let hard = state.qf1_hard_end(claim).ok_or("missing Court deadline")?;
            if (packet.starts_with(super::panel_material::PUBLIC_END_REQUEST_TAG) && !state.qf1_service_tail_fits(claim, now, 0))
                || !state.qf1_has_fragment_room(
                    claim,
                    reference.reservation,
                    u64::try_from(peak.max(stock)).map_err(|_| "shared filing charge overflow")?,
                )
                || needed
                    .checked_add(1)
                    .is_none_or(|steps| !state.qf1_data_steps_fit_at(claim, now, steps, policy.daa_per_service_unit, hard))
            {
                return Ok(None);
            }
            return Ok(Some([packet, reference.encode().to_vec()]));
        }
        Self::next_history_step_impl_v1(chain, state, claim, block, close, params, &filing, network_params, candidate_daa)
    }

    pub fn checked_history_filing(
        chain: [u8; 64],
        state: &PalwChainStateV2,
        claim: Hash64,
        block: &Block,
        close: &Block,
        evidence: &[u8],
        network_params: &crate::config::params::Params,
        candidate_daa: u64,
    ) -> Result<Option<[Vec<u8>; 2]>, &'static str> {
        Self::checked_history_filing_native_v1(chain, state, claim, block, close, evidence, network_params, candidate_daa)
            .map_err(replay::legacy_reason)
    }

    pub fn checked_history_filing_native_v1(
        chain: [u8; 64],
        state: &PalwChainStateV2,
        claim: Hash64,
        block: &Block,
        close: &Block,
        evidence: &[u8],
        network_params: &crate::config::params::Params,
        candidate_daa: u64,
    ) -> Result<Option<[Vec<u8>; 2]>, NativeDecodeErrorV1<&'static str>> {
        Self::checked_history_filing_impl_v1(chain, state, claim, block, close, evidence, network_params, candidate_daa)
            .map_err(replay::ReplayFailure::into_native)
    }

    fn checked_history_filing_impl_v1(
        chain: [u8; 64],
        state: &PalwChainStateV2,
        claim: Hash64,
        block: &Block,
        close: &Block,
        evidence: &[u8],
        network_params: &crate::config::params::Params,
        candidate_daa: u64,
    ) -> Result<Option<[Vec<u8>; 2]>, replay::ReplayFailure> {
        let point = state.last_point().ok_or("missing selected Court point")?;
        let (origin, _) = state.qf1_original_receipt(claim).ok_or("missing Original receipt")?;
        state.qf1_filing_end(claim).ok_or("missing QF1 filing window")?;
        if origin != block.hash() || candidate_daa < point.daa_score || !state.qf1_filing_open_at(claim, candidate_daa) {
            return Ok(None);
        }
        let source = Moe2AwardSource::from_transactions(block.transactions.iter()).map_err(|e| e.reason())?;
        let reference = source.reference;
        if reference.claim != claim || reference.close != close.hash() {
            return Err("incorrect Original reference".into());
        }
        let (original, registration, _, _) = authenticate_certified_original(&chain, state, source, close, block)
            .map_err(crate::palw_qf1::hex64_input::selected_gc2::authentication_error)?;
        if !registration.ticket_qualified_panel {
            return Ok(None);
        }
        let descriptor = certified_hex64_descriptor(state, close.hash(), &registration)?.ok_or("missing HEX64 descriptor")?;
        let class = state.tir_class_v1(&registration.class_id).ok_or("missing certified HEX64 class")?;
        let (counts, roots) = original.counts_and_roots();
        let selected = crate::palw_qf1::hex64_history::SelectedParts { state, claim, close, counts, roots };
        let gc2 = if registration.gc2_terms.is_some() {
            Some(SelectedGc2Input::open(state, reference, origin, &original, close, descriptor, &registration)?)
        } else {
            None
        };
        let packet = if evidence.starts_with(TAG) {
            let decoded = Qf1TerminalCarrier::decode(evidence).map_err(|_| "invalid public filing")?;
            if decoded.original_block != origin {
                return Err("public filing belongs to another Original".into());
            }
            decoded
        } else {
            Qf1TerminalCarrier { original_block: origin, relation: Qf1TerminalRelation::TirLane, disclosure: evidence }
        };
        use crate::palw_qf1::{hex64_history, hex64_terminal, hex64_tiles};
        let spec = descriptor.as_bytes();
        let ticket = original.ticket();
        let disclosure = packet.disclosure;
        Self::check_filing_capacity(network_params, state, claim, disclosure.len())?;
        let refuted = match packet.relation {
            Qf1TerminalRelation::TirLane => {
                hex64_history::judge_native_v1(&spec, &reference.attempt, ticket, &registration, class, selected, disclosure)
            }
            Qf1TerminalRelation::TraceGeometry => {
                hex64_tiles::judge_geometry(&spec, &reference.attempt, ticket, class, disclosure).map_err(NativeDecodeErrorV1::Decode)
            }
            Qf1TerminalRelation::ReadoutChunk => {
                hex64_tiles::judge_readout(&spec, &reference.attempt, ticket, disclosure).map_err(NativeDecodeErrorV1::Decode)
            }
            Qf1TerminalRelation::DecodeDecision => {
                hex64_tiles::judge_decision(&spec, &reference.attempt, ticket, class, disclosure).map_err(NativeDecodeErrorV1::Decode)
            }
            Qf1TerminalRelation::End => hex64_terminal::check_ticket_end(&spec, &reference.attempt, ticket, disclosure)
                .map(|r| matches!(r, hex64_terminal::TerminalOutcome::Mismatch(_)))
                .map_err(NativeDecodeErrorV1::Decode),
            Qf1TerminalRelation::EarlyEos => hex64_terminal::check_ticket_interior_eos(&spec, &reference.attempt, ticket, disclosure)
                .map_err(NativeDecodeErrorV1::Decode),
            Qf1TerminalRelation::ExecInput => crate::palw_qf1::hex64_input::judge(
                state,
                claim,
                close,
                descriptor,
                &registration,
                &reference.attempt,
                (counts[0], roots[0]),
                disclosure,
                gc2.as_ref(),
            )
            .map_err(|why| NativeDecodeErrorV1::Decode(why.to_owned())),
            _ => return Err("unsupported registered decoder relation".into()),
        }
        .map_err(|why| replay::history_failure(why, "invalid public decoder disclosure"))?;
        if !refuted {
            return Ok(None);
        }
        Ok(Some([packet.encode().map_err(|_| "invalid history filing size")?, reference.encode().to_vec()]))
    }

    pub fn encode(&self) -> Result<Vec<u8>, Qf1TerminalCarrierError> {
        if self.disclosure.is_empty() || self.disclosure.len() > self.relation.max_disclosure_bytes() {
            return Err(Qf1TerminalCarrierError::Encoding);
        }
        let mut payload = Vec::with_capacity(TAG.len() + 1 + 64 + self.disclosure.len());
        payload.extend_from_slice(TAG);
        payload.push(self.relation.code());
        payload.extend_from_slice(self.original_block.as_byte_slice());
        payload.extend_from_slice(self.disclosure);
        Ok(payload)
    }

    pub fn decode(payload: &'a [u8]) -> Result<Self, Qf1TerminalCarrierError> {
        use Qf1TerminalCarrierError::Encoding;
        let (tag, fields) = payload.strip_prefix(TAG).and_then(|bytes| bytes.split_first()).ok_or(Encoding)?;
        let relation = Qf1TerminalRelation::from_code(*tag).ok_or(Encoding)?;
        let (block, disclosure) = fields.split_first_chunk::<64>().ok_or(Encoding)?;
        if disclosure.is_empty() || disclosure.len() > relation.max_disclosure_bytes() {
            return Err(Encoding);
        }
        Ok(Self { relation, original_block: Hash64::from_bytes(*block), disclosure })
    }

    pub fn from_block(block: &'a Block) -> Result<Self, Qf1TerminalCarrierError> {
        Self::filing_from_block(block).map(|(carrier, _)| carrier)
    }

    pub fn filing_from_block(block: &'a Block) -> Result<(Self, &'a crate::tx::Transaction), Qf1TerminalCarrierError> {
        use Qf1TerminalCarrierError::{Missing, Multiple};
        let mut carriers =
            block.transactions.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && tx.payload.starts_with(TAG));
        let carrier = carriers.next().ok_or(Missing)?;
        if carriers.next().is_some() {
            return Err(Multiple);
        }
        Ok((Self::decode(&carrier.payload)?, carrier))
    }
}

/// The optional fee source is a single authenticated ML-DSA-87 input with positive
/// fees and change to the same key. Paying for a filing does not establish finder priority.
#[derive(Clone, Copy, Debug, PartialEq, Eq, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub struct Qf1FilingSource {
    pub transaction: Hash64,
    pub funding: Option<(crate::tx::TransactionOutpoint, Hash64)>,
}

impl Qf1FilingSource {
    pub fn from_transaction(
        tx: &crate::tx::Transaction,
        lookup: impl FnOnce(&crate::tx::TransactionOutpoint) -> Option<crate::tx::UtxoEntry>,
    ) -> Self {
        let funding = match (&tx.inputs[..], &tx.outputs[..]) {
            ([input], [change]) => lookup(&input.previous_outpoint)
                .filter(|entry| entry.amount > change.value && entry.script_public_key == change.script_public_key)
                .and_then(|entry| {
                    crate::mldsa87_primitives::authenticated_first_payer(&crate::tx::PopulatedTransaction::new(tx, vec![entry]))
                })
                .map(|owner| (input.previous_outpoint, owner)),
            _ => None,
        };
        Self { transaction: tx.id(), funding }
    }
}

/// First effective computational refutation of this Original on the selected branch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub struct Qf1RefutationReceipt {
    pub case: Hash64,
    pub decision: Hash64,
    pub verdict_marker: [u8; 64],
    pub filing: Qf1FilingSource,
}

/// Authenticated outcome from a candidate's own Court carrier. It names the
/// exact Original. It can withhold an award but cannot authorize one.
#[derive(Clone, Debug, PartialEq, Eq, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub struct Qf1TerminalRuling {
    pub(crate) original: Hash64,
    pub(crate) case: Hash64,
    pub(crate) verdict: [u8; 64],
    pub(crate) deadline: u64,
    pub(crate) refuted: bool,
}

impl Qf1TerminalRuling {
    pub fn refutes_original(&self) -> bool {
        self.refuted
    }

    /// The caller supplies the validated Original block from the candidate's
    /// selected history. The parent must fund the exact EXEC registration.
    pub fn prepare(
        chain: [u8; 64],
        parent: &PalwChainStateV2,
        source: Moe2AwardSource<'_>,
        slot_close_daa: u64,
        original_block: &Block,
        candidate: &Block,
    ) -> Result<Self, &'static str> {
        if parent.execution_close_known(source.reference.close).map_err(|_| "invalid accepted EXEC close")? {
            return Err("recorded QF1 EXEC close requires its certificate");
        }
        source.reference.check_parent_reservation(parent, candidate.header.daa_score)?;
        let (original, registration) = authenticate_original(&chain, source, slot_close_daa, original_block)?;
        let (ruling, marker) =
            Self::judge::<true>(chain, source.reference, original_block.hash(), original, &registration, candidate, None, None)
                .map_err(|why| replay::legacy_reason(why.into_native()))?;
        ruling.committed(candidate, marker)
    }

    /// The Original and close bodies come from the selected chain. Require
    /// the admitted Original's own reference before opening its commitments.
    pub fn prepare_certified(
        params: &crate::config::params::Params,
        chain: [u8; 64],
        parent: &PalwChainStateV2,
        source: Moe2AwardSource<'_>,
        close: &Block,
        original_block: &Block,
        candidate: &Block,
    ) -> Result<Self, &'static str> {
        Self::prepare_certified_native_v1(params, chain, parent, source, close, original_block, candidate)
            .map_err(replay::legacy_reason)
    }

    /// Local capacity remains distinguishable from malformed evidence through
    /// the ordinary consensus caller. It must never disqualify a peer block.
    pub fn prepare_certified_native_v1(
        params: &crate::config::params::Params,
        chain: [u8; 64],
        parent: &PalwChainStateV2,
        source: Moe2AwardSource<'_>,
        close: &Block,
        original_block: &Block,
        candidate: &Block,
    ) -> Result<Self, NativeDecodeErrorV1<&'static str>> {
        let (ruling, marker) =
            Self::judge_certified_native_v1::<true>(params, chain, parent, source, close, original_block, candidate)?;
        ruling.committed(candidate, marker).map_err(NativeDecodeErrorV1::Decode)
    }

    /// The template may commit an independently verified refutation submitted by any actor.
    /// A matching opening cannot create an automatic hold on another producer's work.
    pub fn public_refutation_marker(
        params: &crate::config::params::Params,
        chain: [u8; 64],
        parent: &PalwChainStateV2,
        source: Moe2AwardSource<'_>,
        close: &Block,
        original_block: &Block,
        candidate: &Block,
    ) -> Option<[u8; 64]> {
        Self::public_refutation_marker_native_v1(params, chain, parent, source, close, original_block, candidate).ok().flatten()
    }

    pub fn public_refutation_marker_native_v1(
        params: &crate::config::params::Params,
        chain: [u8; 64],
        parent: &PalwChainStateV2,
        source: Moe2AwardSource<'_>,
        close: &Block,
        original_block: &Block,
        candidate: &Block,
    ) -> Result<Option<[u8; 64]>, NativeDecodeErrorV1<&'static str>> {
        let (ruling, marker) =
            Self::judge_certified_native_v1::<false>(params, chain, parent, source, close, original_block, candidate)?;
        Ok(ruling.refuted.then_some(marker))
    }

    fn committed(self, candidate: &Block, marker: [u8; 64]) -> Result<Self, &'static str> {
        if qf1_marker(candidate) != Some(marker) {
            return Err("QF1 case differs from the candidate commitment");
        }
        Ok(self)
    }

    fn judge_certified_native_v1<const REQUIRE_COMMITMENT: bool>(
        params: &crate::config::params::Params,
        chain: [u8; 64],
        parent: &PalwChainStateV2,
        source: Moe2AwardSource<'_>,
        close: &Block,
        original_block: &Block,
        candidate: &Block,
    ) -> Result<(Self, [u8; 64]), NativeDecodeErrorV1<&'static str>> {
        use NativeDecodeErrorV1::Decode;
        let reference = source.reference;
        let (admitted_block, original, registration, context) = (|| -> Result<_, &'static str> {
            if parent.qf1_winner_service_rate(reference.claim)?.is_some() {
                let (case, filing) = Qf1TerminalCarrier::filing_from_block(candidate).map_err(|_| "invalid native Court filing")?;
                let (included, reference_tx) =
                    Moe2AwardSource::from_transactions_with_carrier(candidate.transactions.iter()).map_err(|err| err.reason())?;
                if included.reference != reference {
                    return Err("Court filing uses a different reservation");
                }
                Qf1TerminalCarrier::check_filing_capacity(params, parent, reference.claim, case.disclosure.len())?;
                Qf1TerminalCarrier::check_signed_filing_capacity(params, parent, reference.claim, filing, reference_tx)?;
            }
            let (admitted_block, deadline) = parent.qf1_original_receipt(reference.claim).ok_or("missing QF1 Original receipt")?;
            if admitted_block != original_block.hash()
                || Moe2AwardReference::from_transactions(original_block.transactions.iter()).map_err(|error| error.reason())?
                    != reference
            {
                return Err("QF1 Court case differs from the admitted Original");
            }
            let (original, registration, _, context) = authenticate_certified_original(&chain, parent, source, close, original_block)?;
            if deadline != registration.deadline_exclusive_daa {
                return Err("QF1 Court case differs from the admitted deadline");
            }
            Ok((admitted_block, original, registration, context))
        })()
        .map_err(crate::palw_qf1::hex64_input::selected_gc2::authentication_error)?;
        let gc2 = if registration.gc2_terms.is_some() {
            let descriptor = certified_hex64_descriptor(parent, reference.close, &registration)
                .map_err(Decode)?
                .ok_or(Decode("missing GC2 Court descriptor"))?;
            Some(SelectedGc2Input::open(parent, reference, admitted_block, &original, close, descriptor, &registration)?)
        } else {
            None
        };
        Self::judge::<REQUIRE_COMMITMENT>(
            chain,
            reference,
            admitted_block,
            original,
            &registration,
            candidate,
            Some((parent, context, close)),
            gc2.as_ref(),
        )
        .map_err(replay::ReplayFailure::into_native)
    }

    fn judge<const REQUIRE_COMMITMENT: bool>(
        chain: [u8; 64],
        reference: Moe2AwardReference,
        original_block: Hash64,
        original: Qf1OriginalCarrier<'_>,
        registration: &ExecRegistration<'_>,
        candidate: &Block,
        certified: Option<(&PalwChainStateV2, &[u8], &Block)>,
        gc2: Option<&SelectedGc2Input>,
    ) -> Result<(Self, [u8; 64]), replay::ReplayFailure> {
        if registration.gc2_terms.is_some() != gc2.is_some() {
            return Err("GC2 Court requires its authenticated full-width selected input".into());
        }
        use crate::palw_qf1::terminal::{Qf1TerminalContext, TerminalOutcome};
        use sha3::{Digest, Sha3_512};
        let carrier = Qf1TerminalCarrier::from_block(candidate).map_err(|_| "invalid native QF1 terminal carrier")?;
        let (filing_end, hard_end) = match certified {
            Some((parent, _, _)) => (
                parent.qf1_filing_end(reference.claim).ok_or("missing filing deadline")?,
                parent.qf1_hard_end(reference.claim).ok_or("missing adjudication deadline")?,
            ),
            None => (registration.deadline_exclusive_daa, registration.deadline_exclusive_daa),
        };
        let window = registration.open_daa..filing_end;
        let in_window = match certified {
            Some((state, _, _)) if state.fast_final_contract_exists(reference.claim).map_err(|_| "invalid ms Court contract")? => {
                candidate.header.daa_score >= registration.open_daa
                    && state.qf1_filing_open_at(reference.claim, candidate.header.daa_score)
            }
            _ => window.contains(&candidate.header.daa_score),
        };
        if carrier.original_block != original_block || !in_window {
            return Err("QF1 terminal case differs from its committed Original or window".into());
        }
        let (counts, roots) = original.counts_and_roots();
        let terminal =
            Qf1TerminalContext { attempt: reference.attempt, counts, roots: &roots, decode_limit: registration.decode_tokens };
        let hash = |domain| {
            Sha3_512::new()
                .chain_update(domain)
                .chain_update(chain)
                .chain_update(carrier.original_block.as_bytes())
                .chain_update(reference.claim.as_bytes())
        };
        let hex64 = match certified {
            Some((parent, _, _)) => certified_hex64_descriptor(parent, reference.close, registration)?,
            None => None,
        };
        let (outcome, case_marker, verdict_domain): (_, [u8; 64], &[u8]) = match (hex64, carrier.relation) {
            (Some(descriptor), relation) => {
                use crate::palw_qf1::{hex64_terminal, hex64_tiles};

                let spec = descriptor.as_bytes();
                let (refuted, case_domain, verdict_domain): (bool, &[u8], &[u8]) = match relation {
                    Qf1TerminalRelation::End => {
                        let end = hex64_terminal::check_ticket_end(&spec, &reference.attempt, original.ticket(), carrier.disclosure)
                            .map_err(|_| "invalid HEX64 terminal opening")?;
                        (
                            matches!(end, hex64_terminal::TerminalOutcome::Mismatch(_)),
                            b"MISAKA/PALW/HEX64/court/end/v1",
                            b"MISAKA/PALW/HEX64/court/end/verdict/v1",
                        )
                    }
                    Qf1TerminalRelation::EarlyEos => {
                        let early = hex64_terminal::check_ticket_interior_eos(
                            &spec,
                            &reference.attempt,
                            original.ticket(),
                            carrier.disclosure,
                        )
                        .map_err(|_| "invalid HEX64 interior answer opening")?;
                        (early, b"MISAKA/PALW/HEX64/court/early-eos/v1", b"MISAKA/PALW/HEX64/court/early-eos/verdict/v1")
                    }
                    Qf1TerminalRelation::ReadoutChunk => {
                        let mismatch = hex64_tiles::judge_readout(&spec, &reference.attempt, original.ticket(), carrier.disclosure)
                            .map_err(|_| "invalid registered HEX64 Readout disclosure")?;
                        (mismatch, b"MISAKA/PALW/HEX64/court/readout/v1", b"MISAKA/PALW/HEX64/court/readout/verdict/v1")
                    }
                    Qf1TerminalRelation::TirLane if registration.ticket_qualified_panel => {
                        let (parent, _, _) = certified.ok_or("HEX64 lane requires a certified close")?;
                        let class = parent.tir_class_v1(&registration.class_id).ok_or("missing certified HEX64 class")?;
                        let selected = crate::palw_qf1::hex64_history::SelectedParts {
                            state: parent,
                            claim: reference.claim,
                            close: certified.ok_or("missing certified close")?.2,
                            counts,
                            roots,
                        };
                        let mismatch = crate::palw_qf1::hex64_history::judge_native_v1(
                            &spec,
                            &reference.attempt,
                            original.ticket(),
                            registration,
                            class,
                            selected,
                            carrier.disclosure,
                        )
                        .map_err(|why| replay::history_failure(why, "invalid HEX64 TIR history lane"))?;
                        (mismatch, b"MISAKA/PALW/HEX64/court/tir-lane/v1", b"MISAKA/PALW/HEX64/court/tir-lane/verdict/v1")
                    }
                    Qf1TerminalRelation::TraceGeometry => {
                        let (parent, _, _) = certified.ok_or("HEX64 geometry requires a certified close")?;
                        let class = parent.tir_class_v1(&registration.class_id).ok_or("missing certified HEX64 class")?;
                        let mismatch =
                            hex64_tiles::judge_geometry(&spec, &reference.attempt, original.ticket(), class, carrier.disclosure)
                                .map_err(|_| "invalid registered HEX64 geometry disclosure")?;
                        (mismatch, b"MISAKA/PALW/HEX64/court/geometry/v1", b"MISAKA/PALW/HEX64/court/geometry/verdict/v1")
                    }
                    Qf1TerminalRelation::DecodeDecision => {
                        let (parent, _, _) = certified.ok_or("HEX64 decision requires a certified close")?;
                        let class = parent.tir_class_v1(&registration.class_id).ok_or("missing certified HEX64 class")?;
                        let mismatch =
                            hex64_tiles::judge_decision(&spec, &reference.attempt, original.ticket(), class, carrier.disclosure)
                                .map_err(|_| "invalid registered HEX64 decision disclosure")?;
                        (mismatch, b"MISAKA/PALW/HEX64/court/decision/v1", b"MISAKA/PALW/HEX64/court/decision/verdict/v1")
                    }
                    Qf1TerminalRelation::ExecInput => {
                        let (parent, _, close) = certified.ok_or("HEX64 input requires a certified close")?;
                        let refuted = crate::palw_qf1::hex64_input::judge(
                            parent,
                            reference.claim,
                            close,
                            descriptor,
                            registration,
                            &reference.attempt,
                            (counts[0], roots[0]),
                            carrier.disclosure,
                            gc2,
                        )?;
                        (refuted, b"MISAKA/PALW/HEX64/court/exec-input/v1", b"MISAKA/PALW/HEX64/court/exec-input/verdict/v1")
                    }
                    _ => return Err("unsupported HEX64 Court relation".into()),
                };
                let outcome = if refuted { TerminalOutcome::ComputationRefuted } else { TerminalOutcome::ChallengeNotEstablished };
                (Ok(outcome), hash(case_domain).chain_update(carrier.disclosure).finalize().into(), verdict_domain)
            }
            (None, Qf1TerminalRelation::Stop) => {
                let (record, paths) = carrier.disclosure.split_first_chunk::<22>().ok_or("short QF1 Stop disclosure")?;
                let depth = |count: u64| count.checked_sub(1).map(|n| (u64::BITS - n.leading_zeros()) as usize);
                let answer = depth(counts[1]).ok_or("empty QF1 answer tree")?;
                let trace = depth(counts[3]).ok_or("empty QF1 trace tree")?;
                if answer > 63 || trace > 63 || paths.len() != (answer + trace) * 64 {
                    return Err("invalid QF1 Stop paths".into());
                }
                let (a, t) = paths.split_at(answer * 64);
                let decode =
                    |path: &[u8]| path.chunks_exact(64).map(|word| Hash64::from_bytes(word.try_into().unwrap())).collect::<Vec<_>>();
                let token = u32::from_le_bytes(record[..4].try_into().unwrap());
                let outcome = terminal.judge_stop(token, record[4..].try_into().unwrap(), &decode(a), &decode(t));
                let mut case = hash(b"MISAKA/private/QF1/court/last-answer-stop/v1".as_slice()).chain_update(record);
                case.update([answer as u8]);
                case.update(a);
                case.update([trace as u8]);
                case.update(t);
                (outcome, case.finalize().into(), b"MISAKA/private/QF1/court/last-answer-stop/verdict/v1")
            }
            (None, Qf1TerminalRelation::End) => (
                terminal.judge_end(carrier.disclosure),
                hash(b"MISAKA/private/QF1/court/readout-end/v1".as_slice()).chain_update(carrier.disclosure).finalize().into(),
                b"MISAKA/private/QF1/court/readout-end/verdict/v1",
            ),
            (None, relation) => {
                let (parent, context, _) = certified.ok_or("QF1 case requires a certified EXEC Original")?;
                let (case_domain, verdict_domain) = relation.certified_case_domains().expect("certified relation domains");
                let marker = hash(case_domain).chain_update(carrier.disclosure).finalize().into();
                // A template computes its marker here. Imported blocks must already commit it.
                if REQUIRE_COMMITMENT && qf1_marker(candidate) != Some(marker) {
                    return Err("QF1 case differs from the candidate commitment".into());
                }
                let outcome = match relation {
                    Qf1TerminalRelation::EarlyEos => {
                        terminal.judge_early_eos(carrier.disclosure).map_err(|_| "invalid native QF1 terminal disclosure")?
                    }
                    Qf1TerminalRelation::ReadoutChunk => {
                        crate::palw_qf1::readout_court::judge_registered_readout(&terminal, parent, registration, carrier.disclosure)?
                    }
                    Qf1TerminalRelation::TirLane => {
                        crate::palw_qf1::tir_court::judge_registered_tir(&terminal, parent, registration, carrier.disclosure)?
                    }
                    Qf1TerminalRelation::DecodeDecision => crate::palw_qf1::decision_court::judge_registered_decision(
                        &terminal,
                        parent,
                        registration,
                        carrier.disclosure,
                    )?,
                    Qf1TerminalRelation::ExecInput => crate::palw_qf1::input_court::judge_registered_input(
                        &terminal,
                        parent,
                        registration,
                        context,
                        carrier.disclosure,
                    )?,
                    Qf1TerminalRelation::TraceGeometry => {
                        let (model, record) = ReadoutRegistration::from_native(parent, registration)?;
                        model.judge_trace_geometry(&terminal, record, carrier.disclosure)?
                    }
                    Qf1TerminalRelation::Stop | Qf1TerminalRelation::End => unreachable!("legacy relations handled above"),
                };
                (Ok(outcome), marker, verdict_domain)
            }
        };
        let refuted = outcome.map_err(|_| "invalid native QF1 terminal disclosure")? == TerminalOutcome::ComputationRefuted;
        let verdict = Sha3_512::new()
            .chain_update(verdict_domain)
            .chain_update(candidate.hash().as_bytes())
            .chain_update(case_marker)
            .chain_update([u8::from(refuted)])
            .finalize()
            .into();
        Ok((Self { original: reference.claim, case: candidate.hash(), verdict, deadline: hard_end, refuted }, case_marker))
    }
}
