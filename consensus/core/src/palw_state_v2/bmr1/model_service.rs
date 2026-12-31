//! First-generation MODEL_ADMISSION service reservations. Each lot is specific
//! to this committee enrollment and shares the native service principal ledger.
use super::*;
use crate::palw_tb1::mad2_authority::FundedRoster;

pub(in crate::palw_state_v2) const SEAT: &[u8] = b"MAD2/service-seat/";
pub(in crate::palw_state_v2) const DUE: &[u8] = b"MAD2/service-release/";
pub(in crate::palw_state_v2) const GENERATION: &[u8] = b"MAD2/generation/";
pub(in crate::palw_state_v2) const OPENING: &[u8] = b"MAD2/generation-keys/";
pub(in crate::palw_state_v2) const ACTIVITY: &[u8] = b"MAD2/member-activity/";
const INVALID: PalwStateV2Error = PalwStateV2Error::DeltaMismatch("invalid MAD2 service reservation");

pub(in crate::palw_state_v2) fn bind(
    builder: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    roster: &FundedRoster,
) -> Result<(), PalwStateV2Error> {
    let enrollment = roster.authority.block;
    if enrollment != point.block || point.daa_score >= roster.release_daa {
        return Err(INVALID);
    }
    builder.write_kernel_row_encoded_v1(TABLE, &[GENERATION, enrollment.as_byte_slice()].concat(), Some(&roster.generation))?;
    builder.write_kernel_row_encoded_v1(TABLE, &[OPENING, enrollment.as_byte_slice()].concat(), Some(&roster.opening))?;
    for (i, &(operator, bond)) in roster.seats.iter().enumerate() {
        let backing = builder.state.bond(&bond).ok_or(INVALID)?;
        if backing.operator_id != operator
            || backing.registered_daa > point.daa_score
            || !palw_bond_may_take_work_v2(backing, builder.params.min_collateral_sompi)
            || builder.state.bond_freeze_of_v1(&bond).is_some()
            || builder.gate_room(&bond, point.daa_score, PalwRcoreGateV1::Work)? < u128::from(roster.exposure)
        {
            return Err(INVALID);
        }
        let slot = u32::try_from(i).map_err(|_| INVALID)?;
        common_tb1::reserve_service_seat(builder, enrollment, bond, roster.exposure)?;
        record_response(builder, enrollment, slot, point.daa_score)?;
        let seat = [SEAT, enrollment.as_byte_slice(), &slot.to_be_bytes()].concat();
        let due = [DUE, &roster.release_daa.to_be_bytes(), enrollment.as_byte_slice(), &slot.to_be_bytes()].concat();
        builder.write_kernel_row_encoded_v1(TABLE, &seat, Some(&(operator, bond, roster.exposure, roster.release_daa)))?;
        builder.write_kernel_row_encoded_v1(TABLE, &due, Some(&(enrollment, slot)))?;
    }
    Ok(())
}

impl PalwChainStateV2 {
    /// Ordered enrollment terms and the attached native bond consents, retained
    /// independently of the current committee and the release queue.
    pub fn mad2_generation_opening(&self, enrollment: Hash64) -> Option<Vec<u8>> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &[OPENING, enrollment.as_byte_slice()].concat())
    }

    pub fn mad2_generation(&self, enrollment: Hash64) -> Option<(u64, Hash64, Hash64, u64)> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &[GENERATION, enrollment.as_byte_slice()].concat())
    }

    pub fn model_governance_profile_at(
        &self,
        params: &crate::config::params::Params,
        daa: u64,
    ) -> Option<crate::palw_tb1::mad2_profile::ModelGovernanceProfile> {
        let mut profile = params.public_model_profile_at(daa)?;
        if let Some(current) = self.mad2_admission_authority() {
            let (_, safety, resume, until) = self.mad2_generation(current.block)?;
            profile.safety_assignment = safety;
            profile.resume_assignment = resume;
            profile.service_until_exclusive = until;
        }
        Some(profile)
    }

    /// Court and participant accounting resolve the signer against the original
    /// assignment even after its service interval has ended.
    pub fn mad2_service_seat(&self, enrollment: Hash64, slot: u32) -> Option<(Hash64, PalwBondKeyV2, u64, u64)> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &[SEAT, enrollment.as_byte_slice(), &slot.to_be_bytes()].concat())
    }
}

pub(in crate::palw_state_v2) fn sweep(builder: &mut TransitionBuilder<'_>, daa: u64) -> Result<(), PalwStateV2Error> {
    let end = [DUE, &daa.to_be_bytes(), &[255; 68]].concat();
    for _ in 0..4 {
        let Some(route) = builder.state.kernel_route.as_ref() else { break };
        let Some(((_, key), value)) = route.aux.range((TABLE, DUE.to_vec())..=(TABLE, end.clone())).next() else { break };
        let (enrollment, slot): (Hash64, u32) = borsh::from_slice(value).map_err(|_| INVALID)?;
        let (operator, bond, exposure, expiry) = builder.state.mad2_service_seat(enrollment, slot).ok_or(INVALID)?;
        let due = [DUE, &expiry.to_be_bytes(), enrollment.as_byte_slice(), &slot.to_be_bytes()].concat();
        if key != &due || expiry > daa {
            return Err(INVALID);
        }
        common_tb1::release_service_seat(builder, enrollment, operator, bond, exposure)?;
        builder.write_kernel_row(TABLE, due, None)?;
    }
    Ok(())
}

pub(in crate::palw_state_v2) const REPORTED: &[u8] = b"MAD2/seat-report/";
pub(in crate::palw_state_v2) const PENDING: &[u8] = b"MAD2/seat-pending/";

fn report_key(prefix: &[u8], id: Hash64, slot: u32, anchor: Hash64) -> Vec<u8> {
    [prefix, id.as_byte_slice(), &slot.to_be_bytes(), anchor.as_byte_slice()].concat()
}

impl PalwChainStateV2 {
    pub fn mad2_seat_report(&self, id: Hash64, slot: u32, anchor: Hash64) -> Option<Hash64> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &report_key(REPORTED, id, slot, anchor))
    }

    pub fn mad2_seat_reported(&self, id: Hash64, slot: u32, anchor: Hash64) -> bool {
        self.mad2_seat_report(id, slot, anchor).is_some()
    }
}

pub(in crate::palw_state_v2) fn report(
    builder: &mut TransitionBuilder<'_>,
    enrollment: Hash64,
    slot: u32,
    anchor: Hash64,
    proof: Hash64,
) -> Result<(), PalwStateV2Error> {
    if builder.state.mad2_seat_reported(enrollment, slot, anchor) {
        return Ok(());
    }
    let (_, _, _, expiry) = builder.state.mad2_service_seat(enrollment, slot).ok_or(INVALID)?;
    builder.write_kernel_row_encoded_v1(TABLE, &report_key(REPORTED, enrollment, slot, anchor), Some(&proof))?;
    builder.write_kernel_row_encoded_v1(TABLE, &report_key(PENDING, enrollment, slot, anchor), Some(&proof))?;
    builder.write_kernel_row(TABLE, [DUE, &expiry.to_be_bytes(), enrollment.as_byte_slice(), &slot.to_be_bytes()].concat(), None)
}

/// Called by the native Court owner after the identified case's terminal
/// accounting. Other open cases on the same seat keep its reservation locked.
pub(in crate::palw_state_v2) fn settle_case(
    builder: &mut TransitionBuilder<'_>,
    enrollment: Hash64,
    slot: u32,
    anchor: Hash64,
    proof: Hash64,
) -> Result<(), PalwStateV2Error> {
    let pending = report_key(PENDING, enrollment, slot, anchor);
    if builder.state.kernel_route.as_ref().and_then(|r| r.aux_row::<Hash64>(TABLE, &pending)) != Some(proof) {
        return Err(INVALID);
    }
    builder.write_kernel_row(TABLE, pending, None)?;
    let prefix = [PENDING, enrollment.as_byte_slice(), &slot.to_be_bytes()].concat();
    let route = builder.state.kernel_route.as_ref().ok_or(INVALID)?;
    if !route.aux.range((TABLE, prefix.clone())..).next().is_some_and(|((t, k), _)| *t == TABLE && k.starts_with(&prefix)) {
        let (_, _, _, expiry) = builder.state.mad2_service_seat(enrollment, slot).ok_or(INVALID)?;
        let due = [DUE, &expiry.to_be_bytes(), enrollment.as_byte_slice(), &slot.to_be_bytes()].concat();
        builder.write_kernel_row_encoded_v1(TABLE, &due, Some(&(enrollment, slot)))?;
    }
    Ok(())
}

impl PalwChainStateV2 {
    /// Only the independently reserved lot of the reported member is available
    /// to the native Court, even when a later generation uses the same bond.
    pub fn mad2_court_lot(&self, enrollment: Hash64, slot: u32, anchor: Hash64) -> Result<Option<CourtLot>, PalwStateV2Error> {
        let Some(route) = self.kernel_route.as_ref() else { return Ok(None) };
        if !route.aux.contains_key(&(TABLE, report_key(PENDING, enrollment, slot, anchor))) {
            return Ok(None);
        }
        let (owner, bond, exposure, _) = self.mad2_service_seat(enrollment, slot).ok_or(INVALID)?;
        let (funding, index): (PalwBondKeyV2, u64) =
            route.aux_row(TABLE, &Duty::CommonService.key(enrollment, bond)).ok_or(INVALID)?;
        let lot = self.bmr1_lot(bond, index).ok_or(INVALID)?;
        if funding != bond
            || lot.funding != bond
            || lot.owner != owner
            || lot.model != enrollment
            || lot.index != index
            || !lot.held
            || lot.purpose != Purpose::CommonService
            || lot.remaining > exposure
        {
            return Err(INVALID);
        }
        Ok(Some(CourtLot { duty: Duty::CommonService, bond, index, maximum: lot.remaining }))
    }
}

pub(in crate::palw_state_v2) fn record_response(
    builder: &mut TransitionBuilder<'_>,
    enrollment: Hash64,
    slot: u32,
    daa: u64,
) -> Result<(), PalwStateV2Error> {
    builder.write_kernel_row_encoded_v1(TABLE, &[ACTIVITY, enrollment.as_byte_slice(), &slot.to_be_bytes()].concat(), Some(&daa))
}

impl PalwChainStateV2 {
    /// Selected-chain DAA since enrollment or the last timely published admission vote.
    /// An observation for a possible successor proposal, never a current quorum weight.
    pub fn mad2_admission_silence_daa(&self, enrollment: Hash64, slot: u32) -> Option<u64> {
        let last: u64 =
            self.kernel_route.as_ref()?.aux_row(TABLE, &[ACTIVITY, enrollment.as_byte_slice(), &slot.to_be_bytes()].concat())?;
        Some(crate::palw_tb1::mad2_authority::silence_daa(self.last_point()?.daa_score, last))
    }
}
