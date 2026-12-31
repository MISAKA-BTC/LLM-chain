//! Fixed retained publication openings. Only the native verifier constructs
//! VerifiedGc2DealerStageV1. None of these rows deserialize into that capability.
use super::{Gc2DealerContext, invalid, pending};
use crate::{
    Hash64,
    palw_gc2::draw::SeedMaterial,
    palw_native_resource_v1::reserve_native_pending_requests_v1,
    palw_state_v2::{PalwBlockContextV2, PalwChainStateV2, PalwStateV2Error, TransitionBuilder, qf1_terminal_court::TABLE},
    palw_tb1::publication::gc2::{GateCHistory, VerifiedGateCRelease},
};
use borsh::{BorshDeserialize, BorshSerialize};
use sha3::{Digest, Sha3_512};
use std::io;

pub(super) const EVENT_PREFIX: &[u8] = b"gc2/dealer-publication-event/v1/";
pub(super) const BLOCK_PREFIX: &[u8] = b"gc2/dealer-publication-block/v1/";
pub(super) const MILESTONE_PREFIX: &[u8] = b"gc2/dealer-publication-milestone/v1/";
pub(super) const PREPARATION: u8 = 4;
pub(super) const CLOSE: u8 = 5;
pub(super) const CONSENT: u8 = 6;
pub(super) const BATCH: u8 = 7;
pub(super) const CERTIFICATE: u8 = 8;

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub(super) struct PublicationRecord {
    pub version: u16,
    pub profile: Hash64,
    pub slot: Hash64,
    pub reservation: Hash64,
    pub event: Hash64,
    pub point: PalwBlockContextV2,
    pub parent: Hash64,
    pub transaction: Hash64,
    pub marker: Hash64,
    pub stage: u8,
    pub kind: u8,
    pub preparation: Hash64,
    pub claim: Hash64,
    pub close: Hash64,
    pub consent: Hash64,
    pub batch: Hash64,
    pub selection: Hash64,
    pub round: Hash64,
    pub qualification: Hash64,
    pub first_share_position: u64,
    pub seed: [u8; 32],
}
impl PublicationRecord {
    pub const WIRE_BYTES: usize = 1092;
    pub fn validate(&self) -> io::Result<()> {
        let stage = match self.kind {
            0..=3 => self.kind,
            4..=6 => 4,
            7 => 5,
            8 => 6,
            _ => return Err(invalid("unknown GC2 publication kind")),
        };
        if self.version != 1
            || self.stage != stage
            || self.point.block == self.parent
            || [
                self.profile,
                self.slot,
                self.reservation,
                self.event,
                self.point.block,
                self.parent,
                self.transaction,
                self.marker,
                self.round,
            ]
            .contains(&Hash64::default())
        {
            return Err(invalid("invalid fixed GC2 publication opening"));
        }
        if self.kind >= PREPARATION && self.qualification == Hash64::default() {
            return Err(invalid("GC2 publication has no prepared qualification"));
        }
        if self.kind >= CLOSE && [self.preparation, self.claim, self.selection].contains(&Hash64::default()) {
            return Err(invalid("GC2 publication has no frozen Original"));
        }
        if self.kind >= CONSENT && self.close == Hash64::default()
            || self.kind >= BATCH && self.consent == Hash64::default()
            || self.kind == CERTIFICATE && (self.batch == Hash64::default() || self.first_share_position == 0)
        {
            return Err(invalid("GC2 publication is missing its original predecessor"));
        }
        Ok(())
    }
}

/// A process-local proof of one literal candidate and one stage. Its private
/// fields can be constructed only by the native publication owner.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VerifiedGc2DealerStageV1 {
    pub(super) row: PublicationRecord,
}
impl VerifiedGc2DealerStageV1 {
    pub fn parent(&self) -> Hash64 {
        self.row.parent
    }
    pub fn point(&self) -> PalwBlockContextV2 {
        self.row.point
    }
    pub fn reservation(&self) -> Hash64 {
        self.row.reservation
    }
    pub fn stage(&self) -> usize {
        self.row.stage as usize
    }
    pub fn transaction_id(&self) -> Hash64 {
        self.row.transaction
    }
    pub fn event_id(&self) -> Hash64 {
        self.row.event
    }
    pub fn slot(&self) -> Hash64 {
        self.row.slot
    }
    pub fn marker(&self) -> [u8; 64] {
        self.row.marker.as_bytes()
    }
}
/// Process-local proof that ordinary acceptance selected this exact original
/// publication transaction. The accepting point may be later than its source.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VerifiedGc2DealerStageAcceptanceV1 {
    pub(super) parent: Hash64,
    pub(super) point: PalwBlockContextV2,
    pub(super) publication: VerifiedGc2DealerStageV1,
}
impl VerifiedGc2DealerStageAcceptanceV1 {
    pub fn parent(&self) -> Hash64 {
        self.parent
    }
    pub fn point(&self) -> PalwBlockContextV2 {
        self.point
    }
    pub fn publication(&self) -> &VerifiedGc2DealerStageV1 {
        &self.publication
    }
}

/// Read-only historical opening; native history must reauthenticate it before
/// producing a VerifiedGateCRelease or a GateCAssignment.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RetainedGateCReleaseOpening {
    pub(super) row: PublicationRecord,
}
impl RetainedGateCReleaseOpening {
    pub fn profile(&self) -> Hash64 {
        self.row.profile
    }
    pub fn slot(&self) -> Hash64 {
        self.row.slot
    }
    pub fn point(&self) -> PalwBlockContextV2 {
        self.row.point
    }
    pub fn parent(&self) -> Hash64 {
        self.row.parent
    }
    pub fn transaction_id(&self) -> Hash64 {
        self.row.transaction
    }
    pub fn close(&self) -> Hash64 {
        self.row.close
    }
    pub fn consent(&self) -> Hash64 {
        self.row.consent
    }
    pub fn batch(&self) -> Hash64 {
        self.row.batch
    }
    pub fn preparation(&self) -> Hash64 {
        self.row.preparation
    }
    pub fn claim(&self) -> Hash64 {
        self.row.claim
    }
    pub fn check_release(&self, release: &VerifiedGateCRelease) -> io::Result<()> {
        if release.certificate() != self.row.point.block
            || release.frozen_selection() != self.row.selection
            || release.source() != (SeedMaterial { session: self.row.round, material: self.row.qualification })
            || release.first_share_position() != self.row.first_share_position
            || release.seed() != self.row.seed
        {
            return Err(invalid("GC2 retained certificate changes native reconstruction"));
        }
        Ok(())
    }
}
pub fn paid_vss_action(
    state: &PalwChainStateV2,
    accepting: Hash64,
    source: Hash64,
    tx: Hash64,
    slot: Hash64,
    reservation: Hash64,
    phase: u8,
) -> io::Result<bool> {
    if phase > 3 {
        return Err(invalid("invalid paid GC2 VSS phase"));
    }
    let Some(payment) = state.gc2_dealer_stage_payment(tx)? else { return Ok(false) };
    if payment.slot() != slot || payment.reservation() != reservation {
        return Ok(false);
    }
    if payment.accepted_at().block != accepting || payment.source_block() != source || payment.stage() != usize::from(phase) {
        return Ok(false);
    }
    let event = read_event(state, payment.event_id())?.ok_or_else(|| invalid("GC2 paid VSS action lost its original source"))?;
    if event.kind != phase || event.transaction != tx || event.point.block != source {
        return Err(invalid("GC2 paid VSS action changes its original event"));
    }
    check_paid(state, &event)
}
pub(super) fn check_paid(state: &PalwChainStateV2, row: &PublicationRecord) -> io::Result<bool> {
    let Some(payment) = state.gc2_dealer_stage_payment(row.transaction)? else {
        return Ok(false);
    };
    if payment.event_id() != row.event
        || payment.slot() != row.slot
        || payment.reservation() != row.reservation
        || payment.source_block() != row.point.block
        || payment.transaction_id() != row.transaction
        || payment.stage() != usize::from(row.stage)
    {
        return Err(invalid("GC2 payment does not cover this exact source and stage"));
    }
    if let Some(cuts) = state.gc2_event_stage_state(row.reservation)? {
        let route = state.kernel_route().ok_or_else(|| invalid("missing paid event reservation"))?;
        let stage = super::super::gc2_dealer_lifecycle::conditional::read(route, row.reservation)?
            .and_then(|b| b.stage(usize::from(row.stage)))
            .ok_or_else(|| invalid("missing signed event end"))?;
        if payment.accepted_at().daa_score > stage.deadline || row.kind == CERTIFICATE && cuts.closed[6] != Some(payment.accepted_at())
        {
            return Ok(false);
        }
    }
    Ok(true)
}
pub(super) fn key(prefix: &[u8], id: Hash64) -> Vec<u8> {
    [prefix, id.as_byte_slice()].concat()
}
fn milestone_key(slot: Hash64, kind: u8) -> Vec<u8> {
    [MILESTONE_PREFIX, slot.as_byte_slice(), &[kind]].concat()
}
fn fixed_hash(raw: &[u8]) -> io::Result<Hash64> {
    Ok(Hash64::from_bytes(raw.try_into().map_err(|_| invalid("invalid fixed GC2 publication index"))?))
}
pub(super) fn read_event(state: &PalwChainStateV2, event: Hash64) -> io::Result<Option<PublicationRecord>> {
    let Some(route) = state.kernel_route.as_ref() else { return Ok(None) };
    let Some(raw) = route.aux.get(&(TABLE, key(EVENT_PREFIX, event))) else { return Ok(None) };
    if raw.len() != PublicationRecord::WIRE_BYTES {
        return Err(invalid("GC2 publication record width differs"));
    }
    let row: PublicationRecord = borsh::from_slice(raw)?;
    row.validate()?;
    if row.event != event {
        return Err(invalid("GC2 publication event identity differs"));
    }
    Ok(Some(row))
}
pub(super) fn milestone(state: &PalwChainStateV2, slot: Hash64, kind: u8) -> io::Result<Option<PublicationRecord>> {
    let Some(route) = state.kernel_route.as_ref() else { return Ok(None) };
    let Some(raw) = route.aux.get(&(TABLE, milestone_key(slot, kind))) else { return Ok(None) };
    let event = fixed_hash(raw)?;
    let row = read_event(state, event)?.ok_or_else(|| invalid("GC2 publication milestone has no original event"))?;
    if row.slot != slot || row.kind != kind {
        return Err(invalid("GC2 publication milestone changes its original slot"));
    }
    Ok(Some(row))
}
pub(super) fn event_key(context: &Gc2DealerContext, kind: u8, identity: &[u8]) -> io::Result<Hash64> {
    Ok(event_identity(context.profile().id(), context.grant().round.round_ref()?, kind, identity))
}
fn event_identity(profile: Hash64, round: Hash64, kind: u8, identity: &[u8]) -> Hash64 {
    Hash64::from_bytes(
        Sha3_512::new()
            .chain_update(b"MISAKA/PALW/GC2/TB1/publication-event/v1")
            .chain_update(profile.as_byte_slice())
            .chain_update(round.as_byte_slice())
            .chain_update([kind])
            .chain_update((identity.len() as u64).to_le_bytes())
            .chain_update(identity)
            .finalize()
            .into(),
    )
}
pub(in crate::palw_state_v2) fn conditional_paid_ready_quorum(
    r: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    id: Hash64,
) -> io::Result<bool> {
    let p = super::super::gc2_dealer_lifecycle::plan2::read_pending(r, id)?
        .ok_or_else(|| invalid("missing conditional qualification contract"))?;
    let a = super::super::gc2_dealer_lifecycle::plan2::opening(r, &p)?.ok_or_else(|| invalid("missing conditional authorization"))?;
    let round = p.grant.round.round_ref()?;
    let mut dealers = 0u8;
    for dealer in 0..4 {
        let mut votes = 0u8;
        for seat in 0..4 {
            let action = crate::palw_tb1::vss_public::gc2::public_action_identity(round.as_bytes(), 3, dealer, seat, 0);
            let event = event_identity(a.protocol_profile, round, 3, action.as_byte_slice());
            let Some(raw) = r.aux.get(&(TABLE, key(EVENT_PREFIX, event))) else { continue };
            let row: PublicationRecord = borsh::from_slice(raw)?;
            if row.event != event || row.reservation != id || row.stage != 3 || row.round != round {
                return Err(invalid("conditional Ready event changed"));
            }
            let Some(raw) = r.aux.get(&(TABLE, key(super::payment::PAID, row.transaction))) else { continue };
            let paid: super::payment::Gc2StagePayment = borsh::from_slice(raw)?;
            if paid.event_id() != event || paid.reservation() != id || paid.source_block() != row.point.block {
                return Err(invalid("conditional Ready payment changed"));
            }
            votes += 1;
        }
        if votes >= 3 {
            dealers += 1;
        }
    }
    Ok(dealers >= 3)
}
impl PalwChainStateV2 {
    pub fn gc2_retained_gate_c_release(&self, certificate: Hash64) -> io::Result<Option<RetainedGateCReleaseOpening>> {
        let lease = reserve_native_pending_requests_v1(8192).map_err(|why| pending(why.to_string()))?;
        let Some(route) = self.kernel_route() else { return Ok(None) };
        let Some(raw) = route.aux.get(&(TABLE, key(BLOCK_PREFIX, certificate))) else { return Ok(None) };
        let event = fixed_hash(raw)?;
        let row = read_event(self, event)?.ok_or_else(|| invalid("GC2 certificate index has no original event"))?;
        if row.point.block != certificate || row.kind != CERTIFICATE || !check_paid(self, &row)? {
            return Ok(None);
        }
        if let Some(lease) = &lease {
            lease.materialized_v1();
        }
        Ok(Some(RetainedGateCReleaseOpening { row }))
    }
}

pub(in crate::palw_state_v2) fn fold(
    builder: &mut TransitionBuilder<'_>,
    parent: &PalwChainStateV2,
    point: &PalwBlockContextV2,
    event: &VerifiedGc2DealerStageV1,
) -> Result<(), PalwStateV2Error> {
    let bad = || PalwStateV2Error::DeltaMismatch("GC2 publication proof differs from its own native transition");
    let row = &event.row;
    row.validate().map_err(|_| bad())?;
    if row.point != *point
        || parent.last_point().is_none_or(|p| p.block != row.parent)
        || read_event(&builder.state, row.event).map_err(|_| bad())?.is_some()
    {
        return Err(bad());
    }
    if row.kind >= PREPARATION && milestone(&builder.state, row.slot, row.kind).map_err(|_| bad())?.is_some() {
        return Err(bad());
    }
    let route = builder.state.kernel_route.as_ref().ok_or_else(bad)?;
    if route.aux.contains_key(&(TABLE, key(BLOCK_PREFIX, point.block))) {
        return Err(bad());
    }
    builder.write_kernel_row_encoded_v1(TABLE, &key(EVENT_PREFIX, row.event), Some(row))?;
    builder.write_kernel_row_encoded_v1(TABLE, &key(BLOCK_PREFIX, point.block), Some(&row.event))?;
    if row.kind >= PREPARATION {
        builder.write_kernel_row_encoded_v1(TABLE, &milestone_key(row.slot, row.kind), Some(&row.event))?;
    }
    Ok(())
}

crate::palw_native_resource_v1::native_struct!(PublicationRecord;version,profile,slot,reservation,event,point,parent,transaction,
    marker,stage,kind,preparation,claim,close,consent,batch,selection,round,qualification,first_share_position,seed);
crate::palw_native_resource_v1::wire::wire_struct!(PublicationRecord;u16,Hash64,Hash64,Hash64,Hash64,PalwBlockContextV2,
    Hash64,Hash64,Hash64,u8,u8,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,u64,[u8;32]);
crate::palw_native_resource_v1::native_struct!(VerifiedGc2DealerStageV1;row);
crate::palw_native_resource_v1::native_struct!(RetainedGateCReleaseOpening;row);

crate::palw_native_resource_v1::native_struct!(VerifiedGc2DealerStageAcceptanceV1;parent,point,publication);

/// Native archive namespace/tag, protocol profile, original CERT and its first
/// accepting block. Exactly one retrieval hint is needed per original paid slot.
pub const PAID_CERT_LOCATOR_BYTES: u64 = 2 + 3 * 64;

/// Exact persistent keys and values in the native Court table. Private VSS/Ready
/// have at most the booked units. The five later milestones are each single-use.
pub fn publication_retained_bytes(units: [u16; 7]) -> io::Result<u64> {
    if units[4] < 3 || units[5] == 0 || units[6] == 0 {
        return Err(invalid("GC2 plan omits a paid publication milestone"));
    }
    let public_units = units[..4].iter().map(|n| u64::from(*n)).sum::<u64>();
    let pair = (1 + EVENT_PREFIX.len() + 64 + PublicationRecord::WIRE_BYTES + 1 + BLOCK_PREFIX.len() + 64 + 64) as u64;
    let milestone = (1 + MILESTONE_PREFIX.len() + 64 + 1 + 64) as u64;
    (public_units + 5)
        .checked_mul(pair)
        .and_then(|n| n.checked_add(milestone * 5))
        .and_then(|n| n.checked_add(PAID_CERT_LOCATOR_BYTES))
        .ok_or_else(|| invalid("GC2 publication retention overflows"))
}

pub(in crate::palw_state_v2) fn scan<R: io::Read>(
    key: &[u8],
    frame: &mut crate::palw_native_resource_v1::NativeWireReaderV1<R>,
) -> Option<io::Result<crate::palw_native_resource_v1::NativeWireShapeV1>> {
    use crate::palw_native_resource_v1::NativeWireScanV1;
    for (prefix, len) in [(EVENT_PREFIX, 64), (BLOCK_PREFIX, 64), (MILESTONE_PREFIX, 65)] {
        if let Some(suffix) = key.strip_prefix(prefix) {
            if suffix.len() != len {
                return Some(Err(invalid("invalid GC2 publication key extent")));
            }
            return Some(if prefix == EVENT_PREFIX {
                PublicationRecord::scan_native_wire_v1(frame)
            } else {
                Hash64::scan_native_wire_v1(frame)
            });
        }
    }
    None
}

pub(in crate::palw_state_v2) fn check_calendar_source(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    reservation: Hash64,
    stage: usize,
    block: Hash64,
) -> io::Result<PalwBlockContextV2> {
    let id: Hash64 = route.aux_row(TABLE, &key(BLOCK_PREFIX, block)).ok_or_else(|| invalid("selected slot lost its GC2 block"))?;
    let event: PublicationRecord =
        route.aux_row(TABLE, &key(EVENT_PREFIX, id)).ok_or_else(|| invalid("selected slot lost its GC2 event"))?;
    event.validate()?;
    if event.point.block != block || event.event != id || event.reservation != reservation || usize::from(event.stage) != stage {
        return Err(invalid("selected GC2 slot consumption has a different source"));
    }
    Ok(event.point)
}

pub(in crate::palw_state_v2) fn validate_snapshot(route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1) -> io::Result<()> {
    use crate::palw_state_v2::gc2_dealer_lifecycle::selected_slots;
    let mut selected_sources = 0usize;
    let load = |event| -> io::Result<PublicationRecord> {
        let raw = route.aux.get(&(TABLE, key(EVENT_PREFIX, event))).ok_or_else(|| invalid("GC2 publication event is missing"))?;
        if raw.len() != PublicationRecord::WIRE_BYTES {
            return Err(invalid("invalid GC2 publication row extent"));
        }
        let row: PublicationRecord = borsh::from_slice(raw)?;
        row.validate()?;
        if row.event != event {
            return Err(invalid("GC2 publication event/key mismatch"));
        }
        Ok(row)
    };
    for prefix in [EVENT_PREFIX, BLOCK_PREFIX, MILESTONE_PREFIX] {
        for ((_, k), raw) in
            route.aux.range((TABLE, prefix.to_vec())..).take_while(|((table, k), _)| *table == TABLE && k.starts_with(prefix))
        {
            let row = if prefix == EVENT_PREFIX { load(fixed_hash(&k[prefix.len()..])?)? } else { load(fixed_hash(raw)?)? };
            if prefix == EVENT_PREFIX && route.aux.contains_key(&(TABLE, key(selected_slots::PREFIX, row.reservation))) {
                selected_sources += 1;
            }
            if (prefix == BLOCK_PREFIX && k != &key(BLOCK_PREFIX, row.point.block))
                || (prefix == MILESTONE_PREFIX && (row.kind < PREPARATION || k != &milestone_key(row.slot, row.kind)))
                || route.aux.get(&(TABLE, key(BLOCK_PREFIX, row.point.block))).map(Vec::as_slice) != Some(row.event.as_byte_slice())
                || (row.kind >= PREPARATION
                    && route.aux.get(&(TABLE, milestone_key(row.slot, row.kind))).map(Vec::as_slice)
                        != Some(row.event.as_byte_slice()))
            {
                return Err(invalid("GC2 publication lost or changed a native cross-index"));
            }
        }
    }
    if selected_sources != selected_slots::source_count(route) {
        return Err(invalid("GC2 publication and selected slot consumption counts differ"));
    }
    Ok(())
}
