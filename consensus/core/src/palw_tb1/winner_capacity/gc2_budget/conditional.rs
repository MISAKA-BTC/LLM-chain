//! DAA-conditional PLAN3 reservations have no promised native ordinal.
use super::{CarrierStage, PositionSupply};
use crate::{config::params::Params, palw_native_carriage_v22::NativeCarriageMassParamsV22};
use borsh::{BorshDeserialize, BorshSerialize};
use std::io;

#[derive(Clone, Copy, Debug, Eq, PartialEq, BorshSerialize, BorshDeserialize)]
pub(crate) struct ConditionalStage {
    pub earliest: u64,
    pub deadline: u64,
    pub delay: u64,
    pub units: u16,
    pub demand: [u64; 6],
    pub io: u64,
    pub transport: u64,
}
pub(crate) fn derive_for_version(
    params: &Params,
    parent_daa: u64,
    stages: &[CarrierStage<'_>],
    max_units: u16,
    version: u16,
) -> io::Result<[ConditionalStage; 7]> {
    use crate::palw_gc2::selected_calendar::CLAIM_VERSION;
    if !matches!(version, 3 | 4 | CLAIM_VERSION) {
        return Err(invalid("unknown GC2 conditional funding version"));
    }
    if stages.len() != 7 || !(1..=16_384).contains(&max_units) {
        return Err(invalid("invalid PLAN3 stage or unit bound"));
    }
    let native = NativeCarriageMassParamsV22::from_consensus_params(params);
    let mut rows = Vec::with_capacity(7);
    let mut units = 0u16;
    for stage in stages {
        let opening_valid = if version == CLAIM_VERSION {
            // Selected allocation verifies the exact signed source-parent DAA.
            stage.earliest_daa <= parent_daa && parent_daa <= stage.deadline_daa
        } else {
            stage.earliest_daa > parent_daa
        };
        if !opening_valid
            || stage.earliest_daa > stage.deadline_daa
            || stage.units == 0
            || stage.verification == 0
            || stage.envelope.max_storage_mass == 0
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "GC2 PLAN{version} stage {} rejects source DAA {parent_daa} with signed {}..={} or invalid demand",
                    rows.len(),
                    stage.earliest_daa,
                    stage.deadline_daa
                ),
            ));
        }
        units = units
            .checked_add(stage.units)
            .filter(|n| *n <= max_units)
            .ok_or_else(|| invalid("PLAN3 units exceed original capacity"))?;
        native.packet_mass(stage.envelope).map_err(io::Error::other)?;
        let masses = native.non_contextual_envelope(stage.envelope).map_err(io::Error::other)?;
        let bytes = masses
            .transient_mass
            .checked_div(native.transient_byte_to_mass_factor)
            .ok_or_else(|| invalid("invalid native byte mass"))?;
        if stage.io < bytes || stage.transport < bytes {
            return Err(invalid("PLAN3 I/O or transport below native packet size"));
        }
        rows.push(ConditionalStage {
            earliest: stage.earliest_daa,
            deadline: stage.deadline_daa,
            delay: stage.after_previous_daa,
            units: stage.units,
            demand: [1, bytes, masses.compute_mass, masses.transient_mass, stage.envelope.max_storage_mass, stage.verification],
            io: stage.io,
            transport: stage.transport,
        });
    }
    rows.try_into().map_err(|_| invalid("invalid conditional booking width"))
}
impl ConditionalStage {
    pub fn overlaps(self, from: u64, through: u64) -> bool {
        self.earliest <= through && from <= self.deadline
    }
}
pub(crate) fn check_supply(params: &Params, supply: &PositionSupply, required: [u64; 6], io: u64, transport: u64) -> io::Result<()> {
    if supply.total[0] != 1 || supply.total[2..=4].iter().any(|&cap| cap == 0 || cap > params.max_block_mass) {
        return Err(invalid("PLAN3 partition differs from native marker or mass bounds"));
    }
    for (axis, own) in required.into_iter().enumerate() {
        let occupied = [supply.ordinary[axis], supply.tb1[axis], supply.court[axis], supply.gc2[axis], own];
        let total = occupied.into_iter().try_fold(0u64, u64::checked_add).ok_or_else(|| invalid("PLAN3 resource sum overflow"))?;
        if total > supply.total[axis] {
            return Err(invalid("PLAN3 would overbook a shared resource"));
        }
    }
    if io > supply.remaining_io || transport > supply.remaining_transport {
        return Err(invalid("PLAN3 I/O or transport exhausted"));
    }
    Ok(())
}
fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

crate::palw_native_resource_v1::native_struct!(ConditionalStage; earliest,deadline,delay,units,demand,io,transport);
crate::palw_native_resource_v1::wire::wire_struct!(ConditionalStage; u64,u64,u64,u16,[u64;6],u64,u64);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::params::TESTNET_PARAMS;
    #[test]
    fn gc2_conditional_closed_intervals_and_every_resource_limit() {
        let s = ConditionalStage { earliest: 10, deadline: 20, delay: 1, units: 2, demand: [1; 6], io: 3, transport: 5 };
        assert!(!s.overlaps(9, 9));
        assert!(s.overlaps(9, 10));
        assert!(s.overlaps(20, 20));
        assert!(!s.overlaps(21, 100));
        let supply = PositionSupply {
            total: [1, 10, 10, 10, 10, 10],
            ordinary: [0, 1, 1, 1, 1, 1],
            tb1: [0, 2, 2, 2, 2, 2],
            court: [0, 3, 3, 3, 3, 3],
            gc2: [0, 3, 3, 3, 3, 3],
            remaining_io: 3,
            remaining_transport: 5,
        };
        assert!(check_supply(&TESTNET_PARAMS, &supply, s.demand, 3, 5).is_ok());
        for i in 0..6 {
            let mut demand = s.demand;
            demand[i] += 1;
            assert!(check_supply(&TESTNET_PARAMS, &supply, demand, 3, 5).is_err());
        }
        assert!(check_supply(&TESTNET_PARAMS, &supply, s.demand, 4, 5).is_err());
        assert!(check_supply(&TESTNET_PARAMS, &supply, s.demand, 3, 6).is_err());
    }
}
