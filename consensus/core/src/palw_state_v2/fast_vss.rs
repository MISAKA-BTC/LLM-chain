//! Selected-ledger recurring BGW preparation. Each finite queued real job
//! creates independent EXEC and PANEL RoundRefV2s under its consented ROLE
//! keys. Native cuts, public evidence and Ready are part of branch undo.
use super::*;
use crate::{
    Hash64,
    api::ConsensusApi,
    config::params::Params,
    palw_fast_final600::{ConsensusTimeMs, ExecutionRoundRefV2, FastFinalProfileV1, cycle::CyclePlanV1},
    palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1, NativeWireShapeV1},
    palw_tb1::fast_cycle_vss::{self as crypto, QualifiedRoundV1},
    tx::TransactionOutpoint,
};
use borsh::{BorshDeserialize, BorshSerialize};
use sha3::{Digest, Sha3_512};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
};

pub(crate) mod listing;
mod release;
pub(super) use listing::{listing_cycle_from_route,check_listing_terms};
pub(super) use release::{freeze_listing,listing_freeze_from_route,listing_shares_from_route,listing_publication_keys};
mod review;
mod transition;
mod validation;
pub use release::{
    FastCertificateReceiptV1, FastPublicationPacketV1, FastRoundFreezeReceiptV1, VerifiedFastFreezeV1, VerifiedPublicationV1,
    freeze_commitment, verify_freeze_scope, verify_publication,
    certificate_from_route, publication_window, PublicationWindowV1,
};
pub(super) use release::{bind_publication, bind_round_freeze};
pub(super) use transition::{advance, bind_packet, independent_stock_floor, prepared_stock};
pub use validation::retained_bytes;
pub(crate) use validation::scan_row;
pub(super) use validation::{check_delta, finish_delta, validate_restored_state, validate_state};

pub const PREFIX: &[u8] = b"FastVss/v1/";
const CYCLE: &[u8] = b"FastVss/v1/cycle/";
const ROUND: &[u8] = b"FastVss/v1/round/";
const LISTING_ACTIVE:&[u8]=b"FastVss/v1/market-active/";
// A disjoint, finite stock. No original EXEC/review index slot is borrowed.
const MAX_MARKET_ROWS:usize=256 * 5 * ((crate::palw_fast_final600::PAYLOAD_EXPIRE_MS / crate::palw_fast_final600::EXECUTION_CYCLE_MS) as usize + 3);
fn active_key(row:&CycleVssStateV1)->Vec<u8>{key(if row.plan.listing_pair().is_some(){LISTING_ACTIVE}else{ACTIVE},row.id())}
const ACTIVE: &[u8] = b"FastVss/v1/active/";
const PUBLIC: &[u8] = b"FastVss/v1/public/";
const READY: &[u8] = b"FastVss/v1/ready/";
const TABLE: u8 = super::qf1_terminal_court::TABLE;
const INVALID: PalwStateV2Error = PalwStateV2Error::DeltaMismatch("inconsistent selected recurring BGW cycle");
fn invalid(s: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s)
}
fn key(prefix: &[u8], id: Hash64) -> Vec<u8> {
    [prefix, id.as_byte_slice()].concat()
}
fn digest(domain: &[u8], bytes: &[u8]) -> Hash64 {
    Hash64::from_bytes(Sha3_512::new().chain_update(domain).chain_update(bytes).finalize().into())
}
pub fn cycle_id(lease: Hash64, sequence: u64) -> Hash64 {
    digest(b"MISAKA/PALW/FastFinal600/accepted-cycle/v1", &[lease.as_byte_slice().as_slice(), &sequence.to_be_bytes()].concat())
}

/// Actual native inclusion point plus the selected monotonic consensus clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct PhaseCutV1 {
    pub block: Hash64,
    pub blue_score: u64,
    pub daa_score: u64,
    pub clock_ms: u64,
}
impl PhaseCutV1 {
    fn at(point: PalwBlockContextV2, clock: ConsensusTimeMs) -> Self {
        Self { block: point.block, blue_score: point.blue_score, daa_score: point.daa_score, clock_ms: clock.0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct CycleReadyReceiptV1 {
    pub lease: Hash64,
    pub cycle_sequence: u64,
    /// Actual carrier that finalized the complete Ready cut. Registration uses
    /// this preparation/anchor and this block's DAA, not a predicted timestamp.
    pub accepted: PhaseCutV1,
    pub rounds: [QualifiedRoundV1; 2],
}
impl CycleReadyReceiptV1 {
    pub fn id(&self) -> Hash64 {
        digest(b"MISAKA/PALW/FastFinal600/joint-Ready/v1", &borsh::to_vec(self).expect("fixed cycle Ready"))
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub enum PreparationOutcomeV1 {
    Ready(CycleReadyReceiptV1),
    Failed(PhaseCutV1),
}
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct CycleVssStateV1 {
    pub plan: CyclePlanV1,
    pub profile: FastFinalProfileV1,
    pub initialized: PhaseCutV1,
    /// Inclusive end of exchange, complaints, reveals, Consistent, Ready.
    pub cuts: [Option<PhaseCutV1>; 5],
    pub outcome: Option<PreparationOutcomeV1>,
    /// Payload reclamation is an explicit native state transition.
    pub reclaimed_at: Option<PhaseCutV1>,
}
impl CycleVssStateV1 {
    pub fn id(&self) -> Hash64 {
        if self.plan.listing_pair().is_some() { return self.plan.listing_id(); }
        if self.plan.version == 2 {
            crate::palw_minimal_randomness_v1::review_cycle_id(&self.plan)
        } else {
            cycle_id(self.plan.lease, self.plan.cycle_sequence)
        }
    }
    pub fn phase_bounds(&self, state: &PalwChainStateV2) -> io::Result<[u64; 6]> {
        if self.plan.version == 2 {
            let bounds = review::check_scope(state, self)?.bounds().map_err(invalid)?;
            return Ok(bounds[..6].try_into().expect("six preparation bounds"));
        }
        let lease = state.fast_cycle_lease(self.plan.lease)?.ok_or_else(|| invalid("cycle lost phase lease"))?;
        lease.lease.phases.absolute(self.profile.cycle_start(self.plan.cycle_sequence).map_err(invalid)?).map_err(invalid)
    }
    fn ready_deadline(&self, state: &PalwChainStateV2) -> io::Result<u64> {
        if self.plan.version == 2 {
            return Ok(review::check_scope(state, self)?.bounds().map_err(invalid)?[6]);
        }
        self.profile.cycle_start(self.plan.cycle_sequence).map_err(invalid)
    }
    fn expiry_ms(&self, state: &PalwChainStateV2) -> io::Result<u64> {
        if self.plan.version == 2 {
            return Ok(state.fast_cycle_lease(self.plan.lease)?.ok_or_else(|| invalid("review lost original retention lease"))?.lease.coverage_until_ms);
        }
        self.profile.cycle_start(self.plan.cycle_sequence).map_err(invalid)?
            .checked_add(crate::palw_fast_final600::PAYLOAD_EXPIRE_MS).ok_or_else(|| invalid("cycle expiry overflow"))
    }
    pub fn ready(&self) -> Option<CycleReadyReceiptV1> {
        match self.outcome {
            Some(PreparationOutcomeV1::Ready(row)) => Some(row),
            _ => None,
        }
    }
    pub fn round_refs(&self, state: &PalwChainStateV2) -> io::Result<[ExecutionRoundRefV2; 2]> {
        let lease = state.fast_cycle_lease(self.plan.lease)?.ok_or_else(|| invalid("cycle lost its signed lease"))?;
        if self.plan.version == 2 {
            return review::check_scope(state, self)?.round_refs(&lease.lease, &self.profile).map_err(invalid);
        }
        if self.plan.listing_pair().is_some() {return self.plan.listing_refs(&lease.lease,&self.profile);}
        self.plan.round_refs(&lease.lease, &self.profile).map_err(invalid)
    }
}
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct AcceptedCyclePacketV1 {
    pub cycle: Hash64,
    pub purpose: u8,
    pub accepted: PhaseCutV1,
    pub payload: Vec<u8>,
}
#[derive(Clone)]
pub struct VerifiedCyclePacketV1 {
    expected_parent: Hash64,
    row: AcceptedCyclePacketV1,
    storage_key: Vec<u8>,
}
impl VerifiedCyclePacketV1 {
    pub fn receipt(&self) -> &AcceptedCyclePacketV1 {
        &self.row
    }
}

fn derive_plan(state: &PalwChainStateV2, lease: Hash64, sequence: u64) -> io::Result<(CyclePlanV1, FastFinalProfileV1)> {
    let duty = state.fast_cycle_lease(lease)?.ok_or_else(|| invalid("cycle queue lacks native lease"))?;
    if duty.lease.independent() {
        let plan = CyclePlanV1::independent(&duty.lease, sequence).map_err(invalid)?;
        plan.round_refs(&duty.lease, &duty.profile).map_err(invalid)?;
        return Ok((plan, duty.profile));
    }
    let queue = state.fast_cycle_queue(lease, sequence)?.ok_or_else(|| invalid("cycle lacks prior frozen job queue"))?;
    if queue.profile != duty.profile.id()
        || queue.inner_offer_ids.is_empty()
        || queue.inner_offer_ids.len() as u64 > duty.profile.max_jobs_per_cycle
    {
        return Err(invalid("cycle queue and accepted lease differ"));
    }
    let bytes = borsh::to_vec(&queue)?;
    let plan = CyclePlanV1 {
        version: 1,
        lease,
        cycle_sequence: sequence,
        source_anchor: queue.source_anchor,
        registration_set: queue.registration_set,
        exec_context: digest(b"MISAKA/PALW/FastFinal600/queued-EXEC/v1", &bytes),
        panel_context: digest(b"MISAKA/PALW/FastFinal600/queued-PANEL/v1", &bytes),
    };
    plan.round_refs(&duty.lease, &duty.profile).map_err(invalid)?;
    Ok((plan, duty.profile))
}

pub fn role_keys(state: &PalwChainStateV2, lease: Hash64) -> io::Result<[[u8; 2592]; 4]> {
    let row = state.fast_cycle_lease(lease)?.ok_or_else(|| invalid("cycle key scope lacks accepted lease"))?;
    let mut keys = [[0; 2592]; 4];
    for seat in 0..4 {
        let binding = state
            .tb1_common_duty_keys(row.lease.role_assignment, seat as u8)?
            .ok_or_else(|| invalid("cycle lost original ROLE operational key"))?;
        if (binding.operator, binding.bond) != row.seats[seat]
            || crate::palw_fast_final600::permit::owner_key_commitment(&binding.signing_key) != row.lease.operational_keys[seat]
        {
            return Err(invalid("cycle key differs from eight-signature native consent"));
        }
        keys[seat] = binding.signing_key;
    }
    Ok(keys)
}

impl PalwChainStateV2 {
    /// Available before private BGW starts: it derives from the actual native
    /// queue (legacy) or admitted independent preparation. No local round IDs.
    pub fn fast_vss_plan(&self, lease: Hash64, sequence: u64) -> io::Result<Option<(CyclePlanV1, [ExecutionRoundRefV2; 2])>> {
        if self.fast_cycle_queue(lease, sequence)?.is_none()
            && self.fast_vss_cycle(cycle_id(lease, sequence))?.is_none() {
            return Ok(None);
        }
        let (plan, profile) = derive_plan(self, lease, sequence)?;
        let duty = self.fast_cycle_lease(lease)?.ok_or_else(|| invalid("plan lost native lease"))?;
        let refs = plan.round_refs(&duty.lease, &profile).map_err(invalid)?;
        Ok(Some((plan, refs)))
    }
    pub fn fast_vss_cycle(&self, id: Hash64) -> io::Result<Option<CycleVssStateV1>> {
        let Some(raw) = self.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, key(CYCLE, id)))) else { return Ok(None) };
        let row: CycleVssStateV1 = borsh::from_slice(raw)?;
        if row.id() != id {
            return Err(invalid("cycle row changed its immutable scope"));
        }
        Ok(Some(row))
    }
    pub fn fast_vss_round(&self, round: Hash64) -> io::Result<Option<(CycleVssStateV1, u8)>> {
        find_round(self, round)
    }
    pub fn fast_vss_ready(&self, lease: Hash64, sequence: u64) -> io::Result<Option<CycleReadyReceiptV1>> {
        Ok(self.fast_vss_cycle(cycle_id(lease, sequence))?.and_then(|row| row.ready()))
    }
    pub fn fast_vss_active(&self) -> io::Result<Vec<CycleVssStateV1>> {
        self.active_group(ACTIVE,256)
    }
    /// Listing preparations share selected-history checks, never Job eligibility.
    pub fn fast_listing_active(&self) -> io::Result<Vec<CycleVssStateV1>> {
        self.active_group(LISTING_ACTIVE,MAX_MARKET_ROWS)
    }
    fn active_group(&self,prefix:&[u8],maximum:usize)->io::Result<Vec<CycleVssStateV1>>{
        let Some(route) = &self.kernel_route else { return Ok(Vec::new()) };
        let mut rows = Vec::new();
        for ((table, k), raw) in route.aux.range((TABLE, prefix.to_vec())..) {
            if *table != TABLE || !k.starts_with(prefix) {
                break;
            }
            if rows.len() >= maximum {
                return Err(invalid("active recurring preparation index exceeds finite bound"));
            }
            let id = Hash64::from_bytes(k[prefix.len()..].try_into().map_err(|_| invalid("invalid active cycle key"))?);
            let lease: Hash64 = borsh::from_slice(raw)?;
            let row = self.fast_vss_cycle(id)?.ok_or_else(|| invalid("active cycle has no receipt"))?;
            if row.plan.listing_pair().is_some() != (prefix==LISTING_ACTIVE) || row.plan.lease != lease || row.reclaimed_at.is_some() {
                return Err(invalid("active recurring preparation owner mismatch"));
            }
            rows.push(row);
        }
        Ok(rows)
    }
    pub fn fast_vss_packets(&self, round: Hash64, ready: bool) -> io::Result<Vec<AcceptedCyclePacketV1>> {
        let Some(route) = &self.kernel_route else { return Ok(Vec::new()) };
        let prefix = key(if ready { READY } else { PUBLIC }, round);
        let maximum = if ready { crypto::MAX_READY_RECORDS } else { crypto::MAX_PUBLIC_RECORDS };
        let mut rows = Vec::new();
        for ((table, k), raw) in route.aux.range((TABLE, prefix.clone())..) {
            if *table != TABLE || !k.starts_with(&prefix) {
                break;
            }
            if rows.len() == maximum {
                return Err(invalid("retained cycle packet budget exceeded"));
            }
            let row: AcceptedCyclePacketV1 = borsh::from_slice(raw)?;
            if packet_key(&row.payload)?.0 != *k {
                return Err(invalid("retained packet key differs from signed slot"));
            }
            rows.push(row);
        }
        Ok(rows)
    }
    pub fn fast_vss_dealer_ends(
        &self,
        round: Hash64,
    ) -> io::Result<Option<[Option<crate::palw_tb1::qualification::Tb1DealerEnd>; 4]>> {
        let Some((row, purpose)) = find_round(self, round)? else { return Ok(None) };
        if row.cuts[3].is_none() {
            return Ok(None);
        }
        ends(self, &row, purpose, false)
    }
}
fn packet_key(payload: &[u8]) -> io::Result<(Vec<u8>, Hash64, u8, u8)> {
    if payload.starts_with(crypto::PUBLIC_TAG) {
        let h = crypto::inspect_public(payload)?;
        Ok((
            [PUBLIC, h.round.as_byte_slice(), &[h.slot.phase, h.slot.dealer, h.slot.sender, h.slot.destination]].concat(),
            h.round,
            h.slot.sender,
            h.slot.phase,
        ))
    } else {
        let h = crypto::inspect_ready(payload)?;
        Ok(([READY, h.round.as_byte_slice(), &[h.dealer, h.holder]].concat(), h.round, h.holder, 3))
    }
}
fn find_round(state: &PalwChainStateV2, round: Hash64) -> io::Result<Option<(CycleVssStateV1, u8)>> {
    let Some(raw) = state.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, key(ROUND, round)))) else { return Ok(None) };
    let (id, purpose): (Hash64, u8) = borsh::from_slice(raw)?;
    let row = state.fast_vss_cycle(id)?.ok_or_else(|| invalid("round index lost its cycle"))?;
    if purpose > 1 || row.round_refs(state)?[purpose as usize].id() != round {
        return Err(invalid("cycle round index mismatch"));
    }
    Ok(Some((row, purpose)))
}
fn ends(
    state: &PalwChainStateV2,
    row: &CycleVssStateV1,
    purpose: u8,
    verify: bool,
) -> io::Result<Option<[Option<crate::palw_tb1::qualification::Tb1DealerEnd>; 4]>> {
    let Some(consistent) = row.cuts[3] else { return Ok(None) };
    let refs = row.round_refs(state)?;
    let round = refs[purpose as usize].id();
    let keys = role_keys(state, row.plan.lease)?;
    let cuts = std::array::from_fn(|i| row.cuts[i].map_or(Hash64::default(), |c| c.block));
    let packets = state.fast_vss_packets(round, false)?;
    let payloads: Vec<_> = packets.iter().map(|p| p.payload.as_slice()).collect();
    if verify {
        crypto::project_ends(&keys, round, cuts, consistent.blue_score, &payloads).map(Some)
    } else {
        crypto::project_ends_retained(&keys, round, cuts, consistent.blue_score, &payloads).map(Some)
    }
}

/// Admission checks the real parent, original signer lot and its UTXO. No
/// packet may consume a role key merely because a local cycle was scheduled.
pub fn verify_packet(
    params: &Params,
    native: &dyn ConsensusApi,
    state: &PalwChainStateV2,
    point: PalwBlockContextV2,
    payload: &[u8],
    mut unspent: impl FnMut(&TransactionOutpoint) -> Option<u64>,
) -> io::Result<VerifiedCyclePacketV1> {
    let (storage_key, round, sender, phase) = packet_key(payload)?;
    let parent = state.last_point().ok_or_else(|| invalid("cycle packet lacks native parent"))?;
    let (mut row, purpose) =
        find_round(state, round)?.ok_or_else(|| invalid("cycle packet round is not initialized by native queue"))?;
    let active = params.palw_fast_final600_at(point.daa_score).ok_or_else(|| invalid("inactive recurring VSS profile"))?;
    if (row.plan.listing_pair().is_some() && !params.t13_market_1_at(point.daa_score)) || active != row.profile || row.outcome.is_some() || row.reclaimed_at.is_some() {
        return Err(invalid("cycle VSS is not open"));
    }
    let clock = super::fast_jobs::inclusion_clock(params, native, state, &row.profile)?;
    transition::project_cuts(state, &mut row, point, clock)?;
    let lease = state.fast_cycle_lease(row.plan.lease)?.ok_or_else(|| invalid("cycle packet lost its native lease"))?;
    let limits = row.phase_bounds(state)?;
    let left = limits[phase as usize + 1];
    let right = limits[phase as usize + 2];
    if !(left < clock.0 && clock.0 <= right)
        || point.daa_score >= lease.lease.original_service_until_exclusive_daa
        || !state.fast_cycle_service_backed(row.plan.lease, sender as usize, clock, &mut unspent)?
        || state.kernel_route.as_ref().is_some_and(|r| r.aux.contains_key(&(TABLE, storage_key.clone())))
    {
        return Err(invalid("cycle packet is outside its signed phase, reuses a slot or lacks real collateral"));
    }
    let keys = role_keys(state, row.plan.lease)?;
    if phase < 3 {
        let header = crypto::verify_public_signature(&keys, payload)?;
        let expected = row.cuts[phase as usize].ok_or_else(|| invalid("public phase lacks exact preceding native cut"))?;
        if header.preceding_cut != expected.block {
            return Err(invalid("cycle public packet changes preceding cut"));
        }
        let mut packets = state.fast_vss_packets(round, false)?;
        packets.push(AcceptedCyclePacketV1 {
            cycle: row.id(),
            purpose,
            accepted: PhaseCutV1::at(point, clock),
            payload: payload.to_vec(),
        });
        packets.sort_by_key(|p| crypto::inspect_public(&p.payload).expect("already parsed native packet").slot);
        let payloads: Vec<_> = packets.iter().map(|p| p.payload.as_slice()).collect();
        let cuts = std::array::from_fn(|i| row.cuts[i].map_or(Hash64::default(), |p| p.block));
        crypto::project_ends_retained(&keys, round, cuts, row.cuts[3].map_or(point.blue_score, |p| p.blue_score), &payloads)?;
    } else {
        let ends = ends(state, &row, purpose, false)?.ok_or_else(|| invalid("Ready precedes complete public VSS cut"))?;
        crypto::verify_ready(&keys, payload, round, &ends, point.blue_score)?;
    }
    Ok(VerifiedCyclePacketV1 {
        expected_parent: parent.block,
        row: AcceptedCyclePacketV1 { cycle: row.id(), purpose, accepted: PhaseCutV1::at(point, clock), payload: payload.to_vec() },
        storage_key,
    })
}

crate::palw_native_resource_v1::native_struct!(PhaseCutV1;block,blue_score,daa_score,clock_ms);
crate::palw_native_resource_v1::native_struct!(CycleReadyReceiptV1;lease,cycle_sequence,accepted,rounds);
crate::palw_native_resource_v1::native_struct!(CycleVssStateV1;plan,profile,initialized,cuts,outcome,reclaimed_at);
crate::palw_native_resource_v1::native_struct!(AcceptedCyclePacketV1;cycle,purpose,accepted,payload);
crate::palw_native_resource_v1::native_struct!(VerifiedCyclePacketV1;expected_parent,row,storage_key);
impl crate::palw_native_resource_v1::NativeHeapV1 for PreparationOutcomeV1 {
    fn native_heap_v1(&self, _: &str) -> crate::palw_native_resource_v1::NativeCoverageV1 {
        crate::palw_native_resource_v1::NativeCoverageV1::zero()
    }
}
crate::palw_native_resource_v1::wire::wire_struct!(PhaseCutV1;Hash64,u64,u64,u64);
crate::palw_native_resource_v1::wire::wire_struct!(CycleReadyReceiptV1;Hash64,u64,PhaseCutV1,[QualifiedRoundV1;2]);
crate::palw_native_resource_v1::wire::wire_struct!(CycleVssStateV1;CyclePlanV1,FastFinalProfileV1,PhaseCutV1,
    [Option<PhaseCutV1>;5],Option<PreparationOutcomeV1>,Option<PhaseCutV1>);
crate::palw_native_resource_v1::wire::wire_struct!(AcceptedCyclePacketV1;Hash64,u8,PhaseCutV1,Vec<u8>);
impl NativeWireScanV1 for PreparationOutcomeV1 {
    fn scan_native_wire_v1<R: io::Read>(frame: &mut NativeWireReaderV1<R>) -> io::Result<NativeWireShapeV1> {
        frame.step()?;
        let tag = frame.byte()?;
        let row = match tag {
            0 => CycleReadyReceiptV1::scan_native_wire_v1(frame)?,
            1 => PhaseCutV1::scan_native_wire_v1(frame)?,
            _ => return Err(invalid("invalid recurring VSS outcome tag")),
        };
        Ok(row)
    }
}

#[cfg(test)]
mod independent_tests;
