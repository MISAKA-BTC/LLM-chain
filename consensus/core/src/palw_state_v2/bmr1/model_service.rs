//! First-generation MODEL_ADMISSION service reservations. Each lot is specific
//! to this committee enrollment and shares the native service principal ledger.
use super::*;
use crate::palw_tb1::mad2_authority::FundedRoster;

pub(in crate::palw_state_v2) const SEAT: &[u8] = b"MAD2/service-seat/";
pub(in crate::palw_state_v2) const DUE: &[u8] = b"MAD2/service-release/";
const INVALID: PalwStateV2Error = PalwStateV2Error::DeltaMismatch("invalid MAD2 service reservation");

pub(in crate::palw_state_v2) fn bind(
    builder: &mut TransitionBuilder<'_>, point: &PalwBlockContextV2, roster: &FundedRoster,
) -> Result<(), PalwStateV2Error> {
    let enrollment = roster.authority.block;
    if enrollment != point.block || point.daa_score >= roster.release_daa { return Err(INVALID); }
    for (i, &(operator, bond)) in roster.seats.iter().enumerate() {
        let backing = builder.state.bond(&bond).ok_or(INVALID)?;
        if backing.operator_id != operator || backing.registered_daa > point.daa_score
            || !palw_bond_may_take_work_v2(backing, builder.params.min_collateral_sompi)
            || builder.state.bond_freeze_of_v1(&bond).is_some()
            || builder.gate_room(&bond, point.daa_score, PalwRcoreGateV1::Work)? < u128::from(roster.exposure)
        { return Err(INVALID); }
        let slot = u32::try_from(i).map_err(|_| INVALID)?;
        common_tb1::reserve_service_seat(builder, enrollment, bond, roster.exposure)?;
        let seat = [SEAT, enrollment.as_byte_slice(), &slot.to_be_bytes()].concat();
        let due = [DUE, &roster.release_daa.to_be_bytes(), enrollment.as_byte_slice(), &slot.to_be_bytes()].concat();
        builder.write_kernel_row_encoded_v1(TABLE, &seat, Some(&(operator, bond, roster.exposure, roster.release_daa)))?;
        builder.write_kernel_row_encoded_v1(TABLE, &due, Some(&(enrollment, slot)))?;
    }
    Ok(())
}

impl PalwChainStateV2 {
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
        if key != &due || expiry > daa { return Err(INVALID); }
        common_tb1::release_service_seat(builder, enrollment, operator, bond, exposure)?;
        builder.write_kernel_row(TABLE, due, None)?;
    }
    Ok(())
}
