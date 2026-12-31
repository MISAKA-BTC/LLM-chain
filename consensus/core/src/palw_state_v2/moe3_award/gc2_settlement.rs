//! Immutable GC2 release evidence. Purpose-specific debit rows and the native
//! transition authenticate the output legs and post-state without a root cycle.
use super::gc2_confirmation::Gc2ConfirmedDescendantsV1;
use super::maturity_receipt::MaturityReceipt;
use super::*;
use crate::palw_kernel_route_v1::PalwKernelRouteStateV1;
use crate::palw_native_resource_v1::{NativeWireReaderV1, NativeWireShapeV1};
use crate::tx::TransactionOutpoint;
use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_math::Uint512;
use sha3::{Digest, Sha3_512};
use std::io::{self, Read};

#[derive(BorshSerialize, BorshDeserialize)]
pub(super) struct ConfirmationEvidence {
    pub profile: Hash64,
    pub own_work: Hash64,
    pub own_certificate: Hash64,
    pub selected_parent: Hash64,
    pub parent_root: Hash64,
    pub before_release_root: Hash64,
    pub total: [u8; 64],
    pub depth: u32,
    pub confirmations: Vec<Hash64>,
}

#[derive(BorshSerialize, BorshDeserialize)]
pub(super) struct Record {
    version: u8,
    award: Hash64,
    subject: Hash64,
    policy: Hash64,
    matured_at: Hash64,
    matured_daa: u64,
    funding_outpoint: TransactionOutpoint,
    funding_value: u64,
    funding_utxo_daa: u64,
    source_daa: u64,
    expiry_source: bool,
    close: Hash64,
    slot: u64,
    contract: Hash64,
    source: Hash64,
    reservation: Hash64,
    allocation: Hash64,
    proof: ConfirmationEvidence,
}
const HEADER: usize = 430 + 4 * 64 + 7 * 64 + 4 + 4;
pub(super) fn extent(count: usize) -> Option<usize> {
    HEADER.checked_add(count.checked_mul(64)?)
}
fn failure() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid GC2 maturity evidence shape")
}
/// The caller already consumed the version byte.
pub(super) fn scan<R: Read>(frame: &mut NativeWireReaderV1<R>) -> io::Result<NativeWireShapeV1> {
    frame.skip(356)?;
    if frame.byte()? > 1 {
        return Err(failure());
    }
    frame.skip((HEADER - 1 - 356 - 1 - 4) as u64)?;
    let count = u64::from(frame.word()?);
    if count == 0 || count.checked_mul(64) != Some(frame.remaining()) {
        return Err(failure());
    }
    frame.skip(frame.remaining())?;
    NativeWireShapeV1 { outer_entries: count, collection_entries: count, ..Default::default() }
        .allocation(count, 3 * std::mem::size_of::<Hash64>())
}

fn allocation(claim: Hash64, locked: &LockedAward, award: &AwardReceipt, funding: &IssuedFunding) -> Result<Hash64, &'static str> {
    let opening = AwardReceipt {
        bft_paid: false,
        market_terminal: None,
        unallocated_cash: 0,
        gross_atoms: 0,
        lp_atoms: 0,
        miner_atoms: 0,
        ..award.clone()
    };
    let bytes = borsh::to_vec(&(claim, locked, opening, funding)).map_err(|_| "invalid GC2 custody allocation")?;
    Ok(Hash64::from_bytes(
        Sha3_512::new().chain_update(b"MISAKA/MOE3/GC2/custody-allocation/v2").chain_update(bytes).finalize().into(),
    ))
}
impl Record {
    pub(super) fn issue(
        view: &MaturityReceipt,
        claim: Hash64,
        route: &PalwKernelRouteStateV1,
        locked: &LockedAward,
        award: &AwardReceipt,
        funding: &IssuedFunding,
        proof: &Gc2ConfirmedDescendantsV1,
    ) -> Result<Self, &'static str> {
        let original = super::super::gc2_original_receipt::read_source(route, claim)
            .map_err(|_| "invalid maturity Original")?
            .ok_or("missing maturity Original")?;
        Ok(Self {
            version: 2,
            award: view.award,
            subject: view.subject,
            policy: view.policy,
            matured_at: view.matured_at,
            matured_daa: view.matured_daa,
            funding_outpoint: view.funding_outpoint,
            funding_value: view.funding_value,
            funding_utxo_daa: view.funding_utxo_daa,
            source_daa: view.source_daa,
            expiry_source: view.expiry_source,
            close: view.close,
            slot: view.slot,
            contract: original.work.original_contract,
            source: award.source,
            reservation: award.reservation,
            allocation: allocation(claim, locked, award, funding)?,
            proof: proof.evidence(),
        })
    }
    fn view(&self) -> MaturityReceipt {
        // Read-only shared custody fields used by existing purpose debit owners.
        // Frontier and legacy anchors have no representation in the GC2 wire row.
        MaturityReceipt {
            version: 2,
            award: self.award,
            subject: self.subject,
            policy: self.policy,
            matured_at: self.matured_at,
            matured_daa: self.matured_daa,
            funding_outpoint: self.funding_outpoint,
            funding_value: self.funding_value,
            funding_utxo_daa: self.funding_utxo_daa,
            source_daa: self.source_daa,
            expiry_source: self.expiry_source,
            close: self.close,
            slot: self.slot,
            frontier_blue: 0,
            frontier: Hash64::default(),
            anchors: Vec::new(),
        }
    }
    pub(super) fn read(route: &PalwKernelRouteStateV1, claim: Hash64, raw: &[u8]) -> Result<MaturityReceipt, &'static str> {
        Self::read_verified(route, claim, raw).map(|r| r.view())
    }
    pub(super) fn read_verified(route: &PalwKernelRouteStateV1, claim: Hash64, raw: &[u8]) -> Result<Self, &'static str> {
        let profile = super::super::gc2_protocol_profile::read(route)
            .map_err(|_| "invalid GC2 maturity profile")?
            .ok_or("missing GC2 maturity profile")?;
        let limits = profile.manifest.maturity.ok_or("GC2 maturity rules missing")?;
        if raw.len() < HEADER || raw.len() as u64 > limits.max_custody_bytes {
            return Err("GC2 maturity extent exceeds original custody");
        }
        let count = u32::from_le_bytes(raw[HEADER - 4..HEADER].try_into().map_err(|_| "invalid GC2 witness count")?);
        let terms = super::super::qf1_terminal_court::deferred_award_contract(route, claim).ok_or("missing GC2 original depth")?;
        let budget = super::DeferredMaturityBudget {
            max_original_depth: limits.max_original_depth,
            max_progress_bytes: usize::try_from(limits.max_progress_bytes).map_err(|_| "invalid progress bound")?,
            max_custody_bytes: usize::try_from(limits.max_custody_bytes).map_err(|_| "invalid custody bound")?,
        };
        let (_, _, progress) = budget.bounds(terms.economic_depth)?;
        if count == 0
            || count as usize > super::gc2_discovery::Gc2Search::max_refs(progress, budget.max_custody_bytes)
            || extent(count as usize) != Some(raw.len())
        {
            return Err("GC2 maturity witness extent differs");
        }
        let r: Self = borsh::from_slice(raw).map_err(|_| "invalid GC2 maturity encoding")?;
        let source = super::super::gc2_original_receipt::read_source(route, claim)
            .map_err(|_| "invalid GC2 maturity source")?
            .ok_or("missing GC2 maturity source")?;
        let own = super::super::gc2_certification::checked_work(route, r.proof.own_work)
            .map_err(|_| "invalid own Gate C")?
            .ok_or("missing own Gate C")?;
        if r.version != 2
            || !crate::palw_gc2::registration::funds_court_fault(source.version)
            || own.original != claim
            || own.certificate != r.proof.own_certificate
            || source.work.protocol_profile != r.proof.profile
            || source.work.original_contract != r.contract
            || source.work.execution_anchor != r.close
            || source.work.exec_slot != r.slot
            || source.reservation != r.reservation
            || source.subject.work_key != r.proof.own_work
            || r.proof.selected_parent == r.matured_at
            || [r.proof.selected_parent, r.proof.parent_root, r.proof.before_release_root].contains(&Hash64::default())
        {
            return Err("GC2 maturity identity differs from signed source and own Gate C");
        }
        let award: AwardReceipt = route.aux_row(TABLE, &row(b'r', claim.as_byte_slice())).ok_or("missing GC2 maturity award")?;
        let funding: IssuedFunding = route.aux_row(TABLE, &row(b'U', claim.as_byte_slice())).ok_or("missing GC2 maturity funding")?;
        let raw_lock = route.aux.get(&(TABLE, row(b'L', claim.as_byte_slice()))).ok_or("missing GC2 maturity custody")?;
        let locked = LockedAward::decode_bounded(raw_lock, limits.max_custody_bytes as usize)?;
        if award.block != r.award
            || locked.subject != r.subject
            || locked.policy != r.policy
            || r.matured_at == Hash64::default()
            || r.matured_at == award.block
            || r.matured_daa < locked.award_daa
            || funding.outpoint != r.funding_outpoint
            || funding.output_value != r.funding_value
            || funding.source_daa != r.source_daa
            || funding.expiry_close_slot.is_some() != r.expiry_source
            || funding.expiry_close_slot.is_some_and(|v| v != (r.close, r.slot))
            || award.source != r.source
            || award.reservation != r.reservation
            || award.work != r.proof.own_work
            || allocation(claim, &locked, &award, &funding)? != r.allocation
        {
            return Err("GC2 maturity allocation differs");
        }
        let mut total = Uint512::ZERO;
        let mut anchors = Vec::with_capacity(count as usize);
        for (i, &work) in r.proof.confirmations.iter().enumerate() {
            if work == r.proof.own_work || r.proof.confirmations[..i].contains(&work) {
                return Err("duplicate GC2 maturity work");
            }
            let verified = super::super::gc2_certification::checked_work(route, work)
                .map_err(|_| "invalid GC2 confirming certification")?
                .ok_or("missing GC2 confirming certification")?;
            let weight = Uint512::from_le_bytes(verified.weight_le);
            let (sum, overflow) = total.overflowing_add(weight);
            if weight == Uint512::ZERO || overflow {
                return Err("invalid GC2 maturity confirmation weight");
            }
            total = sum;
            if !anchors.contains(&verified.execution_anchor) {
                anchors.push(verified.execution_anchor);
            }
        }
        if total.to_le_bytes() != r.proof.total
            || total < Uint512::from_le_bytes(profile.manifest.confirmation_work_le)
            || anchors.len() != r.proof.depth as usize
            || r.proof.depth < profile.manifest.confirmation_depth
        {
            return Err("restored GC2 evidence differs from original positive work and depth");
        }
        Ok(r)
    }
    pub(super) fn confirmed(&self) -> &ConfirmationEvidence {
        &self.proof
    }
}

/// A replay can authenticate the parent and the exact post-Court point of
/// insertion independently of the replay direction. Historical UTXO exposure
/// is checked at the same effective point by the existing restore owner.
pub(in crate::palw_state_v2) struct ReleaseEdge {
    claim: Hash64,
    entry: usize,
    parent: Hash64,
    original_root: Hash64,
    before_row: Hash64,
}
impl ReleaseEdge {
    pub(in crate::palw_state_v2) fn read(delta: &PalwStateDeltaV2) -> Result<Option<Self>, PalwStateV2Error> {
        let bad = PalwStateV2Error::DeltaMismatch;
        let mut out = None;
        for (i, entry) in delta.entries.iter().enumerate() {
            let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key, old, new } = entry else { continue };
            let Some(id) = key.strip_prefix(super::maturity_receipt::MATURE) else { continue };
            if ![old.as_ref(), new.as_ref()].into_iter().flatten().any(|bytes| bytes.first() == Some(&2)) {
                continue;
            }
            let (None, Some(bytes), None) = (old, new, &out) else {
                return Err(bad("GC2 maturity must be a single original insertion"));
            };
            let claim = Hash64::from_bytes(id.try_into().map_err(|_| bad("malformed GC2 release identity"))?);
            if bytes.len() < HEADER {
                return Err(bad("truncated GC2 release header"));
            }
            // Read fixed fields only before the native restored state verifies
            // the original maximum and strict selected-certificate references.
            let hash_at = |at: usize| -> Result<Hash64, PalwStateV2Error> {
                Ok(Hash64::from_bytes(bytes[at..at + 64].try_into().map_err(|_| bad("GC2 release hash width"))?))
            };
            if hash_at(1 + 3 * 64)? != delta.point.block || bytes[257..265] != delta.point.daa_score.to_le_bytes() {
                return Err(bad("GC2 maturity journal names another accepting point"));
            }
            let proof = 430 + 4 * 64;
            out = Some(Self {
                claim,
                entry: i,
                parent: hash_at(proof + 3 * 64)?,
                original_root: hash_at(proof + 4 * 64)?,
                before_row: hash_at(proof + 5 * 64)?,
            });
        }
        Ok(out)
    }
    pub(in crate::palw_state_v2) fn parent(&self, s: &PalwChainStateV2) -> Result<(), PalwStateV2Error> {
        if s.last_point().map(|p| p.block) != Some(self.parent) || s.state_root() != self.original_root {
            return Err(PalwStateV2Error::DeltaMismatch("GC2 maturity journal parent/root differs"));
        }
        Ok(())
    }
    pub(in crate::palw_state_v2) fn before_row(&self, s: &PalwChainStateV2, i: usize) -> Result<(), PalwStateV2Error> {
        if self.entry != i {
            return Ok(());
        }
        let bad = PalwStateV2Error::DeltaMismatch;
        let route = s.kernel_route.as_ref().ok_or(bad("missing GC2 maturity replay state"))?;
        let now = s.last_point().ok_or(bad("missing GC2 maturity replay point"))?;
        let source = s
            .gc2_original_source(self.claim)
            .map_err(|_| bad("invalid GC2 maturity Original"))?
            .ok_or(bad("missing GC2 maturity Original"))?;
        if s.state_root() != self.before_row
            || !s.qf1_v5_release_court_ready(self.claim, now.daa_score).map_err(bad)?
            || s.gc2_consensus_fault_receipt(source.work.protocol_profile)
                .map_err(|_| bad("invalid GC2 maturity replay Court"))?
                .is_some()
            || route.aux.contains_key(&(TABLE, super::maturity_receipt::claim_key(super::maturity_receipt::MATURE, self.claim)))
        {
            return Err(bad("GC2 maturity replay lacks clear original post-Court state"));
        }
        Ok(())
    }
    pub(in crate::palw_state_v2) fn applied(&self, s: &PalwChainStateV2) -> Result<(), PalwStateV2Error> {
        let bad = PalwStateV2Error::DeltaMismatch;
        let route = s.kernel_route.as_ref().ok_or(bad("missing GC2 maturity delta state"))?;
        let locked = route.aux.get(&(TABLE, row(b'L', self.claim.as_byte_slice()))).ok_or(bad("missing GC2 custody row"))?;
        let locked = LockedAward::decode_bounded(locked, locked.len()).map_err(bad)?;
        let award = s.moe3_award_receipt(self.claim).ok_or(bad("missing GC2 maturity award"))?;
        let funding = s.moe3_issued_funding(self.claim).ok_or(bad("missing GC2 maturity funding"))?;
        let opening = super::maturity_receipt::custody_opening(route, self.claim, &locked, &award, &funding).map_err(bad)?;
        if !opening.maturity.is_some_and(|r| r.version == 2) {
            return Err(bad("GC2 release journal has no native receipt"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gc2_maturity_reopens_original_funding_and_two_independent_selected_confirmations() {
        use super::super::worker_forfeiture::tests::{install_selected_gate_c_fixture, restorable_gc2_maturity_version};
        use crate::palw_state_v2::gc2_original_receipt::tests::install_funded_fault_source;
        let h = Hash64::from_u64_word;
        let (mut state, claim, locked, award, funding, entry, _) = restorable_gc2_maturity_version(true);
        let source = state.gc2_original_source(claim).unwrap().unwrap();
        let manifest = state.gc2_protocol_manifest().unwrap().unwrap();
        let (own_work, own) = install_selected_gate_c_fixture(&mut state, claim);
        let mut confirmations = Vec::new();
        for slot in [3, 4] {
            let next = install_funded_fault_source(
                state.kernel_route.as_mut().unwrap(),
                &manifest,
                h(700 + slot),
                slot,
                h(100 + slot),
                h(200 + slot),
                h(300 + slot),
                35,
            );
            confirmations.push(install_selected_gate_c_fixture(&mut state, next).0);
        }
        assert_ne!(confirmations[0], confirmations[1]);
        let route = state.kernel_route.as_ref().unwrap();
        let mut r = Record {
            version: 2,
            award: award.block,
            subject: locked.subject,
            policy: locked.policy,
            matured_at: h(801),
            matured_daa: 140,
            funding_outpoint: funding.outpoint,
            funding_value: funding.output_value,
            funding_utxo_daa: entry.block_daa_score,
            source_daa: funding.source_daa,
            expiry_source: funding.expiry_close_slot.is_some(),
            close: source.work.execution_anchor,
            slot: source.work.exec_slot,
            contract: source.work.original_contract,
            source: award.source,
            reservation: award.reservation,
            allocation: allocation(claim, &locked, &award, &funding).unwrap(),
            proof: ConfirmationEvidence {
                profile: source.work.protocol_profile,
                own_work,
                own_certificate: own.certificate,
                selected_parent: h(800),
                parent_root: state.state_root(),
                before_release_root: h(799),
                total: Uint512::from(2u64).to_le_bytes(),
                depth: 2,
                confirmations,
            },
        };
        let read = |record: &Record| Record::read_verified(route, claim, &borsh::to_vec(record).unwrap());
        assert_eq!(read(&r).unwrap().view().funding_outpoint, funding.outpoint);
        r.proof.total = Uint512::from(3u64).to_le_bytes();
        assert!(read(&r).is_err());
        r.proof.total = Uint512::from(2u64).to_le_bytes();
        r.proof.depth = 1;
        assert!(read(&r).is_err());
        r.proof.depth = 2;
        r.funding_value += 1;
        assert!(read(&r).is_err());
        r.funding_value -= 1;
        r.policy = h(710);
        assert!(read(&r).is_err());
        r.policy = locked.policy;
        let second = r.proof.confirmations[1];
        r.proof.confirmations[1] = r.proof.confirmations[0];
        assert!(read(&r).is_err());
        r.proof.confirmations[1] = own_work;
        assert!(read(&r).is_err());
        r.proof.confirmations[1] = second;
        let before = borsh::to_vec(&r).unwrap();
        let mut disconnected = route.clone();
        disconnected.aux.remove(&(TABLE, [crate::palw_state_v2::gc2_certification::WORK, second.as_byte_slice()].concat()));
        assert!(Record::read_verified(&disconnected, claim, &before).is_err());
        assert!(Record::read_verified(route, claim, &before).is_ok());
    }

    #[test]
    fn release_wire_extent_bounds_vector_and_canonical_funding_flag() {
        let h = Hash64::from_u64_word;
        let r = Record {
            version: 2,
            award: h(1),
            subject: h(2),
            policy: h(3),
            matured_at: h(4),
            matured_daa: 100,
            funding_outpoint: TransactionOutpoint::new(h(5), 0),
            funding_value: 104,
            funding_utxo_daa: 20,
            source_daa: 19,
            expiry_source: true,
            close: h(6),
            slot: 3,
            contract: h(7),
            source: h(8),
            reservation: h(9),
            allocation: h(10),
            proof: ConfirmationEvidence {
                profile: h(11),
                own_work: h(12),
                own_certificate: h(13),
                selected_parent: h(14),
                parent_root: h(15),
                before_release_root: h(16),
                total: Uint512::from(5u64).to_le_bytes(),
                depth: 1,
                confirmations: vec![h(17), h(18)],
            },
        };
        let scan_record = |b: &[u8]| {
            let mut f = NativeWireReaderV1::new(b, b.len() as u64);
            f.byte().ok() == Some(2) && scan(&mut f).is_ok() && f.remaining() == 0
        };
        let raw = borsh::to_vec(&r).unwrap();
        assert_eq!(raw.len(), extent(2).unwrap());
        assert!(scan_record(&raw));
        for end in [0, 1, HEADER - 1, HEADER, raw.len() - 1] {
            assert!(!scan_record(&raw[..end]));
        }
        let mut forged = raw.clone();
        forged[HEADER - 4..HEADER].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(!scan_record(&forged));
        let mut wrong_flag = raw.clone();
        wrong_flag[357] = 2;
        assert!(!scan_record(&wrong_flag));
        let mut trailing = raw;
        trailing.push(0);
        assert!(!scan_record(&trailing));
    }
}
