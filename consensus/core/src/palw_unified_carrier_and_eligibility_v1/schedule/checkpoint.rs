//! Bounded selected-state openings for original SCHEDULE qualification and
//! publication. Checkpoints hold results of native verification. The roster,
//! credit inventory, awards and reservation remain in their original rows.
use super::{PublicationTiming, PublishedSchedule, ScheduleBatch, SchedulePlan, SchedulePolicy, SchedulePreparation, ScheduleSeed};
use crate::{
    Hash64,
    api::ConsensusApi,
    palw_state_v2::{
        PalwChainStateV2,
        exec_carrier::{AcceptedCarrier, CreditHold},
    },
    palw_tb1::{
        bootstrap::Tb1BootstrapPlan,
        qualification::{Tb1Qualification, Tb1Roster},
    },
};
use borsh::{BorshDeserialize, BorshSerialize};
use std::io;

pub(crate) const CUT: &[u8] = b"SCHEDULE/qualification/1/";
pub(crate) const PUBLICATION: &[u8] = b"SCHEDULE/publication/1/";
/// Fixed metadata for both rows and their keys. The signed freeze and release
/// packet maxima are charged separately to the same retention phase.
pub const CHECKPOINT_STOCK: u64 = 2048;

fn invalid(msg: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub(crate) struct Cut {
    pub anchor: Hash64,
    pub assignment: Hash64,
    pub freeze: Hash64,
    pub round_ref: Hash64,
    pub qual: [u8; 64],
    pub freeze_id: Hash64,
    pub dealers: u8,
    pub generation: u64,
    pub round: u64,
    pub freeze_slot: u64,
    pub freeze_blue: u64,
    pub evidence_end: u64,
    pub deadline: u64,
    pub release_from: u64,
    pub release_end: u64,
    pub limits: super::ScheduleLimits,
}

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub(crate) struct Publication {
    pub round_ref: Hash64,
    pub generation: u64,
    pub round: u64,
    pub block: Hash64,
    pub blue: u64,
    pub marker: Hash64,
    pub seed: [u8; 32],
    pub publication_slot: u64,
    pub clock_slot: u64,
    pub stable_at: u64,
    pub accepted_at: u64,
    pub stable_source: [Hash64; 3],
    pub release_source: [Hash64; 3],
    pub stable_packet: Vec<u8>,
    pub release_packet: Vec<u8>,
}

/// Only the selected native verification below can create a fold input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedCheckpoint {
    row: Vec<u8>,
    key: Vec<u8>,
    parent: Hash64,
    block: Option<Hash64>,
}
crate::palw_native_resource_v1::native_struct!(VerifiedCheckpoint; row, key, parent, block);

fn cut_key(round_ref: Hash64) -> Vec<u8> {
    [CUT, round_ref.as_byte_slice()].concat()
}
fn publication_key(generation: u64, round: u64) -> Vec<u8> {
    [PUBLICATION, &generation.to_be_bytes(), &round.to_be_bytes()].concat()
}
impl VerifiedCheckpoint {
    pub(crate) fn record(&self, parent: Hash64, block: Hash64) -> Option<(&[u8], &[u8])> {
        (self.parent == parent && self.block.is_none_or(|at| at == block)).then_some((&self.key, &self.row))
    }
}

impl PalwChainStateV2 {
    fn schedule_row<T: BorshDeserialize>(&self, key: Vec<u8>) -> io::Result<Option<T>> {
        self.kernel_route_state_v1()
            .and_then(|r| r.aux.get(&(crate::palw_state_v2::qf1_terminal_court::TABLE, key)))
            .map(|raw| borsh::from_slice(raw))
            .transpose()
    }
    pub(crate) fn schedule_cut(&self, round_ref: Hash64) -> io::Result<Option<Cut>> {
        let row: Option<Cut> = self.schedule_row(cut_key(round_ref))?;
        if row.is_some_and(|c| c.round_ref != round_ref) {
            return Err(invalid("SCHEDULE qualification index mismatch"));
        }
        Ok(row)
    }
    pub(crate) fn schedule_publication(&self, generation: u64, round: u64) -> io::Result<Option<Publication>> {
        let row: Option<Publication> = self.schedule_row(publication_key(generation, round))?;
        if row.as_ref().is_some_and(|p| (p.generation, p.round) != (generation, round)) {
            return Err(invalid("SCHEDULE publication index mismatch"));
        }
        Ok(row)
    }
    pub fn schedule_certificate_block(&self, generation: u64, round: u64) -> io::Result<Option<Hash64>> {
        Ok(self.schedule_publication(generation, round)?.map(|p| p.block))
    }
}

impl SchedulePlan {
    /// Called on the first child of the reservation, while all original credit
    /// holds and the original duty are still present in the selected parent.
    pub fn checked_cut(&self, native: &dyn ConsensusApi, state: &PalwChainStateV2, block: Hash64) -> io::Result<VerifiedCheckpoint> {
        let round = self.round();
        let round_ref = round.round_ref();
        let bytes = round_ref.as_bytes();
        let coordinates = Tb1BootstrapPlan::coordinates();
        // Build the borrowed roster from the four immutable duty bindings.
        // Reopen the exact paid enrollment when the immutable selected
        // projection survives. Legacy and unscored plans verify in full.
        let _operation = crate::pq_accounts::auth_limits::rechecks::operation();
        let keys = self.retained_keys(state)?;
        let roster = Tb1Roster { coordinates: &coordinates, holder_keys: &keys, f: 1 };
        let verified = self.prepare_branch(native, block, state, roster, &bytes, true)?;
        let freeze = &verified.freeze;
        let inventory = state.frozen_exec_inventory(freeze, block)?.ok_or_else(|| invalid("missing SCHEDULE cut inventory"))?;
        for (&work, &purpose) in &inventory.credits {
            let hold = CreditHold { freeze: freeze.clone(), freeze_block: block, purpose };
            if state.exec_credit_hold(work) != Some(hold)
                || state.schedule_credit_owner(work, purpose, freeze.allocation_policy).is_none()
            {
                return Err(invalid("SCHEDULE cut lacks original funded credit hold"));
            }
        }
        let point =
            state.last_point().filter(|p| p.block == block).ok_or_else(|| invalid("SCHEDULE qualification outside freeze state"))?;
        let q = verified.qualification();
        let cut = Cut {
            anchor: verified.plan_anchor.ok_or_else(|| invalid("SCHEDULE qualification lacks approved plan"))?,
            assignment: self.assignment(),
            freeze: block,
            round_ref,
            qual: q.root(),
            freeze_id: freeze.tb1_freeze_id(round_ref, &q.root(), block),
            dealers: q.dealers().iter().fold(0, |bits, &i| bits | (1 << i)),
            generation: round.generation,
            round: round.round,
            freeze_slot: state.exec_slot_cursor().ok_or_else(|| invalid("missing freeze clock"))?,
            freeze_blue: point.blue_score,
            evidence_end: self.evidence_until_exclusive_daa(),
            deadline: self.timing().ready_through,
            release_from: self.timing().release_from,
            release_end: self.timing().deadline_exclusive,
            limits: self.limits(),
        };
        Ok(VerifiedCheckpoint { key: cut_key(round_ref), row: borsh::to_vec(&cut)?, parent: block, block: None })
    }

    pub fn retained_keys(&self, state: &PalwChainStateV2) -> io::Result<[libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey; 4]> {
        use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
        let mut keys = Vec::with_capacity(4);
        for seat in 0..4 {
            let row = state
                .tb1_common_duty_keys(self.assignment(), seat)?
                .ok_or_else(|| invalid("missing retained SCHEDULE signing key"))?;
            keys.push(MLDSA87VerificationKey::new(row.signing_key));
        }
        keys.try_into().map_err(|_| invalid("incomplete retained SCHEDULE roster"))
    }

    pub fn retained_preparation<'a>(
        &self,
        state: &PalwChainStateV2,
        roster: Tb1Roster<'a>,
        raw: &'a [u8; 64],
    ) -> io::Result<Option<SchedulePreparation<'a>>> {
        let round = self.round();
        let Some(cut) = state.schedule_cut(round.round_ref())? else { return Ok(None) };
        let Some((at, freeze)) = state.schedule_evidence_freeze(round.generation, round.round)? else {
            return Err(invalid("missing retained SCHEDULE freeze"));
        };
        if cut.anchor != self.approved_anchor()
            || cut.assignment != self.assignment()
            || cut.deadline != self.timing().ready_through
            || at != cut.freeze
            || *raw != cut.round_ref.as_bytes()
            || round.roster.as_bytes() != roster.root().map_err(|_| invalid("invalid retained roster"))?
            || freeze.tb1_freeze_id(cut.round_ref, &cut.qual, at) != cut.freeze_id
        {
            return Err(invalid("retained SCHEDULE cut differs from plan"));
        }
        let qualification = Tb1Qualification::from_schedule_checkpoint(roster, raw, &cut)?;
        Ok(Some(SchedulePreparation {
            freeze,
            freeze_block: at,
            qualification,
            needs_approved_plan: true,
            plan_anchor: Some(cut.anchor),
        }))
    }
}

impl ScheduleBatch<'_> {
    pub fn checked_publication(
        &self,
        native: &dyn ConsensusApi,
        state: &PalwChainStateV2,
        policy: &SchedulePolicy,
        prepared: &SchedulePreparation<'_>,
        limits: crate::palw_tb1::publication::PublicationLimits,
        publication: &AcceptedCarrier,
    ) -> io::Result<VerifiedCheckpoint> {
        let block = publication.block();
        if !publication.is_schedule_control(policy) || prepared.plan_anchor != Some(policy.plan_anchor) {
            return Err(invalid("SCHEDULE checkpoint requires the original control carrier"));
        }
        let round = self.freeze.tb1_round_ref(self.suite, self.timing.commitment()?);
        let cut = state.schedule_cut(round)?.ok_or_else(|| invalid("missing SCHEDULE cut for publication"))?;
        let seed = self.published_seed(native, block, block, block, prepared, limits)?;
        let window = publication.inclusion_window();
        let clock_slot = window.rate_clock_ms / crate::palw_unified_carrier_and_eligibility_v1::UAI1_CARRIER_SLOT_MS_V1;
        let timing = PublicationTiming {
            freeze_signed_slot: cut.freeze_slot,
            publication_signed_slot: window.accepting_slot,
            publication_clock_slot: clock_slot,
        };
        if !timing.admits(self.freeze.first_slot, policy.publication_lead_slots)
            || policy.selected_market_calendar(state)? && !state.tb1_effective_schedule(policy)?.market_publication_fits(timing, self.freeze.first_slot)
            || cut.qual != seed.reconstructed.qualification
            || cut.freeze_id != seed.reconstructed.freeze_id
        {
            return Err(invalid("SCHEDULE publication differs from original cut or clock"));
        }
        let header = native.get_header(block).map_err(io::Error::other)?;
        if crate::hashing::header::hash(&header) != block {
            return Err(invalid("SCHEDULE certificate header differs"));
        }
        let (_, stable_packet) =
            super::accepted_publication(native, self.stability.carrier, self.stability.accepted_in, self.stability.transaction)?;
        let (_, release_packet) = super::accepted_publication(native, self.carrier, self.accepting, self.batch_tx)?;
        let p = Publication {
            round_ref: round,
            generation: cut.generation,
            round: cut.round,
            block,
            stable_source: [self.stability.carrier, self.stability.accepted_in, self.stability.transaction],
            release_source: [self.carrier, self.accepting, self.batch_tx],
            stable_packet,
            release_packet,
            stable_at: native.get_header_blue_score(self.stability.accepted_in).map_err(io::Error::other)?,
            accepted_at: native.get_header_blue_score(self.accepting).map_err(io::Error::other)?,
            blue: header.blue_score,
            marker: seed.certificate_id(),
            seed: seed.reconstructed.bytes,
            publication_slot: window.accepting_slot,
            clock_slot,
        };
        p.checked_window(self.freeze, &cut, policy.publication_lead_slots)?;
        Ok(VerifiedCheckpoint {
            key: publication_key(cut.generation, cut.round),
            row: borsh::to_vec(&p)?,
            parent: state.last_point().ok_or_else(|| invalid("missing SCHEDULE publication parent"))?.block,
            block: Some(block),
        })
    }
}

impl PublishedSchedule {
    pub fn from_selected_checkpoint(
        native: &dyn ConsensusApi,
        state: &PalwChainStateV2,
        policy: &SchedulePolicy,
        parent: Hash64,
        anchor: Hash64,
        freeze_block: Hash64,
        certificate: Hash64,
        generation: u64,
        round: u64,
    ) -> io::Result<Option<Self>> {
        let Some(p) = state.schedule_publication(generation, round)? else { return Ok(None) };
        if p.block != certificate {
            return Ok(None);
        }
        let cut = state.schedule_cut(p.round_ref)?.ok_or_else(|| invalid("publication has no original SCHEDULE qualification"))?;
        let (at, freeze) =
            state.schedule_evidence_freeze(generation, round)?.ok_or_else(|| invalid("missing SCHEDULE reservation"))?;
        if state.last_point().is_none_or(|pt| pt.block != parent || pt.blue_score < p.blue)
            || cut.freeze != at
            || at != freeze_block
            || cut.anchor != policy.plan_anchor
            || cut.freeze_id != freeze.tb1_freeze_id(p.round_ref, &cut.qual, at)
            || freeze.purpose_domain != policy.purpose_domain
            || freeze.policy_generation != policy.generation
            || freeze.carrier_network != policy.carrier_network
            || freeze.allocation_policy != policy.allocation_policy
            || !super::allocation::supported(policy.allocation_policy)
        {
            return Err(invalid("retained SCHEDULE receipt differs from the selected profile"));
        }
        // The retained row proves this certificate is on this prefix, even when
        // historical reachability for the certificate has already been pruned.
        if anchor != parent
            && (!native.is_chain_ancestor_of(anchor, parent).map_err(io::Error::other)?
                || native.get_header_blue_score(anchor).map_err(io::Error::other)? < p.blue)
        {
            return Err(invalid("certificate outside signed anchor"));
        }
        let timing = p.verify_opening(
            state.kernel_route_state_v1().ok_or_else(|| invalid("missing SCHEDULE route"))?,
            &freeze,
            &cut,
            policy.publication_lead_slots,
        )?;
        let seed = ScheduleSeed {
            reconstructed: super::ReconstructedSeed {
                round: p.round_ref,
                freeze_id: cut.freeze_id,
                qualification: cut.qual,
                bytes: p.seed,
            },
            selected_parent: parent,
            signed_anchor: anchor,
            certificate_block: certificate,
            certificate_id: p.marker,
        };
        Self::from_inventory(state, policy, freeze, freeze_block, seed, timing).map(Some)
    }
}

impl Publication {
    pub(crate) fn checked_window(
        &self,
        freeze: &super::ScheduleFreeze,
        cut: &Cut,
        lead: u64,
    ) -> io::Result<PublicationTiming> {
        let p = self;
        let timing = PublicationTiming {
            freeze_signed_slot: cut.freeze_slot,
            publication_signed_slot: p.publication_slot,
            publication_clock_slot: p.clock_slot,
        };
        if !timing.admits(freeze.first_slot, lead)
            || (p.generation, p.round) != (cut.generation, cut.round)
            || (p.generation, p.round) != (freeze.generation, freeze.round)
            || p.round_ref != cut.round_ref
            || p.blue <= cut.freeze_blue
            || p.block == cut.freeze
            || p.stable_at <= cut.freeze_blue
            || p.stable_at >= cut.release_from
            || !(cut.release_from..cut.release_end).contains(&p.accepted_at)
            || !(cut.release_from..cut.release_end).contains(&p.blue)
            || p.accepted_at >= p.blue
            || p.stable_packet.len() != 72 + 3 * crate::palw_tb1::short_freeze::VOTE_BYTES
            || !p.stable_packet.starts_with(super::SCHEDULE_FREEZE_TAG)
            || p.release_packet.len() > 20_472
            || !p.release_packet.starts_with(b"TB1REL01")
        {
            return Err(invalid("retained SCHEDULE publication differs from its round, clock or packet bounds"));
        }
        Ok(timing)
    }

    pub(crate) fn verify_opening(
        &self,
        route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
        freeze: &super::ScheduleFreeze,
        cut: &Cut,
        lead: u64,
    ) -> io::Result<PublicationTiming> {
        // A retained publication reopens both packets as one operation.
        // Nested reads keep the caller's subtotal.
        let _operation = crate::pq_accounts::auth_limits::rechecks::operation();
        let timing = self.checked_window(freeze, cut, lead)?;
        let p = self;
        let mut keys = Vec::with_capacity(4);
        for seat in 0..4 {
            use crate::palw_state_v2::qf1_terminal_court::{TABLE, common_keys_row};
            let binding: crate::palw_tb1::common_keys::CommonDutyKeyBinding = route
                .aux_row(TABLE, &common_keys_row(cut.assignment, seat))
                .ok_or_else(|| invalid("missing original common duty key"))?;
            if binding.assignment != cut.assignment || binding.seat != seat || binding.network != freeze.network {
                return Err(invalid("wrong retained duty key index"));
            }
            keys.push(libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey::new(binding.signing_key));
        }
        let keys: super::FreezeKeys = keys.try_into().map_err(|_| invalid("missing original SCHEDULE roster"))?;
        let coords = Tb1BootstrapPlan::coordinates();
        let roster = Tb1Roster { coordinates: &coords, holder_keys: &keys, f: 1 };
        if roster.root().map_err(|_| invalid("invalid retained SCHEDULE roster"))? != freeze.roster.as_bytes() {
            return Err(invalid("retained common keys differ from frozen SCHEDULE roster"));
        }
        super::verify_schedule_freeze_packet(&keys, cut.freeze_id, &p.stable_packet)?;
        let round_ref = p.round_ref.as_bytes();
        let q = Tb1Qualification::from_schedule_checkpoint(roster, &round_ref, cut)?;
        use crate::palw_tb1::releases::{Tb1ReleaseContext, Tb1ReleaseCut};
        let context = Tb1ReleaseContext { round_ref: &round_ref, qual_root: cut.qual, freeze_id: cut.freeze_id.as_bytes() };
        let window = Tb1ReleaseCut {
            context,
            closed_at: cut.freeze_blue,
            stable_at: p.stable_at,
            release_from: cut.release_from,
            deadline_exclusive: cut.release_end,
            certificate_at: p.blue,
        };
        let (marker, actual_seed) =
            super::reconstruct_release(&window, &q, &p.release_packet, p.release_source[2], p.accepted_at, cut.limits.publication())?;
        if marker != p.marker.as_bytes() || actual_seed != p.seed {
            return Err(invalid("retained SCHEDULE certificate or seed mismatch"));
        }
        Ok(timing)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retained_filing_and_publication_are_bound_to_their_native_branch() {
        let hash = Hash64::from_u64_word;
        let update = VerifiedCheckpoint { key: publication_key(8, 2), row: vec![16], parent: hash(1), block: Some(hash(2)) };
        assert!(update.record(hash(1), hash(2)).is_some());
        assert!(update.record(hash(9), hash(2)).is_none());
        assert!(update.record(hash(1), hash(8)).is_none());
        let original = VerifiedCheckpoint { key: cut_key(hash(4)), row: vec![1], parent: hash(3), block: None };
        assert!(original.record(hash(3), hash(5)).is_some());
        assert!(original.record(hash(8), hash(5)).is_none());
    }
}
