//! Selected-prefix effects for the common carrier profile. Branch-local records
//! use the kernel row journal, the same delta and restore path as the paid award.
mod native_heap;
pub mod history;
pub mod control;
pub mod tx_budget;
pub mod throughput;
pub(crate) mod restore;

use super::*;
use super::qf1_terminal_court::TABLE;
use crate::palw_unified_carrier_and_eligibility_v1::{
    GlobalPermitBookV1, UAI1_CARRIER_SLOT_MS_V1, UnifiedCarrierKindV1, UnifiedCarrierV1,
    schedule::{ExecPurpose, PublicationTiming, ScheduleAuthority, ScheduleFreeze, SchedulePolicy, ScheduleSeed, ScheduledSpend},
};

pub(super) const CURSOR: &[u8] = b"EXEC/common-slot/v1";
pub(super) const HELD: &[u8] = b"EXEC/held/v1/";
pub(super) const USED: &[u8] = b"EXEC/spent/v1/";
pub(super) const VOID: &[u8] = b"EXEC/void/v1/";
pub(super) const ROUND_FREEZE: &[u8] = b"EXEC/round-freeze/v1/";
pub(super) const INVENTORY: &[u8] = b"EXEC/frozen-inventory/v1/";
pub(super) const LOCK: &[u8] = b"EXEC/freeze-use/v1/";

#[derive(Clone, Debug, PartialEq, Eq, borsh::BorshDeserialize, borsh::BorshSerialize)]
pub struct CreditHold {
    pub freeze: ScheduleFreeze,
    pub freeze_block: Hash64,
    pub purpose: ExecPurpose,
}

#[derive(Clone, Debug, PartialEq, Eq, borsh::BorshDeserialize, borsh::BorshSerialize)]
pub struct ConsumedCredit {
    pub accepting: Hash64,
    pub carrier: Hash64,
    pub certificate_block: Hash64,
    pub certificate_id: Hash64,
    pub reservation: CreditHold,
    pub spend: ScheduledSpend,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReservationChange {
    Freeze { work: Hash64, hold: CreditHold },
    /// Authenticated opening of the reservation in this carrier. Native admission
    /// checks these slots against the protected Court/control calendar and other
    /// live reservations on the same prefix before returning the effects.
    EligibleSlots { generation: u64, round: u64, reservation: Hash64, slots: Vec<u64> },
    Release { work: Hash64, hold: CreditHold },
    Cancel { work: Hash64, hold: CreditHold },
    CancelIssued { work: Hash64 },
}

#[derive(Clone, Copy)]
enum RoundPublication {
    Legacy,
    CreditSetOnly,
    Pending,
    Published([u8; 32], Hash64),
    InventoryPending(Hash64),
    InventoryPublished([u8; 32], Hash64, Hash64, Hash64, Hash64),
}

#[derive(Clone, Debug, PartialEq, Eq, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub struct FrozenInventory {
    pub credits: std::collections::BTreeMap<Hash64, ExecPurpose>,
    pub eligible_slots: Vec<u64>,
}

/// Per-round standing rows at peak occupancy, including the permanent
/// reservation lock and the largest (consumed) per-credit disposition.
pub(crate) fn round_inventory_stock(credits: u32) -> u64 {
    let freeze = 6 * 64 + 32 + 5 * 8;
    let hold = freeze + 64 + 1;
    let spend = 64 + 68 + 8 + 64 + 64 + 8 + 2 + 32 + 1;
    let lock = 1 + LOCK.len() as u64 + 2 * 64 + 64 + 2 * 8 + 1;
    let consumed = 1 + USED.len() as u64 + 64 + 4 * 64 + hold + spend;
    let inventory = 1 + INVENTORY.len() as u64 + 16 + 8;
    let seal = 1 + ROUND_FREEZE.len() as u64 + 16 + 64 + freeze + 1 + 32 + 4 * 64;
    inventory + seal + u64::from(credits) * (65 + lock + consumed)
}

fn inventory_key(generation: u64, round: u64) -> Vec<u8> {
    [INVENTORY, &generation.to_be_bytes(), &round.to_be_bytes()].concat()
}

type FreezeLock = (Hash64, u64, u64, ExecPurpose);

#[cfg(test)]
pub(crate) fn credit_set_root(members: &std::collections::BTreeMap<Hash64, ExecPurpose>) -> Hash64 {
    credit_set_for(Hash64::default(), members)
}

pub(crate) fn credit_set_for(policy: Hash64, members: &std::collections::BTreeMap<Hash64, ExecPurpose>) -> Hash64 {
    use sha3::{Digest, Sha3_512};
    let mut digest = Sha3_512::new();
    if crate::palw_unified_carrier_and_eligibility_v1::schedule::allocation::tx_policy(policy).is_some() {
        digest.update(b"MISAKA/PALW/SCHEDULE/credit-set/v2");
        digest.update(policy.as_byte_slice());
    } else {
        digest.update(b"MISAKA/PALW/SCHEDULE/credit-set/v1");
    }
    digest.update((members.len() as u64).to_le_bytes());
    for (work, purpose) in members {
        digest.update(work.as_byte_slice());
        digest.update([match purpose { ExecPurpose::Transactions => 0, ExecPurpose::Slice => 1 }]);
    }
    Hash64::from_bytes(digest.finalize().into())
}

fn within_change_limit(changes: &[ReservationChange], policy: &SchedulePolicy) -> bool {
    // One slot opening belongs to a nonempty set of credit reservations.
    // Opening their calendar does not consume an extra credit-change allowance.
    let limit = u64::from(policy.max_reservation_changes);
    changes.len() as u64 <= 2 * limit
        && changes.iter().filter(|change| !matches!(change, ReservationChange::EligibleSlots { .. })).count() as u64 <= limit
}

/// Reconstruct each round's frozen credit set from the actual reservation effects.
fn verify_freeze_sets(changes: &[ReservationChange]) -> Result<(), PalwStateV2Error> {
    use std::collections::BTreeMap;
    let mut rounds = BTreeMap::new();
    let mut frozen_work = BTreeSet::new();
    for change in changes {
        let ReservationChange::Freeze { work, hold } = change else { continue };
        let freeze = &hold.freeze;
        let (expected, members) = rounds.entry((freeze.generation, freeze.round))
            .or_insert_with(|| (freeze, BTreeMap::new()));
        if *expected != freeze || !frozen_work.insert(*work) {
            return Err(PalwStateV2Error::DeltaMismatch("inconsistent SCHEDULE freeze or duplicate credit"));
        }
        members.insert(*work, hold.purpose);
    }
    // A work item in the signed set must still be reserved at the end of
    // this carrier. Also exclude releasing an older hold and refreezing it
    // within the same carrier, independently of the order of its effects.
    if changes.iter().any(|change| match change {
        ReservationChange::Release { work, .. } | ReservationChange::Cancel { work, .. }
        | ReservationChange::CancelIssued { work } => frozen_work.contains(work),
        ReservationChange::Freeze { .. } | ReservationChange::EligibleSlots { .. } => false,
    }) {
        return Err(PalwStateV2Error::DeltaMismatch("SCHEDULE freeze and release or cancellation of the same credit"));
    }
    for (_, (freeze, members)) in rounds {
        if credit_set_for(freeze.allocation_policy, &members) != freeze.credit_set {
            return Err(PalwStateV2Error::DeltaMismatch("SCHEDULE credit set differs from frozen reservations"));
        }
    }
    Ok(())
}

/// Match the slot opening to the same freeze effects, independent of transaction order.
fn frozen_inventories(changes: &[ReservationChange], max_slots: u64)
    -> Result<std::collections::BTreeMap<(u64, u64), FrozenInventory>, PalwStateV2Error> {
    use crate::palw_unified_carrier_and_eligibility_v1::schedule::allocation::EligibleSlots;
    use std::collections::BTreeMap;
    let bad = PalwStateV2Error::DeltaMismatch;
    let mut sets = BTreeMap::new();
    let mut calendars = BTreeMap::new();
    for change in changes {
        match change {
            ReservationChange::Freeze { work, hold } => {
                let freeze = &hold.freeze;
                let (_, members) = sets.entry((freeze.generation, freeze.round)).or_insert_with(|| (freeze, BTreeMap::new()));
                members.insert(*work, hold.purpose);
            }
            ReservationChange::EligibleSlots { generation, round, reservation, slots } => {
                if calendars.insert((*generation, *round), (reservation, slots)).is_some() {
                    return Err(bad("duplicate SCHEDULE reservation calendar"));
                }
            }
            _ => (),
        }
    }
    let mut inventories = BTreeMap::new();
    let mut used_slots = BTreeSet::new();
    for (coords, (freeze, credits)) in sets {
        let (id, slots) = calendars.remove(&coords).ok_or(bad("missing SCHEDULE reservation calendar"))?;
        if *id != freeze.reservation || credits.len() > slots.len()
            || EligibleSlots::new(slots, freeze.first_slot..freeze.end_slot_exclusive, max_slots).is_none()
            || slots.iter().any(|slot| !used_slots.insert(*slot)) {
            return Err(bad("invalid or overlapping SCHEDULE reservation calendar"));
        }
        inventories.insert(coords, FrozenInventory { credits, eligible_slots: slots.clone() });
    }
    if !calendars.is_empty() {
        return Err(bad("SCHEDULE calendar without a credit freeze"));
    }
    Ok(inventories)
}

/// The accepting carrier occupies its own slot after all merged carriers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InclusionWindow {
    pub accepting_slot: u64,
    pub rate_clock_ms: u64,
}

/// Post-transition cursor at the physical carrier that closed the slot. The
/// prefix retained only the slot in the original layout. A legacy cursor
/// cannot authenticate a certificate's publication time.
#[derive(Clone, Copy, borsh::BorshDeserialize, borsh::BorshSerialize)]
pub(super) struct CarrierClockRow {
    version: u8,
    block: Hash64,
    slot: u64,
    clock_ms: u64,
    control: bool,
}

pub(super) fn decode_carrier_cursor(bytes: &[u8]) -> std::io::Result<(u64, Option<CarrierClockRow>)> {
    read_carrier_cursor(&mut &bytes[..], bytes.len() as u64)
}

// Both forms have fixed Borsh lengths. Use the same decoder in the row preflight
// and the selected-state reader, including the version, slot and boolean checks.
pub(super) fn read_carrier_cursor<R: std::io::Read>(reader: &mut R, length: u64) -> std::io::Result<(u64, Option<CarrierClockRow>)> {
    use borsh::BorshDeserialize;
    const CLOCK_BYTES: u64 = 1 + 64 + 8 + 8 + 1;
    if length == 8 {
        return u64::deserialize_reader(reader).map(|slot| (slot, None));
    }
    if length != CLOCK_BYTES {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid retained carrier cursor length"));
    }
    let row = CarrierClockRow::deserialize_reader(reader)?;
    if row.version != 2 || row.slot > row.clock_ms / UAI1_CARRIER_SLOT_MS_V1 {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid retained common carrier clock"));
    }
    Ok((row.slot, Some(row)))
}

/// Decode only the real native cursor's exact accepting block. This is a
/// consistency reader; header validation and committed checkpoint roots remain
/// the authority for producing and importing the row.
pub(super) fn cursor_clock_for_block(bytes: &[u8], block: Hash64) -> std::io::Result<Option<u64>> {
    let (_, row) = decode_carrier_cursor(bytes)?;
    Ok(row.filter(|row| row.block == block).map(|row| row.clock_ms))
}

impl InclusionWindow {
    fn live_at(clock_ms: u64, slot: u64, lifetime: u64) -> bool {
        let current_slot = clock_ms / UAI1_CARRIER_SLOT_MS_V1;
        current_slot.checked_sub(slot).is_some_and(|age| age <= lifetime)
    }

    pub fn permits_signing_slot(self, slot: u64, lifetime: u64) -> bool {
        Self::live_at(self.rate_clock_ms, slot, lifetime)
    }

    /// Local producer gate before a slot is reserved. A regular EXEC must
    /// already fit the next merge and be signable at its physical anchor.
    /// An annex is signed at the sink itself for a later control carrier.
    /// Actual acceptance always rechecks the authenticated merge window.
    pub fn permits_exec_candidate(self, slot: u64, anchor_ms: u64, annex: bool, policy: &SchedulePolicy) -> bool {
        if !policy.exec_slot(slot) || !Self::live_at(anchor_ms, slot, policy.permit_lifetime_slots) {
            return false;
        }
        if annex {
            anchor_ms == self.rate_clock_ms
        } else {
            self.admits_merged_slot(slot, policy)
        }
    }

    pub fn admits_merged_slot(self, slot: u64, policy: &SchedulePolicy) -> bool {
        self.accepting_slot <= self.rate_clock_ms / UAI1_CARRIER_SLOT_MS_V1 && slot < self.accepting_slot
            && self.permits_signing_slot(slot, policy.permit_lifetime_slots)
    }
}

/// Native header/transaction validator's receipt. Its producer checks the
/// canonical RateClock, signature, payload binding, Mass and control authority.
/// Freeze changes are accepted-prefix effects from before SCHEDULE release.
pub trait NativeCarrierAuthority {
    type Error;
    /// Read the prospective carrier clock and slot from the selected prefix under
    /// the profile's template rules. An unresolved clock is a local failure.
    fn template_window(&self, parent: Hash64, daa: u64, policy: &SchedulePolicy)
        -> Result<InclusionWindow, crate::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1>;
    /// Derive the exact available slots from the selected parent's protected
    /// Court/control calendar and live reservations, within the bounded range.
    /// Missing history or an unauthenticated reservation is a lookup failure.
    fn eligible_schedule_slots(&self, parent: Hash64, freeze: &ScheduleFreeze, policy: &SchedulePolicy)
        -> Result<Vec<u64>, Self::Error>;
    fn additional_control(&self, _parent:Hash64, _elapsed:u64, _policy:&SchedulePolicy)->Result<Option<u64>,Self::Error>{
        Ok(None)
    }
    fn verify_carrier(&self, parent: Hash64, block: Hash64, policy: &SchedulePolicy)
        -> Result<(UnifiedCarrierV1, Vec<ReservationChange>), Self::Error>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AcceptedCarrier {
    // Authenticated by the native reader at this exact parent. Ephemeral.
    effective_turn: Option<u64>,
    parent: Hash64,
    block: Hash64,
    carrier: UnifiedCarrierV1,
    changes: Vec<ReservationChange>,
    spend: Option<CertifiedUse>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct CertifiedUse {
    seed: [u8; 32],
    round_ref: Hash64,
    freeze_id: Hash64,
    allocation_root: Hash64,
    spend: ScheduledSpend,
    hold: CreditHold,
    publication: Hash64,
    certificate: Hash64,
}

/// Distinguish an invalid carrier from missing local history on IBD or restart.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LookupError {
    Invalid(&'static str),
    Local(crate::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1),
}

/// Authenticated assignment read by a producer before the signed header exists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlannedPermit {
    pub seed: ScheduleSeed,
    pub allocation_root: Hash64,
    pub schedule_id: Hash64,
    pub timing: PublicationTiming,
    pub certificate_id: Hash64,
    pub certificate_block: Hash64,
    pub selected_parent: Hash64,
    pub template_anchor: Hash64,
    pub signed_round: u64,
    pub slot: u64,
    pub index: u16,
    pub work: Hash64,
    pub hold: CreditHold,
    pub producer: PalwBondKeyV2,
}

/// A transaction permit commits its frozen assignment in the coinbase. PXE2
/// signs the resulting transaction Merkle root. Keep the final header hash
/// and the replaceable release certificate out of this pre-signing message.
#[derive(borsh::BorshSerialize)]
pub struct TxPermitBinding {
    schedule: Hash64,
    work: Hash64,
    producer: PalwBondKeyV2,
    slot: u64,
    anchor: Hash64,
    round: u64,
    index: u16,
}

impl TxPermitBinding {
    fn domain_marker(&self, domain: &[u8]) -> [u8; 64] {
        use sha3::{Digest, Sha3_512};
        Sha3_512::new().chain_update(domain)
            .chain_update(borsh::to_vec(self).expect("fixed-width execution permit")).finalize().into()
    }
    pub fn marker(&self) -> [u8; 64] {
        self.domain_marker(b"MISAKA/PALW/SCHEDULE/exec-tx-permit/v1")
    }
    fn slice_marker(&self) -> [u8; 64] {
        self.domain_marker(b"MISAKA/PALW/SCHEDULE/exec-slice-permit/v1")
    }
}

impl ScheduledSpend {
    fn binding(&self) -> TxPermitBinding {
        TxPermitBinding {schedule:self.schedule_id,work:self.work,producer:self.producer,slot:self.slot,
            anchor:self.signed_anchor,round:self.signed_round,index:self.permit_index}
    }
    pub fn tx_binding(&self) -> Option<TxPermitBinding> {
        (self.purpose==ExecPurpose::Transactions).then(||self.binding())
    }
    pub fn slice_marker(&self) -> Option<[u8;64]> {
        (self.purpose==ExecPurpose::Slice && self.permit_index==0).then(||self.binding().slice_marker())
    }
}

impl PlannedPermit {
    fn binding(&self) -> TxPermitBinding {
        TxPermitBinding {schedule:self.schedule_id,work:self.work,producer:self.producer,slot:self.slot,
            anchor:self.template_anchor,round:self.signed_round,index:self.index}
    }
    pub fn tx_binding(&self) -> Option<TxPermitBinding> {
        (self.hold.purpose==ExecPurpose::Transactions).then(||self.binding())
    }
    pub fn slice_marker(&self) -> Option<[u8;64]> {
        (self.hold.purpose==ExecPurpose::Slice && self.index==0).then(||self.binding().slice_marker())
    }

    fn matches_receipt(&self, receipt: &crate::palw_unified_carrier_and_eligibility_v1::schedule::VerifiedScheduleSpend) -> bool {
        let spend = &receipt.spend;
        self.selected_parent == receipt.selected_parent && self.template_anchor == spend.signed_anchor
            && self.signed_round == spend.signed_round && self.slot == spend.slot && self.index == spend.permit_index
            && self.seed == receipt.seed && self.allocation_root == receipt.allocation_root
            && self.schedule_id == receipt.schedule_id && self.certificate_id == receipt.certificate_id
            && self.certificate_block == receipt.certificate_block && self.timing == receipt.timing
            && self.work == spend.work && self.producer == spend.producer && self.hold.purpose == spend.purpose
            && self.hold.freeze == receipt.freeze && self.hold.freeze_block == receipt.freeze_block
    }
}

/// Common TB1 integration implements this against the node's authenticated
/// header/body view. Control carriers use native authority without SCHEDULE.
mod sealed { pub trait Reader {} }

pub trait CarrierSource: sealed::Reader + Send + Sync {
    /// Check an in-memory native body on the worker or candidate context,
    /// before this header has a body-store key.
    fn candidate(&self, parent: Hash64, anchor: Hash64, block: &crate::block::Block, policy: &SchedulePolicy)
        -> Result<AcceptedCarrier, LookupError>;
    fn inclusion_window(&self, parent: Hash64, accepting: Option<Hash64>, daa: u64, policy: &SchedulePolicy)
        -> Result<InclusionWindow, LookupError>;
    /// Verify the branch publication and return only the assignment for this exact anchor and round.
    fn planned(&self, parent: Hash64, anchor: Hash64, round: u64, policy: &SchedulePolicy)
        -> Result<Option<PlannedPermit>, LookupError>;
    /// Verify a physical merged EXEC header (including its own signed anchor and body)
    /// against the certificate in the accepting selected-parent prefix.
    fn merged(&self, parent: Hash64, block: Hash64, policy: &SchedulePolicy) -> Result<AcceptedCarrier, LookupError>;
    fn resolve(&self, point: &PalwBlockContextV2, policy: &SchedulePolicy) -> Result<AcceptedCarrier, LookupError>;
}

/// Read immutable source data using the consensus instance's branch-local stores.
/// Only the TB1 owner implements the certificate codec and assignment verifier.
pub trait CarrierHistory: NativeCarrierAuthority<Error = LookupError> + ScheduleAuthority<Error = LookupError> + Send + Sync {
    /// Check an in-memory native body on the worker or candidate context,
    /// before this header has a body-store key.
    fn candidate(&self, parent: Hash64, anchor: Hash64, block: &crate::block::Block, policy: &SchedulePolicy)
        -> Result<AcceptedCarrier, LookupError>;
    fn selected_parent(&self, block: Hash64) -> Result<Hash64, LookupError>;
    fn published_spend(&self, parent: Hash64, block: Hash64, policy: &SchedulePolicy)
        -> Result<(Self::Publication, Hash64, ScheduledSpend), LookupError>;
    fn assignment_publication(&self, parent: Hash64, anchor: Hash64, round: u64, policy: &SchedulePolicy)
        -> Result<Option<(Hash64, Self::Publication)>, LookupError>;
}

pub struct ChainCarrierReader<H>(pub H);

impl<H: CarrierHistory> sealed::Reader for ChainCarrierReader<H> {}

impl<H: CarrierHistory> ChainCarrierReader<H> {
    /// Return a checked physical control envelope without needing a future
    /// subsidy or a selected child to have been persisted.
    pub fn control_candidate(&self, parent: Hash64, hash: Hash64, policy: &SchedulePolicy) -> Result<AcceptedCarrier, LookupError> {
        let carrier = self.read_native(parent,hash,policy)?;
        if !carrier.is_schedule_control(policy) {return Err(LookupError::Invalid("expected native control carrier"));}
        Ok(carrier)
    }

    fn read_native(&self, parent: Hash64, block: Hash64, policy: &SchedulePolicy) -> Result<AcceptedCarrier, LookupError> {
        let accepted = AcceptedCarrier::from_native(&self.0, parent, block, policy)?;
        accepted.check_policy(policy).map_err(LookupError::Invalid)?;
        if !within_change_limit(&accepted.changes, policy) {
            return Err(LookupError::Invalid("SCHEDULE reservation changes exceed the profile bound"));
        }
        let mut freezes = std::collections::BTreeMap::new();
        for change in &accepted.changes {
            if let ReservationChange::Freeze { hold, .. } = change {
                let freeze = &hold.freeze;
                if !matches_carrier_policy(freeze, policy) {
                    return Err(LookupError::Invalid("invalid SCHEDULE window before calendar lookup"));
                }
                freezes.insert((freeze.generation, freeze.round), freeze);
            }
        }
        for change in &accepted.changes {
            if let ReservationChange::EligibleSlots { generation, round, reservation, slots } = change {
                let freeze = freezes.remove(&(*generation, *round)).ok_or(LookupError::Invalid("unexpected SCHEDULE calendar opening"))?;
                if freeze.reservation != *reservation || slots.len() as u64 > policy.max_schedule_slots
                    || self.0.eligible_schedule_slots(parent, freeze, policy)? != *slots {
                    return Err(LookupError::Invalid("SCHEDULE opening differs from the selected parent calendar"));
                }
            }
        }
        if !freezes.is_empty() {
            return Err(LookupError::Invalid("missing SCHEDULE calendar opening"));
        }
        Ok(accepted)
    }
}

impl<H: CarrierHistory> CarrierSource for ChainCarrierReader<H> {
    fn candidate(&self, parent: Hash64, anchor: Hash64, block: &crate::block::Block, policy: &SchedulePolicy)
        -> Result<AcceptedCarrier, LookupError> {
        self.0.candidate(parent,anchor,block,policy)
    }

    fn inclusion_window(&self, parent: Hash64, accepting: Option<Hash64>, daa: u64, policy: &SchedulePolicy)
        -> Result<InclusionWindow, LookupError> {
        let Some(block) = accepting else {
            let window = self.0.template_window(parent, daa, policy).map_err(LookupError::Local)?;
            if !window.permits_signing_slot(window.accepting_slot, policy.permit_lifetime_slots) {
                return Err(LookupError::Invalid("template slot outside RateClock window"));
            }
            return Ok(window);
        };
        if self.0.selected_parent(block)? != parent {
            return Err(LookupError::Invalid("carrier does not extend the accepting prefix"));
        }
        let carrier = self.read_native(parent, block, policy)?;
        Ok(carrier.inclusion_window())
    }

    fn planned(&self, parent: Hash64, anchor: Hash64, round: u64, policy: &SchedulePolicy)
        -> Result<Option<PlannedPermit>, LookupError> {
        let Some((block, publication)) = self.0.assignment_publication(parent, anchor, round, policy)? else { return Ok(None) };
        let plan = self.0.verify_assignment(parent, anchor, round, block, &publication, policy)?;
        if plan.as_ref().is_some_and(|p| p.selected_parent != parent || p.template_anchor != anchor
            || p.signed_round != round || p.certificate_block != block) {
            return Err(LookupError::Invalid("SCHEDULE assignment differs from signed coordinates"));
        }
        Ok(plan)
    }

    fn merged(&self, parent: Hash64, block: Hash64, policy: &SchedulePolicy) -> Result<AcceptedCarrier, LookupError> {
        let carrier = self.read_native(parent, block, policy)?;
        if carrier.carrier.carrier_kind != UnifiedCarrierKindV1::ExecCarrier {
            return Err(LookupError::Invalid("expected scheduled EXEC carrier"));
        }
        let (publication, certificate_block, spend) = self.0.published_spend(parent, block, policy)?;
        carrier.bind_exec(&self.0, &publication, certificate_block, policy, spend).map_err(schedule_error)
    }

    fn resolve(&self, point: &PalwBlockContextV2, policy: &SchedulePolicy) -> Result<AcceptedCarrier, LookupError> {
        let parent = self.0.selected_parent(point.block)?;
        let carrier = self.read_native(parent, point.block, policy)?;
        if carrier.carrier.carrier_kind != UnifiedCarrierKindV1::ExecCarrier {
            return Ok(carrier);
        }
        let (publication, certificate_block, spend) = self.0.published_spend(parent, point.block, policy)?;
        carrier.bind_exec(&self.0, &publication, certificate_block, policy, spend).map_err(schedule_error)
    }
}

fn schedule_error(error: crate::palw_unified_carrier_and_eligibility_v1::schedule::ScheduleSpendError<LookupError>) -> LookupError {
    use crate::palw_unified_carrier_and_eligibility_v1::schedule::ScheduleSpendError;
    match error {
        ScheduleSpendError::Publication(error) => error,
        ScheduleSpendError::Binding => LookupError::Invalid("SCHEDULE certificate differs from its carrier"),
    }
}

impl AcceptedCarrier {
    fn check_policy(&self, policy: &SchedulePolicy) -> Result<(), &'static str> {
        if self.carrier.network_id != policy.carrier_network || self.carrier.policy_generation != policy.generation {
            return Err("common carrier differs from network or policy generation");
        }
        if self.carrier.carrier_kind == UnifiedCarrierKindV1::Tb1Control
            && (self.spend.is_some() || self.effective_turn.or_else(||policy.control_slot(self.carrier.rate_clock_ms)) != Some(self.carrier.global_slot))
        {
            return Err("TB1 control outside its selected protected slot");
        }
        GlobalPermitBookV1::check_carrier_window(&self.carrier, UAI1_CARRIER_SLOT_MS_V1, policy.permit_lifetime_slots, &policy.flow_cap)
            .map_err(|_| "common carrier exceeds slot window or capacity")
    }

    pub fn is_schedule_control(&self, policy: &SchedulePolicy) -> bool {
        self.carrier.carrier_kind != UnifiedCarrierKindV1::ExecCarrier && self.check_policy(policy).is_ok()
    }

    pub fn inclusion_window(&self) -> InclusionWindow {
        InclusionWindow { accepting_slot: self.carrier.global_slot, rate_clock_ms: self.carrier.rate_clock_ms }
    }

    pub fn block(&self) -> Hash64 { self.block }

    pub fn spend(&self) -> Option<&ScheduledSpend> {
        self.spend.as_ref().map(|usage| &usage.spend)
    }

    pub fn merged_lineage(&self, state: &PalwChainStateV2, parent: Hash64, block: Hash64,
        policy: &SchedulePolicy, network: Hash64, daa: u64, cut: Option<u64>)
        -> Option<crate::palw_exec_view_v1::PalwRoundLineageV1> {
        let CertifiedUse { spend, hold, seed, allocation_root, round_ref, freeze_id, .. } = self.spend.as_ref()?;
        let work = spend.work;
        let award = state.active_permit(work, spend.purpose, policy, daa, cut).ok()?;
        if self.parent != parent || self.block != block || !self.changes.is_empty()
            || state.last_point()?.block != parent || !matches_policy(&hold.freeze, policy, network)
            || !hold.admits_assignment(state, work, spend.slot, *round_ref, *freeze_id, seed, *allocation_root, policy)
            || state.exec_credit_hold(work).as_ref() != Some(hold) || award.miner != spend.producer
            || state.exec_slot_cursor().is_some_and(|slot| spend.slot <= slot) {
            return None;
        }
        self.check_policy(policy).ok()?;
        let claim = award.claim;
        Some(crate::palw_exec_view_v1::PalwRoundLineageV1 { quantum_id: work, claim_id: Some(claim),
            quantum_index: None, class_id: Some(award.model) })
    }

    pub fn from_native<A: NativeCarrierAuthority>(authority: &A, parent: Hash64, block: Hash64, policy: &SchedulePolicy) -> Result<Self, A::Error> {
        let (carrier, changes) = authority.verify_carrier(parent, block, policy)?;
        let effective_turn=if carrier.carrier_kind==UnifiedCarrierKindV1::Tb1Control {
            authority.additional_control(parent,carrier.rate_clock_ms,policy)?
        } else {None};
        Ok(Self { effective_turn,parent, block, carrier, changes, spend: None })
    }

    pub fn bind_exec<A: ScheduleAuthority>(
        mut self, authority: &A, publication: &A::Publication, certificate_block: Hash64,
        policy: &SchedulePolicy, spend: ScheduledSpend,
    ) -> Result<Self, crate::palw_unified_carrier_and_eligibility_v1::schedule::ScheduleSpendError<A::Error>> {
        use crate::palw_unified_carrier_and_eligibility_v1::schedule::ScheduleSpendError;
        let receipt = authority.verify_spend(self.parent, certificate_block, publication, &spend)
            .map_err(ScheduleSpendError::Publication)?;
        let seed = *receipt.seed.for_publication(self.parent, spend.signed_anchor, &receipt.freeze, receipt.freeze_block, certificate_block, receipt.certificate_id).ok_or(ScheduleSpendError::Binding)?;
        if self.spend.is_some() || self.carrier.carrier_kind != UnifiedCarrierKindV1::ExecCarrier
            || receipt.selected_parent != self.parent || receipt.certificate_block != certificate_block
            || receipt.schedule_id != spend.schedule_id || receipt.spend != spend || spend.header != self.carrier.header_id || spend.slot != self.carrier.global_slot
            || receipt.schedule_id != receipt.freeze.schedule_id(receipt.freeze_block, &seed, receipt.allocation_root)
            || !distinct_schedule_blocks(receipt.freeze_block, certificate_block, self.block)
            || !receipt.timing.admits(receipt.freeze.first_slot, policy.publication_lead_slots)
            || !(receipt.freeze.first_slot..receipt.freeze.end_slot_exclusive).contains(&spend.slot)
        {
            return Err(ScheduleSpendError::Binding);
        }
        // The producer and validator must derive the same TX permit from the
        // same publication at the signed anchor, including after a tip change.
        if spend.purpose == ExecPurpose::Transactions {
            let plan = authority.verify_assignment(
                self.parent, spend.signed_anchor, spend.signed_round, certificate_block, publication, policy,
            ).map_err(ScheduleSpendError::Publication)?;
            if !plan.is_some_and(|plan| plan.matches_receipt(&receipt)) {
                return Err(ScheduleSpendError::Binding);
            }
        }
        let hold = CreditHold { freeze: receipt.freeze, freeze_block: receipt.freeze_block, purpose: spend.purpose };
        let (round_ref, freeze_id) = receipt.seed.allocation_coordinates();
        self.spend = Some(CertifiedUse { seed, round_ref, freeze_id, allocation_root: receipt.allocation_root, spend, hold, publication: certificate_block, certificate: receipt.certificate_id });
        Ok(self)
    }
}

fn key(prefix: &[u8], id: Hash64) -> Vec<u8> {
    [prefix, id.as_byte_slice()].concat()
}

// The permit cannot authorize either the freeze or the publication that creates its own schedule.
fn distinct_schedule_blocks(freeze: Hash64, publication: Hash64, carrier: Hash64) -> bool {
    freeze != publication && carrier != freeze && carrier != publication
}

fn future_schedule(first_slot: u64, carrier: &UnifiedCarrierV1, publication_lead_slots: u64) -> bool {
    future_slots(first_slot, carrier.global_slot, carrier.rate_clock_slot(), publication_lead_slots)
}

fn future_slots(first_slot: u64, freeze_slot: u64, clock_slot: u64, publication_lead_slots: u64) -> bool {
    // Even an immediate publication cannot precede the current branch clock,
    // and its carrier must occupy a later signed slot than the freeze.
    let Some(publication) = freeze_slot.checked_add(1) else { return false };
    first_slot > clock_slot
        && PublicationTiming {
            freeze_signed_slot: freeze_slot,
            publication_signed_slot: publication,
            publication_clock_slot: publication.max(clock_slot),
        }.admits(first_slot, publication_lead_slots)
}

fn matches_policy(freeze: &ScheduleFreeze, policy: &SchedulePolicy, network: Hash64) -> bool {
    freeze.network == network && matches_carrier_policy(freeze, policy)
}

fn matches_carrier_policy(freeze: &ScheduleFreeze, policy: &SchedulePolicy) -> bool {
    freeze.carrier_network == policy.carrier_network && freeze.policy_generation == policy.generation && freeze.allocation_policy == policy.allocation_policy
        && freeze.purpose_domain == policy.purpose_domain && freeze.end_slot_exclusive.checked_sub(freeze.first_slot)
            .is_some_and(|width| width > 0 && width <= policy.max_schedule_slots)
}

impl CreditHold {
    fn round_key(&self) -> Vec<u8> {
        [ROUND_FREEZE, &self.freeze.generation.to_be_bytes(), &self.freeze.round.to_be_bytes()].concat()
    }

    #[allow(clippy::too_many_arguments)]
    fn admits_assignment(&self, state: &PalwChainStateV2, work: Hash64, slot: u64, round_ref: Hash64, freeze_id: Hash64,
        seed: &[u8; 32], allocation_root: Hash64, policy: &SchedulePolicy) -> bool {
        use crate::palw_unified_carrier_and_eligibility_v1::schedule::allocation::EligibleSlots;
        match self.publication_in(state) {
            None => return false,
            Some(RoundPublication::InventoryPending(_)) => (),
            Some(RoundPublication::InventoryPublished(bytes, root, round, freeze, _))
                if bytes == *seed && root == allocation_root && round_ref == round && freeze_id == freeze => (),
            Some(RoundPublication::InventoryPublished(..)) => return false,
            // Pre-inventory seal encodings retain the contract under which the credit was reserved.
            Some(RoundPublication::Published(bytes, root)) => return bytes == *seed && root == allocation_root,
            Some(_) => return true,
        }
        let Ok(Some(inventory)) = state.frozen_exec_inventory(&self.freeze, self.freeze_block) else { return false };
        if inventory.credits.len() > policy.max_reservation_changes as usize { return false; }
        let Some(slots) = EligibleSlots::new(&inventory.eligible_slots, self.freeze.first_slot..self.freeze.end_slot_exclusive, policy.max_schedule_slots)
            else { return false };
        slots.allocate_for(policy.allocation_policy, round_ref, freeze_id, seed, &inventory.credits).is_some_and(|(assigned, root)|
            root == allocation_root && assigned.get(&slot) == Some(&(work, self.purpose)))
    }

    fn publication_in(&self, state: &PalwChainStateV2) -> Option<RoundPublication> {
        let raw = state.kernel_route.as_ref()?.aux.get(&(TABLE, self.round_key()))?;
        let (block, freeze, publication) = restore::decode_seal(raw).ok()?;
        (block == self.freeze_block && freeze == self.freeze).then_some(publication)
    }
}

/// Selected ledger view of a frozen round and one requested slot.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleSlotView {
    pub freeze_block: Hash64,
    pub credit_set: Hash64,
    pub reservation: Hash64,
    pub allocation_policy: Hash64,
    pub first_slot: u64,
    pub end_slot_exclusive: u64,
    pub eligible: bool,
    pub schedule_id: Option<Hash64>,
    pub assignment: Option<(Hash64, ExecPurpose)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observation: Option<throughput::SelectedSlot>,
}

impl PalwChainStateV2 {
    pub fn retained_schedule_slot(&self, generation: u64, round: u64, slot: u64, policy: &SchedulePolicy)
        -> std::io::Result<Option<ScheduleSlotView>> {
        use crate::palw_unified_carrier_and_eligibility_v1::schedule::allocation::EligibleSlots;
        let key = [ROUND_FREEZE, &generation.to_be_bytes(), &round.to_be_bytes()].concat();
        let Some(raw) = self.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, key))) else { return Ok(None) };
        let (block, freeze, stage) = restore::decode_seal(raw)?;
        let Some(inventory) = self.frozen_exec_inventory(&freeze, block)? else { return Ok(None) };
        let invalid = || std::io::Error::other("invalid retained SCHEDULE allocation");
        if (generation, round) != (freeze.generation, freeze.round) || !matches_carrier_policy(&freeze, policy) ||
            inventory.credits.len() > policy.max_reservation_changes as usize { return Err(invalid()); }
        let slots = EligibleSlots::new(&inventory.eligible_slots, freeze.first_slot..freeze.end_slot_exclusive, policy.max_schedule_slots)
            .ok_or_else(invalid)?;
        let mut view = ScheduleSlotView { freeze_block: block, credit_set: freeze.credit_set,
            reservation: freeze.reservation, allocation_policy: freeze.allocation_policy, first_slot: freeze.first_slot,
            end_slot_exclusive: freeze.end_slot_exclusive, eligible: inventory.eligible_slots.binary_search(&slot).is_ok(),
            schedule_id: None, assignment: None, observation: None };
        let opened = match stage {
            RoundPublication::InventoryPublished(seed, root, round, freeze_id, _) => Some((seed, Some(root), round, freeze_id)),
            RoundPublication::InventoryPending(_) => {
                if let Some(p) = self.schedule_publication(generation, round)? {
                    let cut = self.schedule_cut(p.round_ref)?.ok_or_else(invalid)?;
                    if cut.freeze != block || cut.anchor != policy.plan_anchor { return Err(invalid()); }
                    Some((p.seed, None, cut.round_ref, cut.freeze_id))
                } else { None }
            }
            _ => None,
        };
        if let Some((seed, expected, round_ref, freeze_id)) = opened {
            let (assignments, actual) = slots.allocate_for(policy.allocation_policy, round_ref, freeze_id, &seed, &inventory.credits).ok_or_else(invalid)?;
            if expected.is_some_and(|root| root != actual) { return Err(invalid()); }
            view.schedule_id = Some(freeze.schedule_id(block, &seed, actual));
            view.assignment = assignments.get(&slot).copied();
        }
        Ok(Some(view))
    }

    /// SCHEDULE voters compare the entire retained round seal at the pinned
    /// selected tip before reserving a vote in their local custody journal.
    pub fn has_pending_schedule_freeze(&self, freeze: &ScheduleFreeze, block: Hash64) -> bool {
        self.pending_schedule_freeze(freeze.generation, freeze.round).ok().flatten()
            .is_some_and(|(saved_block, saved)| saved_block == block && saved == *freeze)
    }

    /// Read the freeze written by the selected state's reservation transition.
    pub fn pending_schedule_freeze(&self, generation: u64, round: u64) -> std::io::Result<Option<(Hash64, ScheduleFreeze)>> {
        Ok(self.schedule_seal(generation, round)?.filter(|(_, _, stage)|
            matches!(stage, RoundPublication::Pending | RoundPublication::InventoryPending(_))).map(|(block, freeze, _)| (block, freeze)))
    }

    /// The original freeze remains the evidence coordinate after publication.
    pub fn schedule_evidence_freeze(&self, generation: u64, round: u64) -> std::io::Result<Option<(Hash64, ScheduleFreeze)>> {
        Ok(self.schedule_seal(generation, round)?.and_then(|(block, freeze, stage)| matches!(stage,
            RoundPublication::InventoryPending(_) | RoundPublication::InventoryPublished(..)).then_some((block, freeze))))
    }

    fn schedule_seal(&self, generation: u64, round: u64) -> std::io::Result<Option<(Hash64, ScheduleFreeze, RoundPublication)>> {
        let key = [ROUND_FREEZE, &generation.to_be_bytes(), &round.to_be_bytes()].concat();
        let Some(raw) = self.kernel_route.as_ref().and_then(|route| route.aux.get(&(TABLE, key))) else { return Ok(None); };
        let (block, freeze, stage) = restore::decode_seal(raw)?;
        if freeze.generation != generation || freeze.round != round {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "SCHEDULE freeze differs from its round key"));
        }
        Ok(Some((block, freeze, stage)))
    }

    /// Historical membership stays fixed after release, cancellation or consumption.
    pub fn frozen_exec_inventory(&self, freeze: &ScheduleFreeze, block: Hash64) -> std::io::Result<Option<FrozenInventory>> {
        use std::io::{Error, ErrorKind};
        let Some(route) = &self.kernel_route else { return Ok(None) };
        let seal_key = [ROUND_FREEZE, &freeze.generation.to_be_bytes(), &freeze.round.to_be_bytes()].concat();
        let Some(raw) = route.aux.get(&(TABLE, seal_key)) else { return Ok(None) };
        let (at, sealed, phase) = restore::decode_seal(raw)?;
        if block != at || *freeze != sealed { return Ok(None) }
        let slot_root = match phase {
            RoundPublication::InventoryPending(root) | RoundPublication::InventoryPublished(_, _, _, _, root) => root,
            _ => return Ok(None),
        };
        let bytes = route.aux.get(&(TABLE, inventory_key(freeze.generation, freeze.round)))
            .ok_or_else(|| Error::new(ErrorKind::InvalidData, "missing frozen SCHEDULE inventory"))?;
        let inventory: FrozenInventory = borsh::from_slice(bytes)?;
        if crate::palw_unified_carrier_and_eligibility_v1::schedule::allocation::eligible_slot_root(&inventory.eligible_slots) != slot_root
            || credit_set_for(freeze.allocation_policy, &inventory.credits) != freeze.credit_set {
            return Err(Error::new(ErrorKind::InvalidData, "SCHEDULE inventory differs from retained freeze roots"));
        }
        Ok(Some(inventory))
    }

    pub fn exec_credit_hold(&self, work: Hash64) -> Option<CreditHold> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &key(HELD, work))
    }

    pub fn exec_credit_consumption(&self, work: Hash64) -> Option<ConsumedCredit> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &key(USED, work))
    }

    pub fn exec_slot_cursor(&self) -> Option<u64> {
        let bytes = self.kernel_route.as_ref()?.aux.get(&(TABLE, CURSOR.to_vec()))?;
        decode_carrier_cursor(bytes).ok().map(|(slot, _)| slot)
    }

    /// The selected post-state's authenticated elapsed carrier clock. This is
    /// milliseconds since the adopted SCHEDULE origin, never a local wall clock.
    /// Legacy cursors and a cursor from a different selected point provide no
    /// time evidence; malformed retained rows are errors rather than absence.
    pub fn selected_rate_clock_ms(&self) -> std::io::Result<Option<u64>> {
        let Some(point) = self.last_point() else { return Ok(None) };
        let Some(route) = &self.kernel_route else { return Ok(None) };
        let Some(bytes) = route.aux.get(&(TABLE, CURSOR.to_vec())) else { return Ok(None) };
        let (_, clock) = decode_carrier_cursor(bytes)?;
        Ok(clock.filter(|clock| clock.block == point.block).map(|clock| clock.clock_ms))
    }

    /// Only the certified block's exact post-state can expose its control
    /// clock. The canonical branch, certificate and plan are checked by the
    /// publication reader.
    pub(crate) fn publication_window(&self, block: Hash64) -> Option<InclusionWindow> {
        if self.last_point()?.block != block { return None; }
        let bytes = self.kernel_route.as_ref()?.aux.get(&(TABLE, CURSOR.to_vec()))?;
        let (_, row) = decode_carrier_cursor(bytes).ok()?;
        let row = row?;
        (row.block == block && row.control).then_some(InclusionWindow { accepting_slot: row.slot, rate_clock_ms: row.clock_ms })
    }

    pub fn planned_exec_permit(&self, plan: &PlannedPermit, policy: &SchedulePolicy, network: Hash64,
        daa: u64, cut: Option<u64>) -> Option<crate::palw_execution_lane_v1::PalwExecPermitV1> {
        if plan.hold.purpose != ExecPurpose::Transactions {return None;}
        self.planned_lane_permit(plan,policy,network,daa,cut)
    }

    pub fn planned_lane_permit(&self, plan: &PlannedPermit, policy: &SchedulePolicy, network: Hash64,
        daa: u64, cut: Option<u64>) -> Option<crate::palw_execution_lane_v1::PalwExecPermitV1> {
        let award = self.active_permit(plan.work, plan.hold.purpose, policy, daa, cut).ok()?;
        let bond = self.bond(&plan.producer)?;
        let seed = plan.seed.for_publication(plan.selected_parent, plan.template_anchor, &plan.hold.freeze, plan.hold.freeze_block, plan.certificate_block, plan.certificate_id)?;
        let (round_ref, freeze_id) = plan.seed.allocation_coordinates();
        if !plan.hold.admits_assignment(self, plan.work, plan.slot, round_ref, freeze_id, seed, plan.allocation_root, policy) { return None; }
        if self.last_point()?.block != plan.selected_parent || (plan.hold.purpose == ExecPurpose::Slice && plan.index != 0)
            || plan.schedule_id != plan.hold.freeze.schedule_id(plan.hold.freeze_block, seed, plan.allocation_root)
            || plan.hold.freeze_block == plan.certificate_block
            || !plan.timing.admits(plan.hold.freeze.first_slot, policy.publication_lead_slots)
            || !matches_policy(&plan.hold.freeze, policy, network) || self.exec_credit_hold(plan.work).as_ref() != Some(&plan.hold)
            || award.miner != plan.producer
            || !(plan.hold.freeze.first_slot..plan.hold.freeze.end_slot_exclusive).contains(&plan.slot)
            || self.exec_slot_cursor().is_some_and(|closed| plan.slot <= closed) {
            return None;
        }
        Some(crate::palw_execution_lane_v1::PalwExecPermitV1 { index: plan.index, domain: plan.hold.freeze.purpose_domain,
            bond: plan.producer, operator_id: bond.operator_id, quantum_id: plan.work })
    }

    pub fn exec_credit_state(&self, work: Hash64, daa: u64) -> Option<crate::palw_unified_carrier_and_eligibility_v1::ExecCreditLifecycleStateV1> {
        use crate::palw_unified_carrier_and_eligibility_v1::ExecCreditLifecycleStateV1 as Stage;
        if let Some(stage) = self.child_stage(work, daa) { return Some(stage); }
        let (award, claim, expiry) = self.winner_exec_credit(work)?;
        let route = self.kernel_route.as_ref()?;
        Some(if route.aux.contains_key(&(TABLE, key(USED, work))) { Stage::Consumed }
            else if route.aux.contains_key(&(TABLE, key(VOID, work))) || self.bmr1_retirement(award.model).is_some()
                || self.qf1_court_outcome_at(claim, daa) == Some(Qf1CourtOutcome::Refuted) { Stage::Invalidated }
            else if daa > expiry || !self.fast_final_new_effects_allowed(claim) { Stage::Expired }
            else if self.exec_credit_hold(work).is_some() { Stage::Reserved }
            else { Stage::Active })
    }

    fn exec_credit_terminal(&self, work: Hash64) -> bool {
        self.kernel_route.as_ref().is_some_and(|route| route.aux.contains_key(&(TABLE, key(USED, work)))
            || route.aux.contains_key(&(TABLE, key(VOID, work))))
    }

    pub(super) fn active_work(&self, work: Hash64, daa: u64, cut: Option<u64>) -> Result<moe3_award::AwardReceipt, PalwStateV2Error> {
        let bad = PalwStateV2Error::DeltaMismatch;
        let (award, claim, expiry) = self.winner_exec_credit(work).ok_or(bad("unissued EXEC credit"))?;
        // Eligibility is rechecked at reservation and consumption; a producer can
        // retire after its work matured or after the SCHEDULE publication.
        if !self.bond(&award.miner).is_some_and(|bond| matches!(bond.status, PalwBondStatusV2::Active)) {
            return Err(bad("EXEC credit producer bond is not active"));
        }
        let fast_eligible = self.fast_final_new_effects_checked(claim)
            .map_err(|_| bad("invalid FastFinal600 credit source"))?;
        if self.exec_credit_terminal(work) || daa > expiry || !fast_eligible
            || !self.model_mining_authorized_at_cut(award.model, daa, cut)
            || !self.qf1_award_court_ready(claim, daa)
        {
            return Err(bad("EXEC credit expired, stopped, held or spent"));
        }
        Ok(award)
    }
}

pub(super) fn apply(builder: &mut TransitionBuilder<'_>, parent: &PalwChainStateV2, ctx: &PalwBlockContextV2, accepted_slices: &BTreeSet<Hash64>)
    -> Result<(), PalwStateV2Error> {
    let bad = PalwStateV2Error::DeltaMismatch;
    let Some(policy) = builder.extras.exec_schedule_policy else {
        return if builder.extras.exec_carrier.is_some() || !builder.extras.merged_exec_carriers.is_empty() { Err(bad("common carrier outside its profile")) } else { Ok(()) };
    };
    let extras = builder.extras;
    let accepted = match extras.exec_carrier.as_ref() {
        Some(Ok(carrier)) => carrier,
        Some(Err(LookupError::Invalid(why))) => return Err(bad(why)),
        Some(Err(LookupError::Local(error))) => return Err(PalwStateV2Error::NativeContextUnavailable(error.clone())),
        None => return Err(PalwStateV2Error::NativeContextUnavailable(
            crate::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable)),
    };
    if accepted.block != ctx.block {
        return Err(bad("common carrier differs from accepting header"));
    }
    // Slice admission is decided by a later covering anchor. Its own
    // header has no covered-slice verdict with which to debit the credit.
    if accepted.spend().is_some_and(|spend| spend.purpose == ExecPurpose::Slice) {
        return Err(bad("accepting carrier cannot settle its own EXEC slice"));
    }
    for merged in &extras.merged_exec_carriers {
        if merged.block == ctx.block || merged.spend.is_none() || !merged.changes.is_empty() {
            return Err(bad("unexpected carrier in EXEC prefix"));
        }
        if merged.spend().is_some_and(|s| s.purpose == ExecPurpose::Slice) && !accepted_slices.contains(&merged.block) {
            continue;
        }
        if !accepted.inclusion_window().admits_merged_slot(merged.carrier.global_slot, &policy) {
            return Err(bad("merged EXEC outside the accepting carrier window"));
        }
        apply_one(builder, parent, ctx, policy, merged)?;
    }
    apply_one(builder, parent, ctx, policy, accepted)?;
    history::retain(builder, parent, ctx.block, &policy)
}

fn apply_one(builder: &mut TransitionBuilder<'_>, parent: &PalwChainStateV2, ctx: &PalwBlockContextV2,
    policy: SchedulePolicy, accepted: &AcceptedCarrier) -> Result<(), PalwStateV2Error> {
    let bad = PalwStateV2Error::DeltaMismatch;
    let extras = builder.extras;
    let carrier = &accepted.carrier;
    let network = extras.kernel_route.as_ref().ok_or(bad("missing common carrier network"))?.network_domain;
    if !extras.testnet_winner_contracts || ctx.daa_score < policy.activation_daa
        || parent.last_point().map(|p| p.block) != Some(accepted.parent)
        || !within_change_limit(&accepted.changes, &policy)
        || (carrier.carrier_kind == UnifiedCarrierKindV1::ExecCarrier) != accepted.spend.is_some()
    {
        return Err(bad("common carrier differs from selected block or policy"));
    }
    if carrier.carrier_kind == UnifiedCarrierKindV1::Tb1Control
        && (accepted.block != ctx.block || extras.tb1_edge_genesis.is_none()
            || !extras.tb1_edge_rules.is_some_and(|rules| rules.per_edge()))
    {
        return Err(bad("TB1 control requires a selected W12 contract"));
    }
    accepted.check_policy(&policy).map_err(bad)?;
    if extras.tb1_edge_rules.is_some_and(|r|r.reserved_control()) {
        let calendar=parent.tb1_effective_schedule(&policy).map_err(|_|bad("missing selected calendar"))?;
        if carrier.carrier_kind==UnifiedCarrierKindV1::ExecCarrier {
            if !calendar.exec_slot(carrier.global_slot) {return Err(bad("reserved slot cannot consume EXEC"));}
        } else if calendar.control_slot(carrier.rate_clock_ms)!=Some(carrier.global_slot)
            || (calendar.owner(carrier.global_slot).is_some() && carrier.carrier_kind!=UnifiedCarrierKindV1::Tb1Control) {
            return Err(bad("carrier differs from selected control reservation"));
        }
    }
    if let Some(previous) = builder.state.exec_slot_cursor()
        && carrier.global_slot <= previous {
        return Err(bad("common carrier slot already closed"));
    }
    // A newly resolved Court, model retirement, or a merged spend can
    // supersede a paid control since its parent was inspected. Preserve the
    // whole precommitted set for each freeze or omit that round atomically.
    let mut stale_rounds = BTreeSet::new();
    for change in &accepted.changes {
        if let ReservationChange::Freeze {work,hold} = change
            && builder.state.active_permit(*work, hold.purpose, &policy, ctx.daa_score, extras.current_protocol_cut).is_err() {
            stale_rounds.insert((hold.freeze.generation, hold.freeze.round));
        }
    }
    let changes: Vec<_> = accepted.changes.iter().filter(|change| match change {
        ReservationChange::Freeze {hold,..} => !stale_rounds.contains(&(hold.freeze.generation, hold.freeze.round)),
        ReservationChange::EligibleSlots {generation,round,..} => !stale_rounds.contains(&(*generation,*round)),
        ReservationChange::Release {work,hold} | ReservationChange::Cancel {work,hold} => builder.state.exec_credit_hold(*work).as_ref() == Some(hold),
        ReservationChange::CancelIssued {work} => !builder.state.exec_credit_terminal(*work),
    }).cloned().collect();
    verify_freeze_sets(&changes)?;
    let inventories = frozen_inventories(&changes, policy.max_schedule_slots)?;
    super::palw_kernel_route_fold_v1::ensure_route_header(builder, ctx)?;
    let mut calendar_roots = std::collections::BTreeMap::new();
    for ((generation, round), inventory) in inventories {
        let key = inventory_key(generation, round);
        if builder.state.kernel_route.as_ref().is_some_and(|r| r.aux.contains_key(&(TABLE, key.clone()))) {
            return Err(bad("SCHEDULE reservation calendar already retained"));
        }
        let root = crate::palw_unified_carrier_and_eligibility_v1::schedule::allocation::eligible_slot_root(&inventory.eligible_slots);
        calendar_roots.insert((generation, round), root);
        builder.write_kernel_row_encoded_v1(TABLE, &key, Some(&inventory))?;
    }
    for change in &changes {
        match change {
            ReservationChange::EligibleSlots { .. } => (),
            ReservationChange::Freeze { work, hold } => {
                parent.active_permit(*work, hold.purpose, &policy, ctx.daa_score, extras.current_protocol_cut)?;
                builder.state.active_permit(*work, hold.purpose, &policy, ctx.daa_score, extras.current_protocol_cut)?;
                let round_key = hold.round_key();
                let slot_root = calendar_roots.get(&(hold.freeze.generation, hold.freeze.round)).ok_or(bad("missing SCHEDULE slot root"))?;
                let sealed = (ctx.block, hold.freeze.clone(), 4u8, *slot_root);
                let existing = builder.state.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, round_key.clone())));
                match existing {
                    Some(raw) if borsh::from_slice::<(Hash64, ScheduleFreeze, u8, Hash64)>(raw).ok().as_ref() != Some(&sealed) => return Err(bad("SCHEDULE round already has a different freeze")),
                    Some(_) => (),
                    None => builder.write_kernel_row_encoded_v1(TABLE, &round_key, Some(&sealed))?,
                }
                let used = [LOCK, work.as_byte_slice(), hold.freeze.reservation.as_byte_slice()].concat();
                if hold.freeze_block != ctx.block || !matches_policy(&hold.freeze, &policy, network)
                    || !future_schedule(hold.freeze.first_slot, carrier, policy.publication_lead_slots) || builder.state.exec_credit_hold(*work).is_some()
                    || builder.state.kernel_route.as_ref().is_some_and(|r| r.aux.contains_key(&(TABLE, used.clone()))) {
                    return Err(bad("invalid or repeated EXEC reservation"));
                }
                let lock: FreezeLock = (ctx.block, hold.freeze.generation, hold.freeze.round, hold.purpose);
                builder.write_kernel_row_encoded_v1(TABLE, &used, Some(&lock))?;
                builder.write_kernel_row_encoded_v1(TABLE, &key(HELD, *work), Some(hold))?;
            }
            ReservationChange::CancelIssued { work } => {
                if builder.state.exec_credit_state(*work, ctx.daa_score).is_none() || builder.state.exec_credit_terminal(*work)
                    || builder.state.exec_credit_hold(*work).is_some() {
                    return Err(bad("EXEC cancellation requires an outstanding unreserved credit"));
                }
                builder.write_kernel_row_encoded_v1(TABLE, &key(VOID, *work), Some(&ctx.block))?;
            }
            ReservationChange::Release { work, hold } | ReservationChange::Cancel { work, hold } => {
                if builder.state.exec_credit_hold(*work).as_ref() != Some(hold) {
                    return Err(bad("EXEC release differs from outstanding reservation"));
                }
                builder.write_kernel_row_encoded_v1::<CreditHold>(TABLE, &key(HELD, *work), None)?;
                if matches!(change, ReservationChange::Cancel { .. })
                    || builder.state.child_stage(*work, ctx.daa_score).is_some() {
                    builder.write_kernel_row_encoded_v1(TABLE, &key(VOID, *work), Some(&ctx.block))?;
                }
            }
        }
    }
    if let Some(CertifiedUse { spend, hold, publication, certificate, seed, round_ref, freeze_id, allocation_root }) = &accepted.spend {
        let work = &spend.work;
        let award = builder.state.active_permit(*work, hold.purpose, &policy, ctx.daa_score, extras.current_protocol_cut)?;
        if !hold.admits_assignment(parent, *work, spend.slot, *round_ref, *freeze_id, seed, *allocation_root, &policy)
            || !distinct_schedule_blocks(hold.freeze_block, *publication, ctx.block)
            || !matches_policy(&hold.freeze, &policy, network) || award.miner != spend.producer
            || parent.exec_credit_hold(*work).as_ref() != Some(hold)
            || builder.state.exec_credit_hold(*work).as_ref() != Some(hold) {
            return Err(bad("EXEC carrier does not own its pre-release reservation"));
        }
        match hold.publication_in(&builder.state).ok_or(bad("missing or inconsistent consumed SCHEDULE freeze"))? {
            RoundPublication::InventoryPending(slot_root) => {
                let opened = (hold.freeze_block, &hold.freeze, 5u8, seed, allocation_root, round_ref, freeze_id, slot_root);
                builder.write_kernel_row_encoded_v1(TABLE, &hold.round_key(), Some(&opened))?;
            }
            RoundPublication::Pending => {
                let opened = (hold.freeze_block, hold.freeze.clone(), 3u8, *seed, *allocation_root);
                builder.write_kernel_row_encoded_v1(TABLE, &hold.round_key(), Some(&opened))?;
            }
            RoundPublication::Published(saved_seed, root) | RoundPublication::InventoryPublished(saved_seed, root, ..) if saved_seed != *seed || root != *allocation_root => {
                return Err(bad("SCHEDULE allocation changed after first consumption"));
            }
            RoundPublication::InventoryPublished(_, _, saved_round, saved_freeze, _)
                if saved_round != *round_ref || saved_freeze != *freeze_id => return Err(bad("SCHEDULE allocation coordinates changed")),
            _ => (),
        }
        builder.write_kernel_row_encoded_v1::<CreditHold>(TABLE, &key(HELD, *work), None)?;
        let consumed = ConsumedCredit { accepting: ctx.block, carrier: accepted.block, certificate_block: *publication,
            certificate_id: *certificate, reservation: hold.clone(), spend: spend.clone() };
        builder.write_kernel_row_encoded_v1(TABLE, &key(USED, *work), Some(&consumed))?;
    }
    let clock = CarrierClockRow { version: 2, block: accepted.block, slot: carrier.global_slot,
        clock_ms: carrier.rate_clock_ms, control: carrier.carrier_kind != UnifiedCarrierKindV1::ExecCarrier };
    builder.write_kernel_row_encoded_v1(TABLE, CURSOR, Some(&clock))
}

#[cfg(test)]
mod schedule_binding_tests {
    use super::*;
    use crate::palw_unified_carrier_and_eligibility_v1::schedule::VerifiedScheduleSpend;

    #[test]
    fn freeze_opens_the_exact_set_of_work_and_purpose_pairs() {
        let id = Hash64::from_u64_word;
        let freeze = ScheduleFreeze {
            network: id(2), carrier_network: [3; 32], policy_generation: 1, generation: 4, round: 5,
            roster: id(6), purpose_domain: id(7), credit_set: "b4a26ce723ef516c658d27edeaf028dee8f52a819ea3f742b06872a716bf0a8c712deee8bba9802294b4b6c185080a44ec963c706d6d17df38e6daba4403bb06".parse().unwrap(),
            reservation: id(9), allocation_policy: id(10), first_slot: 20, end_slot_exclusive: 30,
        };
        let change = |byte, purpose| ReservationChange::Freeze {
            work: Hash64::from_bytes([byte; 64]), hold: CreditHold { freeze: freeze.clone(), freeze_block: id(18), purpose },
        };
        let tx = change(1, ExecPurpose::Transactions);
        let slice = change(2, ExecPurpose::Slice);
        assert!(verify_freeze_sets(&[slice.clone(), tx.clone()]).is_ok());
        let opening = |slots| ReservationChange::EligibleSlots {
            generation: freeze.generation, round: freeze.round, reservation: freeze.reservation, slots,
        };
        for slots in [vec![20], vec![21, 20], vec![20, 20], vec![20, 30]] {
            assert!(frozen_inventories(&[tx.clone(), opening(slots), slice.clone()], 10).is_err());
        }
        assert!(frozen_inventories(&[slice.clone(), tx.clone()], 10).is_err());
        assert!(frozen_inventories(&[opening(vec![20, 29])], 10).is_err());
        let valid = opening(vec![20, 29]);
        assert!(frozen_inventories(&[valid.clone(), slice.clone(), valid.clone(), tx.clone()], 10).is_err());
        let inventory = frozen_inventories(&[valid, slice.clone(), tx.clone()], 10).unwrap();
        assert_eq!(inventory[&(freeze.generation, freeze.round)].eligible_slots, vec![20, 29]);
        let ReservationChange::Freeze { work, hold } = &tx else { unreachable!() };
        for removal in [
            ReservationChange::Release { work: *work, hold: hold.clone() },
            ReservationChange::Cancel { work: *work, hold: hold.clone() },
            ReservationChange::CancelIssued { work: *work },
        ] {
            assert!(verify_freeze_sets(&[removal.clone(), slice.clone(), tx.clone()]).is_err());
            assert!(verify_freeze_sets(&[slice.clone(), tx.clone(), removal]).is_err());
        }
        assert!(verify_freeze_sets(&[tx.clone(), slice.clone(), ReservationChange::CancelIssued { work: id(40) }]).is_ok());
        assert!(verify_freeze_sets(std::slice::from_ref(&tx)).is_err());
        assert!(verify_freeze_sets(&[slice.clone(), tx.clone(), tx.clone()]).is_err());
        let mut other_round = [tx.clone(), slice.clone()];
        for change in &mut other_round {
            let ReservationChange::Freeze { hold, .. } = change else { unreachable!() };
            hold.freeze.round += 1;
            hold.freeze.reservation = id(19);
        }
        assert!(verify_freeze_sets(&other_round).is_ok());
        let mut combined = vec![tx.clone(), slice];
        for change in combined.clone() {
            let ReservationChange::Freeze { work, hold } = change else { unreachable!() };
            combined.push(ReservationChange::Release { work, hold });
        }
        combined.extend(other_round);
        assert!(verify_freeze_sets(&combined).is_err());
        assert!(verify_freeze_sets(&[tx, change(2, ExecPurpose::Transactions)]).is_err());
    }

    #[test]
    fn legacy_cursor_cannot_open_a_certificate_clock() {
        assert!(matches!(decode_carrier_cursor(&9u64.to_le_bytes()), Ok((9, None))));
        let clock = CarrierClockRow { version: 2, block: Hash64::from_u64_word(2), slot: 9, clock_ms: 9_123, control: true };
        assert!(matches!(decode_carrier_cursor(&borsh::to_vec(&clock).unwrap()), Ok((9, Some(row))) if row.block == clock.block && row.control));
        for bad in [CarrierClockRow { version: 1, ..clock }, CarrierClockRow { slot: 10, ..clock }] {
            assert!(decode_carrier_cursor(&borsh::to_vec(&bad).unwrap()).is_err());
        }
    }

    #[test]
    fn aux212_cursor_preflight_matches_the_retained_codec() {
        use crate::palw_native_resource_v1::NativeWireReaderV1;
        let check = |bytes: &[u8], accepted: bool| {
            let mut frame = NativeWireReaderV1::new(bytes, bytes.len() as u64);
            let scanned = super::super::qf1_terminal_court::scan_row(CURSOR, &mut frame);
            assert_eq!(scanned.is_ok() && frame.remaining() == 0, accepted);
            assert_eq!(decode_carrier_cursor(bytes).is_ok(), accepted);
        };
        let clock = CarrierClockRow { version: 2, block: Hash64::from_u64_word(2), slot: 9, clock_ms: 9_123, control: true };
        let legacy = 9u64.to_le_bytes();
        let current = borsh::to_vec(&clock).unwrap();
        check(&legacy, true);
        check(&current, true);
        check(&legacy[..7], false);
        check(&[&legacy[..], &[0]].concat(), false);
        check(&current[..current.len() - 1], false);
        check(&[&current[..], &[0]].concat(), false);
        for invalid in [CarrierClockRow { version: 1, ..clock }, CarrierClockRow { slot: 10, ..clock }] {
            check(&borsh::to_vec(&invalid).unwrap(), false);
        }
        let mut invalid_bool = current;
        *invalid_bool.last_mut().unwrap() = 2;
        check(&invalid_bool, false);
    }

    #[test]
    fn signing_checks_slot_age_before_the_merge() {
        let window = InclusionWindow { accepting_slot: 10, rate_clock_ms: 10_999 };
        assert!(window.permits_signing_slot(10, 0));
        assert!(window.permits_signing_slot(8, 2));
        assert!(!window.permits_signing_slot(7, 2));
        assert!(!window.permits_signing_slot(11, u64::MAX));
    }

    #[test]
    fn w12_control_shares_the_common_cursor_and_cannot_spend_an_exec_slot() {
        let (_, activation) = crate::palw_gc2::minimal_activation_v1::fixture();
        let policy = SchedulePolicy { permit_lifetime_slots: 3, exec_slot_mask: 1 << 11, ..activation.schedule };
        let mut accepted = AcceptedCarrier {
            effective_turn: None,
            parent: Hash64::from_u64_word(1), block: Hash64::from_u64_word(2), changes: Vec::new(), spend: None,
            carrier: UnifiedCarrierV1 {
                version: 1, network_id: policy.carrier_network, policy_generation: policy.generation, global_slot: 10,
                carrier_kind: UnifiedCarrierKindV1::Tb1Control, header_id: [2; 32], rate_clock_ms: 11_999,
                payload_wire_bytes: 1, payload_flow: Default::default(),
            },
        };
        assert!(accepted.is_schedule_control(&policy));
        assert_eq!(accepted.inclusion_window().accepting_slot, 10);
        assert!(accepted.spend().is_none());
        for slot in [9, 11, 12] {
            accepted.carrier.global_slot = slot;
            assert!(accepted.check_policy(&policy).is_err());
        }
        accepted.carrier.global_slot = 10;
        accepted.carrier.rate_clock_ms = 12_000;
        assert!(!accepted.is_schedule_control(&policy));
        accepted.carrier.global_slot = 12;
        assert!(accepted.is_schedule_control(&policy));
        accepted.carrier.payload_wire_bytes = u64::MAX;
        let limited = SchedulePolicy { flow_cap: Default::default(), ..policy };
        assert!(accepted.check_policy(&limited).is_err());
    }

    #[test]
    fn ordinary_exec_requires_both_the_physical_clock_and_a_later_control_slot() {
        let (_, activation) = crate::palw_gc2::minimal_activation_v1::fixture();
        let policy = SchedulePolicy {
            permit_lifetime_slots: 3,
            exec_slot_mask: (1 << 8) | (1 << 9) | (1 << 11) | (1 << 12),
            ..activation.schedule
        };
        let window = InclusionWindow { accepting_slot: 10, rate_clock_ms: 11_999 };
        assert_eq!(policy.control_slot(window.rate_clock_ms), Some(10));
        let anchor = 9_000;
        let rounds = policy.signing_rounds(policy.rate_clock.origin_ms(), anchor, window.rate_clock_ms, Some(7)).unwrap();
        assert_eq!(rounds, vec![8, 9]);
        for slot in rounds {
            assert!(window.permits_exec_candidate(slot, anchor, false, &policy));
        }
        assert!(window.permits_signing_slot(11, policy.permit_lifetime_slots));
        assert!(!window.permits_exec_candidate(11, 11_999, false, &policy));
        assert!(!window.permits_exec_candidate(9, 8_999, false, &policy));
        assert!(!window.permits_exec_candidate(8, 12_000, false, &policy));
        let expired = InclusionWindow { rate_clock_ms: 12_000, ..window };
        assert!(!expired.permits_exec_candidate(8, anchor, false, &policy));
    }

    #[test]
    fn annex_exec_can_sign_now_but_cannot_merge_into_an_earlier_control_slot() {
        let (_, activation) = crate::palw_gc2::minimal_activation_v1::fixture();
        let policy = SchedulePolicy { permit_lifetime_slots: 2, exec_slot_mask: 1 << 11, ..activation.schedule };
        let window = InclusionWindow { accepting_slot: 10, rate_clock_ms: 11_999 };
        assert!(window.permits_exec_candidate(11, window.rate_clock_ms, true, &policy));
        assert!(!window.admits_merged_slot(11, &policy));
        assert!(!window.permits_exec_candidate(11, 11_998, true, &policy));
        assert!(!window.permits_exec_candidate(10, window.rate_clock_ms, true, &policy));
        let next = InclusionWindow { accepting_slot: 12, rate_clock_ms: 12_000 };
        assert!(next.admits_merged_slot(11, &policy));
    }

    #[test]
    fn a_delayed_carrier_can_only_freeze_future_slots() {
        let carrier = UnifiedCarrierV1 {
            version: 1, network_id: [1; 32], policy_generation: 1, global_slot: 10,
            carrier_kind: UnifiedCarrierKindV1::CourtOnlyCarrier, header_id: [2; 32],
            rate_clock_ms: 12_000, payload_wire_bytes: 0, payload_flow: Default::default(),
        };
        assert!(GlobalPermitBookV1::check_carrier_window(&carrier, UAI1_CARRIER_SLOT_MS_V1, 2, &Default::default()).is_ok());
        assert!(!future_schedule(11, &carrier, 1));
        assert!(!future_schedule(12, &carrier, 1));
        assert!(future_schedule(13, &carrier, 1));
        assert!(future_schedule(12, &UnifiedCarrierV1 { rate_clock_ms: 11_999, ..carrier }, 1));
        assert!(!future_schedule(13, &carrier, 3));
        assert!(!future_schedule(14, &carrier, 3));
        assert!(future_schedule(15, &carrier, 3));
        let current = UnifiedCarrierV1 { rate_clock_ms: 10_000, ..carrier };
        assert!(!future_schedule(11, &current, 0));
        assert!(future_schedule(12, &current, 0));
        assert!(!future_schedule(u64::MAX, &carrier, u64::MAX));
    }

    #[test]
    fn publication_follows_freeze_and_preserves_lead_at_inclusion() {
        let timing = PublicationTiming { freeze_signed_slot: 12, publication_signed_slot: 13, publication_clock_slot: 15 };
        assert!(timing.admits(20, 5));
        let immediate = PublicationTiming { publication_clock_slot: 13, ..timing };
        assert!(!immediate.admits(13, 0));
        assert!(immediate.admits(14, 0));
        assert!(!timing.admits(19, 5));
        assert!(!(PublicationTiming { freeze_signed_slot: 13, ..timing }).admits(20, 5));
        assert!(!(PublicationTiming { publication_signed_slot: 16, ..timing }).admits(20, 5));
        assert!(!(PublicationTiming { publication_clock_slot: u64::MAX, ..timing }).admits(u64::MAX, 1));
    }

    #[test]
    fn transaction_spend_matches_the_planned_permit_at_its_anchor() {
        let id = Hash64::from_u64_word;
        let producer = PalwBondKeyV2(crate::tx::TransactionOutpoint::new(id(1), 0));
        let freeze = ScheduleFreeze {
            network: id(2), carrier_network: [3; 32], policy_generation: 1, generation: 4, round: 5,
            roster: id(6), purpose_domain: id(7), credit_set: id(8), reservation: id(9), allocation_policy: id(10),
            first_slot: 20, end_slot_exclusive: 30,
        };
        let spend = ScheduledSpend {
            work: id(11), producer, slot: 21, schedule_id: freeze.schedule_id(id(18), &[20; 32], id(24)), signed_anchor: id(13),
            signed_round: 18, permit_index: 2, header: [14; 32], purpose: ExecPurpose::Transactions,
        };
        let receipt = VerifiedScheduleSpend {
            timing: PublicationTiming { freeze_signed_slot: 12, publication_signed_slot: 14, publication_clock_slot: 15 }, schedule_id: spend.schedule_id, freeze: freeze.clone(), selected_parent: id(16),
            certificate_block: id(17), freeze_block: id(18), certificate_id: id(19), seed: ScheduleSeed::fixture(id(16), spend.signed_anchor, &freeze, id(18), id(17), id(19), [20; 32]), allocation_root: id(24), spend: spend.clone(),
        };
        let plan = PlannedPermit {
            seed: receipt.seed, allocation_root: receipt.allocation_root, schedule_id: spend.schedule_id, timing: receipt.timing, certificate_id: receipt.certificate_id,
            certificate_block: receipt.certificate_block, selected_parent: receipt.selected_parent,
            template_anchor: spend.signed_anchor, signed_round: spend.signed_round, slot: spend.slot, index: spend.permit_index,
            work: spend.work, hold: CreditHold { freeze, freeze_block: receipt.freeze_block, purpose: spend.purpose }, producer,
        };
        assert!(plan.matches_receipt(&receipt));
        let marker = plan.tx_binding().unwrap().marker();
        assert_eq!(marker, spend.tx_binding().unwrap().marker());
        assert_ne!(marker, ScheduledSpend { slot: spend.slot + 1, ..spend.clone() }.tx_binding().unwrap().marker());
        assert_ne!(marker, ScheduledSpend { work: id(26), ..spend.clone() }.tx_binding().unwrap().marker());
        assert_ne!(marker, ScheduledSpend { schedule_id: id(26), ..spend.clone() }.tx_binding().unwrap().marker());
        assert!(ScheduledSpend { purpose: ExecPurpose::Slice, ..spend.clone() }.tx_binding().is_none());
        assert_eq!(receipt.seed.for_publication(id(16), id(13), &receipt.freeze, id(18), id(17), id(19)), Some(&[20; 32]));
        assert!(receipt.seed.for_publication(id(16), id(13), &receipt.freeze, id(26), id(17), id(19)).is_none());
        assert!(receipt.seed.for_publication(id(16), id(13), &receipt.freeze, id(18), id(26), id(19)).is_none());
        assert!(receipt.seed.for_publication(id(16), id(13), &receipt.freeze, id(18), id(17), id(26)).is_none());
        assert!(receipt.seed.for_publication(id(26), id(13), &receipt.freeze, id(18), id(17), id(19)).is_none());
        assert!(receipt.seed.for_publication(id(16), id(26), &receipt.freeze, id(18), id(17), id(19)).is_none());
        assert_ne!(plan.schedule_id, receipt.freeze.schedule_id(receipt.freeze_block, &[21; 32], receipt.allocation_root));
        assert_ne!(plan.schedule_id, receipt.freeze.schedule_id(receipt.freeze_block, &[20; 32], id(25)));
        assert_ne!(plan.schedule_id, receipt.freeze.schedule_id(id(26), &[20; 32], receipt.allocation_root));
        assert!(!PlannedPermit { allocation_root: id(25), ..plan.clone() }.matches_receipt(&receipt));
        assert!(!PlannedPermit { index: 3, ..plan.clone() }.matches_receipt(&receipt));
        assert!(!PlannedPermit { certificate_block: id(99), ..plan.clone() }.matches_receipt(&receipt));
        assert!(!PlannedPermit { selected_parent: spend.signed_anchor, ..plan.clone() }.matches_receipt(&receipt));
        let mut slice_plan=plan.clone();
        let mut slice_spend=spend.clone();
        slice_plan.index=0;
        slice_spend.permit_index=0;
        let tx_at_zero=slice_plan.tx_binding().unwrap().marker();
        slice_plan.hold.purpose=ExecPurpose::Slice;
        slice_spend.purpose=ExecPurpose::Slice;
        assert!(slice_plan.tx_binding().is_none() && slice_spend.tx_binding().is_none());
        assert_eq!(slice_plan.slice_marker(),slice_spend.slice_marker());
        assert_ne!(slice_plan.slice_marker().unwrap(),tx_at_zero);
        slice_spend.signed_anchor=id(64);
        assert_ne!(slice_plan.slice_marker(),slice_spend.slice_marker());
        slice_spend.permit_index=1;
        assert!(slice_spend.slice_marker().is_none());
        let mut other = plan;
        other.hold.freeze.credit_set = id(99);
        assert!(!other.matches_receipt(&receipt));
    }
}

/// Read the authenticated cursor coordinates without exposing its private codec.
pub(super) fn retained_cursor_clock(bytes: &[u8]) -> std::io::Result<Option<(Hash64, u64)>> {
    let (_, row) = decode_carrier_cursor(bytes)?;
    Ok(row.map(|r| (r.block, r.clock_ms)))
}
