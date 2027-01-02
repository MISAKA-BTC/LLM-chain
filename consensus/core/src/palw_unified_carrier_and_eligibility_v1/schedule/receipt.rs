//! Read an RFC-0014 §3.1 ranked allocation from its certified branch.
use super::{
    ExecPurpose, PublicationTiming, ScheduleAuthority, ScheduleBatch, ScheduleFreeze, SchedulePolicy, SchedulePreparation,
    ScheduleSeed, ScheduledSpend, VerifiedScheduleSpend, allocation::EligibleSlots,
};
use crate::{
    Hash64,
    api::ConsensusApi,
    palw_state_v2::{
        PalwBondKeyV2, PalwChainStateV2,
        exec_carrier::{CreditHold, LookupError, PlannedPermit},
    },
    palw_tb1::publication::PublicationLimits,
};
use std::{collections::BTreeMap, io};

/// Constructed only by replaying the accepted batch and reading its frozen
/// inventory. The original award determines the producer for each credit.
pub struct PublishedSchedule {
    seed: ScheduleSeed,
    freeze: ScheduleFreeze,
    freeze_block: Hash64,
    timing: PublicationTiming,
    policy: SchedulePolicy,
    allocation_root: Hash64,
    schedule_id: Hash64,
    assignments: BTreeMap<u64, (Hash64, ExecPurpose, PalwBondKeyV2)>,
}

impl ScheduleBatch<'_> {
    /// The selected native carrier authority supplies the publication clock. The
    /// freeze slot is already in the journaled post-freeze state. Call this
    /// entry point only for a profile selecting the ranked allocation policy.
    #[allow(clippy::too_many_arguments)]
    pub fn published_schedule(
        &self,
        native: &dyn ConsensusApi,
        parent: Hash64,
        anchor: Hash64,
        certificate_block: Hash64,
        prepared: &SchedulePreparation<'_>,
        limits: PublicationLimits,
        freeze_state: &PalwChainStateV2,
        policy: &SchedulePolicy,
        publication: &crate::palw_state_v2::exec_carrier::AcceptedCarrier,
    ) -> io::Result<PublishedSchedule> {
        if publication.block() != certificate_block || !publication.is_schedule_control(policy) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "SCHEDULE publication requires a verified control carrier"));
        }
        self.published_at_window(
            native,
            parent,
            anchor,
            certificate_block,
            prepared,
            limits,
            freeze_state,
            policy,
            publication.inclusion_window(),
        )
    }

    /// Reopen the clock recorded by the same native transition on restart
    /// or IBD. Authenticate its elapsed time again at the certificate parent.
    #[allow(clippy::too_many_arguments)]
    pub fn read_published_schedule(
        &self,
        native: &dyn ConsensusApi,
        parent: Hash64,
        anchor: Hash64,
        certificate_block: Hash64,
        prepared: &SchedulePreparation<'_>,
        limits: PublicationLimits,
        freeze_state: &PalwChainStateV2,
        policy: &SchedulePolicy,
        certificate_state: &PalwChainStateV2,
    ) -> io::Result<PublishedSchedule> {
        let clock = certificate_state
            .publication_window(certificate_block)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "missing admitted SCHEDULE control clock"))?;
        let parent_block = native.get_selected_parent_hash(certificate_block).map_err(io::Error::other)?;
        let daa = native.get_header(certificate_block).map_err(io::Error::other)?.daa_score;
        let elapsed = native.palw_schedule_rate_clock_ms(parent_block, daa).map_err(|err| io::Error::other(format!("{err:?}")))?;
        if elapsed != Some(clock.rate_clock_ms) || !clock.permits_signing_slot(clock.accepting_slot, policy.permit_lifetime_slots) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "SCHEDULE publication clock differs from selected parent"));
        }
        self.published_at_window(native, parent, anchor, certificate_block, prepared, limits, freeze_state, policy, clock)
    }

    #[allow(clippy::too_many_arguments)]
    fn published_at_window(
        &self,
        native: &dyn ConsensusApi,
        parent: Hash64,
        anchor: Hash64,
        certificate_block: Hash64,
        prepared: &SchedulePreparation<'_>,
        limits: PublicationLimits,
        freeze_state: &PalwChainStateV2,
        policy: &SchedulePolicy,
        clock: crate::palw_state_v2::exec_carrier::InclusionWindow,
    ) -> io::Result<PublishedSchedule> {
        let invalid = |msg| io::Error::new(io::ErrorKind::InvalidData, msg);
        let point = freeze_state.last_point().ok_or_else(|| invalid("missing SCHEDULE freeze state"))?;
        let freeze = self.freeze;
        let header = native.get_header(certificate_block).map_err(io::Error::other)?;
        if prepared.plan_anchor != Some(policy.plan_anchor)
            || point.block != self.freeze_block
            || point.daa_score < policy.activation_daa
            || freeze.policy_generation != policy.generation
            || freeze.carrier_network != policy.carrier_network
            || !super::allocation::supported(policy.allocation_policy)
            || freeze.allocation_policy != policy.allocation_policy
            || freeze.purpose_domain != policy.purpose_domain
            || crate::hashing::header::hash(&header) != certificate_block
        {
            return Err(invalid("SCHEDULE freeze or publication carrier differs from policy"));
        }
        let timing = PublicationTiming {
            freeze_signed_slot: freeze_state.exec_slot_cursor().ok_or_else(|| invalid("missing SCHEDULE freeze slot"))?,
            publication_signed_slot: clock.accepting_slot,
            publication_clock_slot: clock.rate_clock_ms / crate::palw_unified_carrier_and_eligibility_v1::UAI1_CARRIER_SLOT_MS_V1,
        };
        if !timing.admits(freeze.first_slot, policy.publication_lead_slots) {
            return Err(invalid("publication is too late for the frozen future slots"));
        }
        let seed = self.published_seed(native, parent, anchor, certificate_block, prepared, limits)?;
        let inventory = freeze_state
            .frozen_exec_inventory(freeze, self.freeze_block)?
            .ok_or_else(|| invalid("missing SCHEDULE frozen inventory"))?;
        for (&work, &purpose) in &inventory.credits {
            let hold = CreditHold { freeze: freeze.clone(), freeze_block: self.freeze_block, purpose };
            if freeze_state.exec_credit_hold(work).as_ref() != Some(&hold) {
                return Err(invalid("credit hold differs from the frozen SCHEDULE inventory"));
            }
        }
        PublishedSchedule::from_inventory(freeze_state, policy, freeze.clone(), self.freeze_block, seed, timing)
    }
}

impl PublishedSchedule {
    pub(super) fn from_inventory(
        freeze_state: &PalwChainStateV2,
        policy: &SchedulePolicy,
        freeze: ScheduleFreeze,
        freeze_block: Hash64,
        seed: ScheduleSeed,
        timing: PublicationTiming,
    ) -> io::Result<Self> {
        let invalid = |msg| io::Error::new(io::ErrorKind::InvalidData, msg);
        let inventory = freeze_state
            .frozen_exec_inventory(&freeze, freeze_block)?
            .ok_or_else(|| invalid("SCHEDULE reservation has no frozen calendar"))?;
        if inventory.credits.is_empty()
            || inventory.credits.len() > policy.max_reservation_changes as usize
            || crate::palw_state_v2::exec_carrier::credit_set_for(freeze.allocation_policy, &inventory.credits) != freeze.credit_set
        {
            return Err(invalid("SCHEDULE credit inventory differs from the freeze"));
        }
        if policy.selected_market_calendar(freeze_state)?
            && (!freeze_state.tb1_effective_schedule(policy)?.market_publication_fits(timing, freeze.first_slot)
                || !policy.market_inventory_fits(inventory.credits.len(), &inventory.eligible_slots))
        {
            return Err(invalid("SCHEDULE violates the selected market calendar"));
        }
        let slots =
            EligibleSlots::new(&inventory.eligible_slots, freeze.first_slot..freeze.end_slot_exclusive, policy.max_schedule_slots)
                .ok_or_else(|| invalid("invalid fixed SCHEDULE slots"))?;
        let opened = &seed.reconstructed;
        let (assigned, allocation_root) = slots
            .allocate_for(policy.allocation_policy, opened.round, opened.freeze_id, &opened.bytes, &inventory.credits)
            .ok_or_else(|| invalid("SCHEDULE inventory exceeds eligible slots"))?;
        let mut assignments = BTreeMap::new();
        for (slot, (work, purpose)) in assigned {
            let miner = freeze_state
                .schedule_credit_owner(work, purpose, freeze.allocation_policy)
                .ok_or_else(|| invalid("SCHEDULE credit lacks its original award"))?;
            assignments.insert(slot, (work, purpose, miner));
        }
        Ok(PublishedSchedule {
            seed,
            freeze: freeze.clone(),
            freeze_block,
            timing,
            policy: *policy,
            schedule_id: freeze.schedule_id(freeze_block, &opened.bytes, allocation_root),
            allocation_root,
            assignments,
        })
    }
}

/// Native decoding must authenticate the network-specific mapping between the
/// signed lane coordinates and the global slot, including for EXEC_SLICE.
pub trait ScheduleSlotAuthority {
    fn permit_coordinates(&self, selected_parent: Hash64, signed_anchor: Hash64, signed_round: u64)
    -> Result<(u64, u16), LookupError>;
}

impl<T: ScheduleSlotAuthority> ScheduleAuthority for T {
    type Publication = PublishedSchedule;
    type Error = LookupError;

    fn verify_assignment(
        &self,
        parent: Hash64,
        anchor: Hash64,
        round: u64,
        certificate_block: Hash64,
        publication: &PublishedSchedule,
        policy: &SchedulePolicy,
    ) -> Result<Option<PlannedPermit>, LookupError> {
        let p = publication;
        p.check_context(parent, anchor, certificate_block)?;
        if policy != &p.policy {
            return Err(LookupError::Invalid("SCHEDULE authority differs from template policy"));
        }
        let (slot, index) = self.permit_coordinates(parent, anchor, round)?;
        let Some(&(work, purpose, producer)) = p.assignments.get(&slot) else { return Ok(None) };
        Ok(Some(PlannedPermit {
            seed: p.seed,
            allocation_root: p.allocation_root,
            schedule_id: p.schedule_id,
            timing: p.timing,
            certificate_id: p.seed.certificate_id(),
            certificate_block,
            selected_parent: parent,
            template_anchor: anchor,
            signed_round: round,
            slot,
            index,
            work,
            producer,
            hold: CreditHold { freeze: p.freeze.clone(), freeze_block: p.freeze_block, purpose },
        }))
    }

    fn verify_spend(
        &self,
        selected_parent: Hash64,
        certificate_block: Hash64,
        publication: &PublishedSchedule,
        spend: &ScheduledSpend,
    ) -> Result<VerifiedScheduleSpend, LookupError> {
        let p = publication;
        p.check_context(selected_parent, spend.signed_anchor, certificate_block)?;
        let coords = self.permit_coordinates(selected_parent, spend.signed_anchor, spend.signed_round)?;
        if coords != (spend.slot, spend.permit_index)
            || p.schedule_id != spend.schedule_id
            || p.assignments.get(&spend.slot) != Some(&(spend.work, spend.purpose, spend.producer))
        {
            return Err(LookupError::Invalid("EXEC spend differs from certified SCHEDULE assignment"));
        }
        Ok(VerifiedScheduleSpend {
            timing: p.timing,
            schedule_id: p.schedule_id,
            freeze: p.freeze.clone(),
            selected_parent,
            certificate_block,
            freeze_block: p.freeze_block,
            certificate_id: p.seed.certificate_id(),
            seed: p.seed,
            allocation_root: p.allocation_root,
            spend: spend.clone(),
        })
    }
}

impl PublishedSchedule {
    fn check_context(&self, parent: Hash64, anchor: Hash64, certificate_block: Hash64) -> Result<(), LookupError> {
        self.seed
            .for_publication(parent, anchor, &self.freeze, self.freeze_block, certificate_block, self.seed.certificate_id())
            .map(|_| ())
            .ok_or(LookupError::Invalid("SCHEDULE receipt outside the authenticated branch"))
    }

    pub fn schedule_id(&self) -> Hash64 {
        self.schedule_id
    }

    pub fn assignment_at(&self, slot: u64) -> Option<(Hash64, ExecPurpose, PalwBondKeyV2)> {
        self.assignments.get(&slot).copied()
    }
}
