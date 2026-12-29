//! Individually fee-funded pieces of one committed public HEX64 witness.
//! Publishing a prefix never establishes a computational fault.
use super::{
    qf1_original_carrier::{authenticate_certified_original, certified_hex64_descriptor},
    qf1_terminal_carrier::{Qf1FilingSource, Qf1TerminalRelation, Qf1TerminalRuling},
    winner_capacity::SplitFilingPolicy,
};
use crate::{
    Hash64,
    block::Block,
    config::params::Params,
    palw_model_market_v1::moe2::award_reference::{Moe2AwardReference, Moe2AwardSource},
    palw_qf1::{hex64_history, hex64_input::selected_gc2::{SelectedGc2Input, authentication_error}},
    palw_native_resource_v1::NativeDecodeErrorV1,
    palw_state_v2::{PalwChainStateV2, Qf1CourtOutcome},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{Transaction, TransactionOutpoint, UtxoEntry},
};
use borsh::{BorshDeserialize, BorshSerialize};
use misaka_palw_tir::demand::DemandWork;
use sha3::{Digest, Sha3_512};

pub const TAG: &[u8; 8] = b"G14SPLT1";
pub const SPLIT_HEADER_BYTES: usize = 8 + 4 * 64 + 3 * 4 + 1 + 4 + 2 + 2 + 4 + 8 + 8;

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub struct Manifest {
    pub claim: Hash64,
    pub original: Hash64,
    pub digest: Hash64,
    pub bytes: u32,
    pub parts: u32,
    pub relation: u8,
    pub position: u32,
    pub layer: u16,
    pub node: u16,
    pub lane: u32,
    pub hard_until: u64,
    pub payer: Hash64,
    pub min_fee: u64,
}

/// Reopen a retained witness one part at a time. The coordinate prefix
/// may itself span multiple pieces under an older signed chunk size.
pub(crate) struct WitnessDigest {
    digest: Sha3_512,
    header: [u8; 20],
    len: usize,
}

impl WitnessDigest {
    pub(crate) fn new() -> Self {
        Self { digest: Sha3_512::new().chain_update(b"MISAKA/QF1/paid-split/witness/v1"), header: [0; 20], len: 0 }
    }

    pub(crate) fn push(&mut self, bytes: &[u8]) {
        let offset = self.len.min(self.header.len());
        let n = (self.header.len() - offset).min(bytes.len());
        self.header[offset..offset + n].copy_from_slice(&bytes[..n]);
        self.digest.update(bytes);
        self.len = self.len.saturating_add(bytes.len());
    }

    fn finish(self) -> Hash64 {
        Hash64::from_bytes(self.digest.finalize().into())
    }

    pub(crate) fn matches(self, m: &Manifest) -> bool {
        self.len == m.bytes as usize && self.len >= self.header.len()
            && Manifest::coordinates(&self.header) == Some((m.position, m.layer, m.node, m.lane))
            && self.finish() == m.digest
    }
}

impl Manifest {
    pub fn case(&self, chain: &[u8; 64]) -> Hash64 {
        Hash64::from_bytes(
            Sha3_512::new()
                .chain_update(b"MISAKA/QF1/paid-split/contract/v1")
                .chain_update(chain)
                .chain_update(borsh::to_vec(self).expect("fixed split manifest"))
                .finalize()
                .into(),
        )
    }
    pub(crate) fn evidence_hasher(&self) -> Sha3_512 {
        Sha3_512::new()
            .chain_update(b"MISAKA/QF1/evidence/v1")
            .chain_update(super::qf1_terminal_carrier::TAG)
            .chain_update([self.relation])
            .chain_update(self.original.as_bytes())
    }

    pub(crate) fn verdict(&self, chain: &[u8; 64], block: Hash64) -> [u8; 64] {
        Sha3_512::new()
            .chain_update(b"MISAKA/QF1/paid-split/refuted/v1")
            .chain_update(chain)
            .chain_update(self.case(chain).as_bytes())
            .chain_update(block.as_bytes())
            .finalize()
            .into()
    }
    pub(crate) fn digest(bytes: &[u8]) -> Hash64 {
        let mut witness = WitnessDigest::new();
        witness.push(bytes);
        witness.finish()
    }
    pub fn witness_matches(&self, raw: &[u8]) -> bool {
        raw.len() == self.bytes as usize
            && Self::coordinates(raw) == Some((self.position, self.layer, self.node, self.lane))
            && Self::digest(raw) == self.digest
    }
    fn coordinates(raw: &[u8]) -> Option<(u32, u16, u16, u32)> {
        let b = raw.strip_prefix(b"PALWHCW1")?.get(..12)?;
        Some((
            u32::from_le_bytes(b[..4].try_into().ok()?),
            u16::from_le_bytes(b[4..6].try_into().ok()?),
            u16::from_le_bytes(b[6..8].try_into().ok()?),
            u32::from_le_bytes(b[8..].try_into().ok()?),
        ))
    }
}

#[derive(Clone)]
pub struct Update {
    pub(crate) chain: [u8; 64],
    pub(crate) manifest: Manifest,
    pub(crate) case: Hash64,
    pub(crate) index: u32,
    pub(crate) part: Vec<u8>,
    pub(crate) payer: Hash64,
    pub(crate) fee: u64,
    pub(crate) block: Hash64,
    pub(crate) parent: Hash64,
    pub(crate) reference_payment: super::panel_material::MaterialPayment,
    pub(crate) evidence: Option<Hash64>,
    pub(crate) filing: Qf1FilingSource,
    pub(crate) ruling: Option<Qf1TerminalRuling>,
}

fn decode(packet: &[u8]) -> Option<(Manifest, u32, &[u8])> {
    let mut bytes = packet.strip_prefix(TAG)?;
    let m = Manifest::deserialize(&mut bytes).ok()?;
    let index = u32::deserialize(&mut bytes).ok()?;
    Some((m, index, bytes))
}
pub fn minimum_fee(packet: &[u8]) -> Option<u64> {
    Some(decode(packet)?.0.min_fee)
}

fn extent(m: Manifest, p: SplitFilingPolicy, index: u32) -> Option<std::ops::Range<usize>> {
    if p.chunk_bytes == 0
        || m.bytes < 20
        || m.bytes > p.witness_bytes
        || m.bytes as usize > hex64_history::MAX_LOCAL_FILING_BYTES
        || m.parts != m.bytes.div_ceil(p.chunk_bytes)
        || index >= m.parts
        || m.min_fee != p.min_fee_per_part
        || m.min_fee == 0
        || m.relation != Qf1TerminalRelation::TirLane.code()
    {
        return None;
    }
    let start = index.checked_mul(p.chunk_bytes)?;
    Some(start as usize..u64::from(start).checked_add(u64::from(p.chunk_bytes))?.min(u64::from(m.bytes)) as usize)
}

fn position(state: &PalwChainStateV2, chain: &[u8; 64], m: Manifest, p: SplitFilingPolicy, daa: u64) -> Option<u32> {
    let clock = state.qf1_deadlines(m.claim)?;
    if clock.hard_until != m.hard_until
        || !state.qf1_case_window_open_at(m.claim,clock.hard_until.saturating_add(1),daa)
        || state.qf1_original_receipt(m.claim)?.0 != m.original
        || state.qf1_court_outcome(m.claim) == Some(Qf1CourtOutcome::Refuted)
    {
        return None;
    }
    if let Some(w)=state.fast_court_window(m.claim).ok()? {
        if !w.filing_open(){return None;}
    }
    match state.qf1_split_next(m.claim, m.case(chain)).ok()? {
        Some((prev, owner, next)) if prev == m && owner == m.payer && next < m.parts => Some(next),
        None if state.qf1_notice_open_at(m.claim,daa) && state.qf1_split_room(m.claim, p) => Some(0),
        _ => None,
    }
}

pub(crate) fn judge_native_v1(
    chain: &[u8; 64],
    state: &PalwChainStateV2,
    origin: &Block,
    close: &Block,
    m: Manifest,
    raw: &[u8],
) -> Result<Option<bool>, NativeDecodeErrorV1<&'static str>> {
    judge_with_work_native_v1(chain, state, origin, close, m, raw).map(|result| result.map(|(refuted, _)| refuted))
}

/// Return the verdict and its actual local computation units from the same
/// authenticated replay. Transport and storage are charged separately.
pub(crate) fn judge_measured_native_v1(
    chain: &[u8; 64],
    state: &PalwChainStateV2,
    origin: &Block,
    close: &Block,
    m: Manifest,
    raw: &[u8],
) -> Result<Option<(bool, u64)>, NativeDecodeErrorV1<&'static str>> {
    judge_with_work_native_v1(chain, state, origin, close, m, raw)?.map(measured_verdict).transpose()
}

fn measured_verdict((refuted, work): (bool, DemandWork)) -> Result<(bool, u64), NativeDecodeErrorV1<&'static str>> {
    let limits = hex64_history::LIMITS;
    // Every valid single-lane request evaluates at least the target node.
    let units = work.elements.checked_add(work.terms)
        .filter(|_| work.elements > 0 && work.elements <= limits.max_elements && work.terms <= limits.max_terms)
        .ok_or(NativeDecodeErrorV1::Decode("invalid split Court evaluation units"))?;
    Ok((refuted, units))
}

fn judge_with_work_native_v1(
    chain: &[u8; 64],
    state: &PalwChainStateV2,
    origin: &Block,
    close: &Block,
    m: Manifest,
    raw: &[u8],
) -> Result<Option<(bool, DemandWork)>, NativeDecodeErrorV1<&'static str>> {
    use NativeDecodeErrorV1::Decode;
    let source = Moe2AwardSource::from_transactions(origin.transactions.iter()).map_err(|e| Decode(e.reason()))?;
    let r = source.reference;
    if m.claim != r.claim || m.original != origin.hash() || r.close != close.hash() {
        return Err(Decode("different split Court Original"));
    }
    let (orig, reg, _, _) = authenticate_certified_original(chain, state, source, close, origin).map_err(authentication_error)?;
    if !reg.ticket_qualified_panel {
        return Err(Decode("split filing requires a certified winning Original"));
    }
    let spec = certified_hex64_descriptor(state, r.close, &reg).map_err(Decode)?.ok_or(Decode("missing certified HEX64 descriptor"))?;
    let class = state.tir_class_v1(&reg.class_id).ok_or(Decode("missing certified model class"))?;
    // The final split part is a Court entry in its own right. Hold the same
    // full-width input authority and native reservation as ordinary filings.
    let _gc2 = if reg.gc2_terms.is_some() {
        Some(SelectedGc2Input::open(state, r, origin.hash(), &orig, close, spec, &reg)?)
    } else { None };
    let (counts, roots) = orig.counts_and_roots();
    let selected = hex64_history::SelectedParts { state, claim: r.claim, close, counts, roots };
    split_outcome(hex64_history::judge_split_with_work_native_v1(&spec.as_bytes(), &r.attempt, orig.ticket(), &reg, class, selected, raw))
}

fn split_outcome(
    verdict: Result<(bool, DemandWork), NativeDecodeErrorV1<String>>,
) -> Result<Option<(bool, DemandWork)>, NativeDecodeErrorV1<&'static str>> {
    match verdict {
        Ok(outcome) => Ok(Some(outcome)),
        Err(NativeDecodeErrorV1::Decode(_)) => Ok(None),
        Err(NativeDecodeErrorV1::Resource(why)) => Err(NativeDecodeErrorV1::Resource(why)),
    }
}

pub fn next(
    chain: [u8; 64], state: &PalwChainStateV2, claim: Hash64, origin: &Block, close: &Block,
    raw: &[u8], payer: Hash64, daa: u64,
) -> Result<Option<[Vec<u8>; 2]>, &'static str> {
    next_native_v1(chain, state, claim, origin, close, raw, payer, daa).map_err(|error| match error {
        NativeDecodeErrorV1::Decode(why) => why,
        NativeDecodeErrorV1::Resource(_) => "local split Court replay capacity unavailable",
    })
}

pub fn next_native_v1(
    chain: [u8; 64], state: &PalwChainStateV2, claim: Hash64, origin: &Block, close: &Block,
    raw: &[u8], payer: Hash64, daa: u64,
) -> Result<Option<[Vec<u8>; 2]>, NativeDecodeErrorV1<&'static str>> {
    use NativeDecodeErrorV1::Decode;
    let Some((m, index, range)) = (|| -> Result<_, &'static str> {
    let Some(policy) = state.qf1_split_filing_policy(claim) else { return Ok(None) };
    if policy.chunk_bytes == 0 || raw.len() > policy.witness_bytes as usize || raw.len() > hex64_history::MAX_LOCAL_FILING_BYTES {
        return Ok(None);
    }
    let Some((position_coord, layer, node, lane)) = Manifest::coordinates(raw) else { return Ok(None) };
    let bytes = u32::try_from(raw.len()).map_err(|_| "split witness exceeds canonical length")?;
    let m = Manifest {
        claim,
        original: origin.hash(),
        digest: Manifest::digest(raw),
        bytes,
        parts: bytes.div_ceil(policy.chunk_bytes),
        relation: Qf1TerminalRelation::TirLane.code(),
        position: position_coord,
        layer,
        node,
        lane,
        hard_until: state.qf1_deadlines(claim).ok_or("missing signed Court deadlines")?.hard_until,
        payer,
        min_fee: policy.min_fee_per_part,
    };
    let Some(index) = position(state, &chain, m, policy, daa) else { return Ok(None) };
    let range = extent(m, policy, index).ok_or("invalid split extent")?;
        Ok(Some((m, index, range)))
    })().map_err(Decode)? else { return Ok(None) };
    // A resumed payer must not spend another part on a different prefix,
    // even when a sibling branch carried the same manifest and part count.
    if index != 0 && !state.qf1_split_prefix_matches(&m, m.case(&chain), &raw[..range.start]).map_err(Decode)? {
        return Ok(None);
    }
    if judge_native_v1(&chain, state, origin, close, m, raw)? != Some(true) {
        return Ok(None);
    }
    let reference = Moe2AwardReference::from_transactions(origin.transactions.iter()).map_err(|e| Decode(e.reason()))?;
    let wire = [TAG.as_slice(), &borsh::to_vec(&m).expect("fixed manifest"), &index.to_le_bytes(), &raw[range]].concat();
    Ok(Some([wire, reference.encode().to_vec()]))
}

pub fn eligible(state: &PalwChainStateV2, chain: &[u8; 64], claim: Hash64, packet: &[u8], daa: u64) -> bool {
    let Some((m, index, part)) = decode(packet) else { return false };
    let Some(p) = state.qf1_split_filing_policy(claim) else { return false };
    m.claim == claim && extent(m, p, index).is_some_and(|r| r.len() == part.len()) && position(state, chain, m, p, daa) == Some(index)
}

pub fn transaction(block: &Block) -> Option<&Transaction> {
    let mut txs = block.transactions.iter().filter(|t| t.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && t.payload.starts_with(TAG));
    let filing = txs.next()?;
    txs.next().is_none().then_some(filing)
}

pub fn prepare(
    params: &Params, chain: [u8; 64], state: &PalwChainStateV2, parent: Hash64, candidate: &Block,
    origin: &Block, close: &Block, lookup: impl FnMut(&TransactionOutpoint) -> Option<UtxoEntry>,
) -> Option<(Update, [u8; 64])> {
    prepare_native_v1(params, chain, state, parent, candidate, origin, close, lookup).ok().flatten()
}

pub fn prepare_native_v1(
    params: &Params, chain: [u8; 64], state: &PalwChainStateV2, parent: Hash64, candidate: &Block,
    origin: &Block, close: &Block, mut lookup: impl FnMut(&TransactionOutpoint) -> Option<UtxoEntry>,
) -> Result<Option<(Update, [u8; 64])>, NativeDecodeErrorV1<&'static str>> {
    let Some((tx, source, rtx)) = (|| {
        if state.last_point()?.block != parent || !candidate.header.direct_parents().contains(&parent) { return None; }
        let tx = transaction(candidate)?;
        let (source, rtx) = Moe2AwardSource::from_transactions_with_carrier(candidate.transactions.iter()).ok()?;
        Some((tx, source, rtx))
    })() else { return Ok(None) };
    check_pair_native_v1(params, chain, state, parent, candidate.hash(), candidate.header.daa_score,
        origin, close, tx, rtx, source.reference, &mut lookup)
}

pub fn can_submit_pair(
    params: &Params,
    chain: [u8; 64],
    state: &PalwChainStateV2,
    daa: u64,
    origin: &Block,
    close: &Block,
    pair: &[Transaction; 2],
    lookup: impl FnMut(&TransactionOutpoint) -> Option<UtxoEntry>,
) -> bool {
    let Some(point) = state.last_point() else { return false };
    let Ok((source, reference)) = Moe2AwardSource::from_transactions_with_carrier(pair.iter()) else { return false };
    reference.id() == pair[1].id()
        && check_pair_native_v1(
            params,
            chain,
            state,
            point.block,
            point.block,
            daa,
            origin,
            close,
            &pair[0],
            reference,
            source.reference,
            lookup,
        )
        .ok().flatten().is_some()
}

// A native block has separate ceilings on its three Mass axes. The Claim
// additionally owns a particular compute/transient transport reservation.
fn pair_fits(reserved: super::winner_capacity::ServiceVector, block_limit: u64, first: [u64; 3], second: [u64; 3]) -> bool {
    let (Some(compute), Some(transient), Some(storage)) =
        (first[0].checked_add(second[0]), first[1].checked_add(second[1]), first[2].checked_add(second[2]))
    else {
        return false;
    };
    reserved.includes_transport(compute, transient) && compute.max(transient).max(storage) <= block_limit
}

fn check_pair_native_v1(
    params: &Params,
    chain: [u8; 64],
    state: &PalwChainStateV2,
    parent: Hash64,
    block: Hash64,
    daa: u64,
    origin: &Block,
    close: &Block,
    tx: &Transaction,
    rtx: &Transaction,
    r: Moe2AwardReference,
    mut lookup: impl FnMut(&TransactionOutpoint) -> Option<UtxoEntry>,
) -> Result<Option<(Update, [u8; 64])>, NativeDecodeErrorV1<&'static str>> {
    let mut resource = None;
    let outcome = (|| -> Option<(Update, [u8; 64])> {
    let (m, index, part) = decode(&tx.payload)?;
    if tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
        || rtx.payload.as_slice() != r.encode().as_slice()
        || m.claim != r.claim
        || origin.hash() != m.original
        || close.hash() != r.close
        || Moe2AwardReference::from_transactions(origin.transactions.iter()).ok()? != r
        || !eligible(state, &chain, m.claim, &tx.payload, daa)
    {
        return None;
    }
    let mass = crate::mass::MassCalculator::new_with_consensus_params(params);
    let mut pay = |tx: &Transaction| {
        let ([input], [change]) = (tx.inputs.as_slice(), tx.outputs.as_slice()) else { return None };
        let entry = lookup(&input.previous_outpoint)?;
        if change.value == 0 || state.bond(&crate::palw_state_v2::PalwBondKeyV2(input.previous_outpoint)).is_some() {
            return None;
        }
        let fee = entry.amount.checked_sub(change.value)?;
        let source = Qf1FilingSource::from_transaction(tx, |_| Some(entry.clone()));
        let (_, payer) = source.funding?;
        let populated = crate::tx::PopulatedTransaction::new(tx, vec![entry]);
        let contextual = mass.calc_contextual_masses(&populated)?.storage_mass;
        let native = mass.calc_non_contextual_masses(tx);
        (fee > 0 && native.max().max(contextual) <= crate::palw_mode_v2::PALW_MIRRORED_STANDARD_TX_MASS)
            .then_some((fee, payer, source, native, contextual))
    };
    let (fee, payer, filing, first, first_storage) = pay(tx)?;
    let (reference_fee, reference_payer, other, second, second_storage) = pay(rtx)?;
    let reserved = state.qf1_winner_service_rate(m.claim).ok()??;
    if !pair_fits(
        reserved,
        params.max_block_mass,
        [first.compute_mass, first.transient_mass, first_storage],
        [second.compute_mass, second.transient_mass, second_storage],
    ) || filing.funding?.0 == other.funding?.0
        || payer != m.payer
        || reference_payer != payer
        || fee < m.min_fee
    {
        return None;
    }
    let case = m.case(&chain);

    let marker: [u8; 64] = Sha3_512::new()
        .chain_update(b"MISAKA/QF1/paid-split/part/v1")
        .chain_update(chain)
        .chain_update(case.as_bytes())
        .chain_update(index.to_le_bytes())
        .chain_update(tx.id().as_bytes())
        .chain_update(rtx.id().as_bytes())
        .finalize()
        .into();
    let mut ruling = None;
    let mut evidence = None;
    if index.checked_add(1)? == m.parts {
        let mut raw = if index == 0 { Vec::new() } else { state.qf1_split_witness_prefix(m.claim, case, &m).ok()? };
        if raw.len().checked_add(part.len())? != m.bytes as usize {
            return None;
        }
        raw.extend_from_slice(part);
        if !m.witness_matches(&raw) {
            return None;
        }
        let refuted = match judge_native_v1(&chain, state, origin, close, m, &raw) {
            Ok(outcome) => outcome,
            Err(NativeDecodeErrorV1::Decode(_)) => return None,
            Err(NativeDecodeErrorV1::Resource(why)) => { resource = Some(why); return None; }
        };
        if refuted == Some(true) {
            evidence = Some(Hash64::from_bytes(m.evidence_hasher().chain_update(&raw).finalize().into()));
            let verdict = m.verdict(&chain, block);
            ruling = Some(Qf1TerminalRuling {
                original: m.claim,
                case: block,
                verdict,
                deadline: m.hard_until.checked_add(1)?,
                refuted: true,
            });
        }
    }
    let reference_payment =
        super::panel_material::MaterialPayment { transaction: rtx.id(), input: other.funding?.0, payer, fee: reference_fee };
    Some((
        Update {
            reference_payment,
            evidence,
            chain,
            manifest: m,
            case,
            index,
            part: part.to_vec(),
            payer,
            fee,
            block,
            parent,
            filing,
            ruling,
        },
        marker,
    ))
    })();
    match resource {
        Some(why) => Err(NativeDecodeErrorV1::Resource(why)),
        None => Ok(outcome),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measured_ruling_uses_identical_work_for_refutation_and_dismissal() {
        let limits = hex64_history::LIMITS;
        for refuted in [false, true] {
            for (elements, terms) in [(1, 0), (7, 4), (1, 1023), (1, 1024), (limits.max_elements, limits.max_terms)] {
                let result = split_outcome(Ok((refuted, DemandWork { elements, terms }))).unwrap();
                assert_eq!(result.map(measured_verdict).transpose().unwrap(), Some((refuted, elements + terms)));
            }
        }
        for (elements, terms) in [(0, 0), (0, 1), (limits.max_elements + 1, 0), (1, limits.max_terms + 1), (u64::MAX, 1)] {
            assert!(measured_verdict((true, DemandWork { elements, terms })).is_err());
        }
    }

    #[test]
    fn incomplete_or_resource_limited_replay_cannot_supply_a_measured_ruling() {
        use crate::palw_native_resource_v1::{NativeDemandCheckerV1, NativeSnapshotResourceLimitsV1};
        let decoded = split_outcome(Err(NativeDecodeErrorV1::Decode("trailing HEX64 history opening".into()))).unwrap();
        assert_eq!(decoded.map(measured_verdict).transpose().unwrap(), None);
        let checker = NativeDemandCheckerV1::new(NativeSnapshotResourceLimitsV1 { memory_bytes: 0, database_bytes: 0 });
        let cause = checker.reserve_requests_v1(1, 0).err().expect("a single byte must exceed the empty reservation");
        assert!(matches!(split_outcome(Err(NativeDecodeErrorV1::Resource(cause))), Err(NativeDecodeErrorV1::Resource(_))));
    }

    #[test]
    fn signed_parts_use_only_their_claims_reserved_transport() {
        let reserved = super::super::winner_capacity::ServiceVector { compute_mass: 70, transient_mass: 80, verification_units: 1 };
        assert!(pair_fits(reserved, 100, [60, 10, 15], [10, 70, 85]));
        assert!(!pair_fits(reserved, 100, [60, 10, 15], [11, 70, 85]));
        assert!(!pair_fits(reserved, 100, [60, 10, 15], [10, 71, 85]));
        assert!(!pair_fits(reserved, 100, [60, 10, 15], [10, 70, 86]));
        assert!(!pair_fits(reserved, u64::MAX, [0, 0, u64::MAX], [0, 0, 1]));
    }

    #[test]
    fn split_parts_bind_coordinates_owner_network_and_exact_last_length() {
        let raw = [b"PALWHCW1".as_slice(), &[0u8; 12], &[9u8; 4]].concat();
        let hash = Hash64::from_bytes([1; 64]);
        let m = Manifest {
            claim: hash,
            original: hash,
            digest: Manifest::digest(&raw),
            bytes: 24,
            parts: 2,
            relation: Qf1TerminalRelation::TirLane.code(),
            position: 0,
            layer: 0,
            node: 0,
            lane: 0,
            hard_until: 32,
            payer: hash,
            min_fee: 1,
        };
        let p = SplitFilingPolicy { from_daa: 0, cases_per_claim: 1, witness_bytes: 48, chunk_bytes: 16, min_fee_per_part: 1 };
        assert!(m.witness_matches(&raw));
        assert!(!Manifest { lane: 1, ..m }.witness_matches(&raw));
        assert_ne!(m.case(&[1; 64]), m.case(&[2; 64]));
        assert_ne!(m.case(&[1; 64]), Manifest { payer: Hash64::from_bytes([2; 64]), ..m }.case(&[1; 64]));
        assert_eq!(extent(m, p, 1), Some(16..24));
        assert_eq!(extent(m, p, 2), None);
        let packet = [TAG.as_slice(), &borsh::to_vec(&m).unwrap(), &1u32.to_le_bytes(), &raw[16..]].concat();
        assert_eq!(packet.len(), SPLIT_HEADER_BYTES + 8);
        assert_eq!(decode(&packet), Some((m, 1, &raw[16..])));
    }
}
