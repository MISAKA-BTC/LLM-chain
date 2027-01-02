use super::{MAX_BATCH, TAG, VerifiedConflict, checked_transaction, signed_rows_match, verify_payload};
use crate::{Hash64, palw_state_v2::PalwChainStateV2, palw_tb1::release_batch_carrier};
use std::io;

/// Both filing and funding preview reconstruct the original duty from this
/// instance's selected branch. The packets carry no asserted roster or bond.
pub struct NativeEvidence<'a> {
    pub state: &'a PalwChainStateV2,
    pub native: &'a dyn crate::api::ConsensusApi,
    pub policy: Option<crate::palw_unified_carrier_and_eligibility_v1::schedule::SchedulePolicy>,
    pub parent: Hash64,
    pub daa: u64,
}

impl NativeEvidence<'_> {
    pub fn check(
        &self,
        payload: &[u8],
        mut state_at: impl FnMut(Hash64) -> io::Result<crate::palw_native_resource_v1::NativeChainStateV1>,
    ) -> io::Result<Option<(Hash64, u8)>> {
        use crate::palw_tb1::{bootstrap::Tb1BootstrapPlan, qualification::Tb1Roster, signatures::RELEASE_CONTEXT};
        use crate::palw_unified_carrier_and_eligibility_v1::schedule::SchedulePlan;
        let Some(batch) = payload.strip_prefix(TAG).filter(|batch| batch.starts_with(release_batch_carrier::TAG)) else {
            return verify_payload(self.state, self.parent, self.daa, payload);
        };
        let Some(policy) = self.policy.filter(|p| self.daa >= p.activation_daa) else { return Ok(None) };
        if self.state.last_point().is_none_or(|p| p.block != self.parent || p.daa_score > self.daa) {
            return Ok(None);
        }
        let Ok(rows) = release_batch_carrier::decode_bounded_rows(
            batch,
            2,
            MAX_BATCH,
            release_batch_carrier::TAG,
            release_batch_carrier::SIGNATURE_BYTES,
        ) else {
            return Ok(None);
        };
        let [left, right] = rows.as_slice() else { return Ok(None) };
        if left.context != right.context
            || left.holder_slot != right.holder_slot
            || left.shares == right.shares
            || !left.shares.iter().map(|s| s.0).eq(right.shares.iter().map(|s| s.0))
        {
            return Ok(None);
        }
        let signed_round = Hash64::from_bytes(left.context.round_ref.try_into().expect("bounded signed RoundRef"));
        if let Some(cut) = self.state.schedule_cut(signed_round)? {
            let seat = left.holder_slot as u8;
            let Some(duty) = self.state.tb1_common_service_duty(cut.assignment).map_err(io::Error::other)? else { return Ok(None) };
            let Some(binding) = self.state.tb1_common_duty_keys(cut.assignment, seat)? else { return Ok(None) };
            let Some((at, freeze)) = self.state.schedule_evidence_freeze(cut.generation, cut.round)? else { return Ok(None) };
            if cut.anchor != policy.plan_anchor
                || cut.freeze != at
                || cut.qual != left.context.qual_root
                || freeze.tb1_freeze_id(signed_round, &cut.qual, at) != cut.freeze_id
                || cut.freeze_id.as_bytes() != left.context.freeze_id
                || self.daa >= cut.evidence_end
                || self.daa >= duty.evidence_until_exclusive
                || duty.seats[left.holder_slot] != (binding.operator, binding.bond)
                || self.state.tb1_common_release_conflict(cut.assignment, seat)?.is_some()
                || !signed_rows_match(&rows, cut.dealers, &binding.signing_key, RELEASE_CONTEXT)
            {
                return Ok(None);
            }
            return Ok(Some((cut.assignment, seat)));
        }
        let plan = SchedulePlan::read_all(self.native, &policy, self.parent)?
            .into_iter()
            .find(|p| p.round().round_ref().as_byte_slice() == left.context.round_ref);
        let Some(plan) = plan else { return Ok(None) };
        let round = plan.round();
        let assignment = plan.assignment();
        let seat = left.holder_slot as u8;
        let Some(duty) = self.state.tb1_common_service_duty(assignment).map_err(io::Error::other)? else { return Ok(None) };
        if self.daa >= plan.evidence_until_exclusive_daa()
            || self.daa >= duty.evidence_until_exclusive
            || self.state.tb1_common_release_conflict(assignment, seat)?.is_some()
        {
            return Ok(None);
        }
        let Some((at, freeze)) = self.state.schedule_evidence_freeze(round.generation, round.round)? else { return Ok(None) };
        // The child of a qualified freeze records the cut even if no release
        // follows. Later prefixes without it cannot acquire an archive-only case.
        if at != self.parent {
            return Ok(None);
        }
        let round_ref = round.round_ref();
        if freeze.tb1_freeze_id(round_ref, &left.context.qual_root, at).as_bytes() != left.context.freeze_id {
            return Ok(None);
        }
        let Some(binding) = self.state.tb1_common_duty_keys(assignment, seat)? else { return Ok(None) };
        let holder = left.holder_slot;
        if duty.seats[holder] != (binding.operator, binding.bond) {
            return Ok(None);
        }
        // Verify cheap public evidence before requesting any historical state
        // walk or replay of VSS/Ready. Retransmissions do not open a case.
        let claimed = left.shares.iter().fold(0u8, |bits, (i, _)| bits | (1u8 << *i));
        if !signed_rows_match(&rows, claimed, &binding.signing_key, RELEASE_CONTEXT) {
            return Ok(None);
        }
        let state = state_at(at)?;
        if state.schedule_evidence_freeze(round.generation, round.round)? != Some((at, freeze.clone())) {
            return Ok(None);
        }
        // Borrow only the four immutable bindings, as in checked_cut.
        // prepare_on_branch below authenticates all enrollments and matches
        // these exact keys in this same freeze state before any VSS read.
        let keys = plan.retained_keys(&state)?;
        if keys[holder].as_slice() != binding.signing_key.as_slice() {
            return Ok(None);
        }
        let coordinates = Tb1BootstrapPlan::coordinates();
        let roster = Tb1Roster { coordinates: &coordinates, holder_keys: &keys, f: 1 };
        let raw = round_ref.as_bytes();
        let prepared = plan.prepare_on_branch(self.native, at, &state, roster, &raw)?;
        let q = prepared.qualification();
        if left.context.qual_root != q.root() || !left.shares.iter().map(|row| row.0).eq(q.dealers().iter().copied()) {
            return Ok(None);
        }
        Ok(Some((assignment, seat)))
    }

    pub fn transaction(
        &self,
        block: Hash64,
        tx: &crate::tx::Transaction,
        state_at: impl FnMut(Hash64) -> io::Result<crate::palw_native_resource_v1::NativeChainStateV1>,
        lookup: impl FnMut(&crate::tx::TransactionOutpoint) -> Option<crate::tx::UtxoEntry>,
    ) -> io::Result<Option<VerifiedConflict>> {
        if tx.subnetwork_id != crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE {
            return Ok(None);
        }
        let Some((assignment, seat)) = self.check(&tx.payload, state_at)? else { return Ok(None) };
        checked_transaction(self.state, block, self.parent, assignment, seat, tx, lookup)
    }
}
