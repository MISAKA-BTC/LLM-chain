//! Bounded public disclosure for a QF1 terminal Court case. The case and
//! verdict commitments and the Original's openings are checked by the reader.
use super::{
    exec_registration::ExecRegistration,
    qf1_original_carrier::{Qf1OriginalCarrier, authenticate_certified_original, authenticate_original, certified_hex64_descriptor, qf1_marker},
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

pub const TAG: &[u8; 8] = b"TB1QFC01";
// A paid scheduling hint for template builders. The native Court alone
// determines the pending verdict, its marker and its original expiry.
const VERDICT_REQUEST: &[u8; 8] = b"QF1VREQ1";

pub fn encode_verdict_request(marker: [u8; 64]) -> Vec<u8> {
    [VERDICT_REQUEST.as_slice(), &marker].concat()
}

pub fn requested_verdict(txs: &[crate::tx::Transaction]) -> Option<[u8; 64]> {
    let mut requests = txs.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE)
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

    pub(crate) fn from_code(code: u8) -> Option<Self> {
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

    pub(crate) fn allows_mismatch_notice(self) -> bool {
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

impl<'a> Qf1TerminalCarrier<'a> {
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
    pub fn from_transaction(tx: &crate::tx::Transaction, lookup: impl FnOnce(&crate::tx::TransactionOutpoint) -> Option<crate::tx::UtxoEntry>) -> Self {
        let funding = match (&tx.inputs[..], &tx.outputs[..]) {
            ([input], [change]) => lookup(&input.previous_outpoint)
                .filter(|entry| entry.amount > change.value && entry.script_public_key == change.script_public_key)
                .and_then(|entry| crate::mldsa87_primitives::authenticated_first_payer(&crate::tx::PopulatedTransaction::new(tx, vec![entry])))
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
        if parent.tb1_exec_close_receipt(source.reference.close).is_some() {
            return Err("recorded QF1 EXEC close requires its certificate");
        }
        source.reference.check_parent_reservation(parent, candidate.header.daa_score)?;
        let (original, registration) = authenticate_original(&chain, source, slot_close_daa, original_block)?;
        let (ruling, marker) = Self::judge::<true>(chain, source.reference, original_block.hash(), original, &registration, candidate, None)?;
        ruling.committed(candidate, marker)
    }

    /// The Original and close bodies come from the selected chain. Require
    /// the admitted Original's own reference before opening its commitments.
    pub fn prepare_certified(
        chain: [u8; 64],
        parent: &PalwChainStateV2,
        source: Moe2AwardSource<'_>,
        close: &Block,
        original_block: &Block,
        candidate: &Block,
    ) -> Result<Self, &'static str> {
        let (ruling, marker) = Self::judge_certified::<true>(chain, parent, source, close, original_block, candidate)?;
        ruling.committed(candidate, marker)
    }

    /// The template may commit an independently verified refutation submitted by any actor.
    /// A matching opening cannot create an automatic hold on another producer's work.
    pub fn public_refutation_marker(
        chain: [u8; 64], parent: &PalwChainStateV2, source: Moe2AwardSource<'_>,
        close: &Block, original_block: &Block, candidate: &Block,
    ) -> Option<[u8; 64]> {
        let (ruling, marker) = Self::judge_certified::<false>(chain, parent, source, close, original_block, candidate).ok()?;
        ruling.refuted.then_some(marker)
    }

    fn committed(self, candidate: &Block, marker: [u8; 64]) -> Result<Self, &'static str> {
        if qf1_marker(candidate) != Some(marker) {
            return Err("QF1 case differs from the candidate commitment");
        }
        Ok(self)
    }

    fn judge_certified<const REQUIRE_COMMITMENT: bool>(
        chain: [u8; 64], parent: &PalwChainStateV2, source: Moe2AwardSource<'_>,
        close: &Block, original_block: &Block, candidate: &Block,
    ) -> Result<(Self, [u8; 64]), &'static str> {
        let reference = source.reference;
        let (admitted_block, deadline) = parent.qf1_original_receipt(reference.claim).ok_or("missing QF1 Original receipt")?;
        if admitted_block != original_block.hash()
            || Moe2AwardReference::from_transactions(original_block.transactions.iter()).map_err(|error| error.reason())? != reference
        {
            return Err("QF1 Court case differs from the admitted Original");
        }
        let (original, registration, _, context) = authenticate_certified_original(&chain, parent, source, close, original_block)?;
        if deadline != registration.deadline_exclusive_daa {
            return Err("QF1 Court case differs from the admitted deadline");
        }
        Self::judge::<REQUIRE_COMMITMENT>(chain, reference, admitted_block, original, &registration, candidate, Some((parent, context, close)))
    }

    fn judge<const REQUIRE_COMMITMENT: bool>(
        chain: [u8; 64],
        reference: Moe2AwardReference,
        original_block: Hash64,
        original: Qf1OriginalCarrier<'_>,
        registration: &ExecRegistration<'_>,
        candidate: &Block,
        certified: Option<(&PalwChainStateV2, &[u8], &Block)>,
    ) -> Result<(Self, [u8; 64]), &'static str> {
        use crate::palw_qf1::terminal::{Qf1TerminalContext, TerminalOutcome};
        use sha3::{Digest, Sha3_512};
        let carrier = Qf1TerminalCarrier::from_block(candidate).map_err(|_| "invalid native QF1 terminal carrier")?;
        let window = registration.open_daa..registration.deadline_exclusive_daa;
        if carrier.original_block != original_block || !window.contains(&candidate.header.daa_score) {
            return Err("QF1 terminal case differs from its committed Original or window");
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
                        (matches!(end, hex64_terminal::TerminalOutcome::Mismatch(_)),
                            b"MISAKA/PALW/HEX64/court/end/v1", b"MISAKA/PALW/HEX64/court/end/verdict/v1")
                    }
                    Qf1TerminalRelation::EarlyEos => {
                        let early = hex64_terminal::check_ticket_interior_eos(&spec, &reference.attempt, original.ticket(), carrier.disclosure)
                            .map_err(|_| "invalid HEX64 interior answer opening")?;
                        (early, b"MISAKA/PALW/HEX64/court/early-eos/v1", b"MISAKA/PALW/HEX64/court/early-eos/verdict/v1")
                    }
                    Qf1TerminalRelation::ReadoutChunk => {
                        let mismatch = hex64_tiles::judge_readout(&spec, &reference.attempt, original.ticket(), carrier.disclosure)
                            .map_err(|_| "invalid registered HEX64 Readout disclosure")?;
                        (mismatch, b"MISAKA/PALW/HEX64/court/readout/v1", b"MISAKA/PALW/HEX64/court/readout/verdict/v1")
                    }
                    Qf1TerminalRelation::TraceGeometry => {
                        let (parent, _, _) = certified.ok_or("HEX64 geometry requires a certified close")?;
                        let class = parent.tir_class_v1(&registration.class_id).ok_or("missing certified HEX64 class")?;
                        let mismatch = hex64_tiles::judge_geometry(&spec, &reference.attempt, original.ticket(), class, carrier.disclosure)
                            .map_err(|_| "invalid registered HEX64 geometry disclosure")?;
                        (mismatch, b"MISAKA/PALW/HEX64/court/geometry/v1", b"MISAKA/PALW/HEX64/court/geometry/verdict/v1")
                    }
                    Qf1TerminalRelation::DecodeDecision => {
                        let (parent, _, _) = certified.ok_or("HEX64 decision requires a certified close")?;
                        let class = parent.tir_class_v1(&registration.class_id).ok_or("missing certified HEX64 class")?;
                        let mismatch = hex64_tiles::judge_decision(&spec, &reference.attempt, original.ticket(), class, carrier.disclosure)
                            .map_err(|_| "invalid registered HEX64 decision disclosure")?;
                        (mismatch, b"MISAKA/PALW/HEX64/court/decision/v1", b"MISAKA/PALW/HEX64/court/decision/verdict/v1")
                    }
                    Qf1TerminalRelation::ExecInput => {
                        let (_, _, close) = certified.ok_or("HEX64 input requires a certified close")?;
                        let input = crate::palw_qf1::hex64_input::CertifiedInput::open(
                            close, descriptor, registration, &reference.attempt, carrier.disclosure,
                        )?;
                        let refuted = input.commitment(&reference.attempt) != (counts[0], roots[0]);
                        (refuted, b"MISAKA/PALW/HEX64/court/exec-input/v1", b"MISAKA/PALW/HEX64/court/exec-input/verdict/v1")
                    }
                    _ => return Err("unsupported HEX64 Court relation"),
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
                    return Err("invalid QF1 Stop paths");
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
                    return Err("QF1 case differs from the candidate commitment");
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
        Ok((Self { original: reference.claim, case: candidate.hash(), verdict, deadline: window.end, refuted }, case_marker))
    }
}
