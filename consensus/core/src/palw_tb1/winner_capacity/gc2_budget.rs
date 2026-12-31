//! GC2 uses the ordinary deadline allocator and all three native Mass axes.
//! The capacity owner supplies the original selected-parent shared calendar,
//! after accounting for ordinary traffic, legacy TB1 and Court obligations.

pub(crate) mod conditional;

use super::deadline_calendar::{PositionBudget, ProgressBounds, Request, Stage, bounded_positions, reserve_batch_with_stock};
use crate::{
    Hash64,
    config::params::Params,
    palw_native_carriage_v22::{NativeCarriageMassParamsV22, NativeCarrierEnvelopeV22},
};
use borsh::{BorshDeserialize, BorshSerialize};
use std::io;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PositionSupply {
    /// Marker, bytes, compute Mass, transient Mass, storage Mass, verification.
    pub total: [u64; 6],
    pub ordinary: [u64; 6],
    pub tb1: [u64; 6],
    pub court: [u64; 6],
    pub gc2: [u64; 6],
    /// Already net of competing bandwidth and I/O use.
    pub remaining_io: u64,
    pub remaining_transport: u64,
}

/// An in-process projection, never part of a funding carrier's wire bytes.
/// Its producer must use native selected state and commit allocations that it
/// offered, so subsequent ordinary and Court writers cannot reuse them.
pub struct SelectedCalendar<'a> {
    pub parent: Hash64,
    pub min_daa_per_block: u64,
    pub max_daa_per_block: u64,
    pub retained_bytes_available: u64,
    pub funded_service: Hash64,
    pub service_fee_budget: u64,
    pub positions: &'a [PositionSupply],
}

pub struct CarrierStage<'a> {
    pub envelope: &'a NativeCarrierEnvelopeV22,
    pub earliest_daa: u64,
    pub deadline_daa: u64,
    pub after_previous_daa: u64,
    pub units: u16,
    pub verification: u64,
    pub io: u64,
    pub transport: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, BorshDeserialize, BorshSerialize)]
pub struct ReservedStage {
    pub positions: Vec<u64>,
    pub daa_windows: Vec<[u64; 2]>,
    pub demand: [u64; 6],
    pub io: u64,
    pub transport: u64,
}

pub(crate) fn allocate(
    params: &Params,
    parent_daa: u64,
    slot: Hash64,
    calendar: &SelectedCalendar<'_>,
    stages: &[CarrierStage<'_>],
    retained_bytes: u64,
) -> io::Result<Vec<ReservedStage>> {
    let native = NativeCarriageMassParamsV22::from_consensus_params(params);
    if stages.is_empty()
        || calendar.positions.len() > 16_384
        || calendar.max_daa_per_block > params.mergeset_size_limit_history().upper_bound()
    {
        return Err(invalid("invalid GC2 shared calendar bounds"));
    }
    let peak_io = stages.iter().map(|stage| stage.io).max().unwrap_or(0);
    let peak_transport = stages.iter().map(|stage| stage.transport).max().unwrap_or(0);
    let budgets = calendar
        .positions
        .iter()
        .map(|position| {
            let mut ordinary = position.ordinary;
            for (budget, gc2) in ordinary.iter_mut().zip(position.gc2) {
                *budget = budget.checked_add(gc2).ok_or_else(|| invalid("GC2 position reservation overflow"))?;
            }
            let total = position.total;
            if total[2..=4].iter().any(|&mass| mass > native.max_block_mass) || total[2..=4].contains(&0) {
                return Err(invalid("GC2 position differs from native Mass ceilings"));
            }
            // Keep the existing budgets intact. If the residual non-chain
            // resources are insufficient, reserve the originally remaining
            // marker for unrelated use and make this position ineligible.
            if position.remaining_io < peak_io || position.remaining_transport < peak_transport {
                let used = ordinary[0]
                    .checked_add(position.tb1[0])
                    .and_then(|a| a.checked_add(position.court[0]))
                    .ok_or_else(|| invalid("GC2 marker count overflow"))?;
                ordinary[0] = ordinary[0]
                    .checked_add(total[0].checked_sub(used).ok_or_else(|| invalid("overbooked GC2 position"))?)
                    .ok_or_else(|| invalid("GC2 marker count overflow"))?;
            }
            Ok(PositionBudget { total, ordinary, tb1: position.tb1, existing_court: position.court })
        })
        .collect::<io::Result<Vec<_>>>()?;
    let bounds = ProgressBounds { min_daa_per_block: calendar.min_daa_per_block, max_daa_per_block: calendar.max_daa_per_block };
    let mut positions = bounded_positions(parent_daa, bounds, &budgets).map_err(invalid)?;
    let mut demands = Vec::with_capacity(stages.len());
    for stage in stages {
        native.packet_mass(stage.envelope).map_err(io::Error::other)?;
        let mass = native.non_contextual_envelope(stage.envelope).map_err(io::Error::other)?;
        let bytes = mass
            .transient_mass
            .checked_div(native.transient_byte_to_mass_factor)
            .ok_or_else(|| invalid("invalid native transient Mass coefficient"))?;
        if stage.units == 0
            || stage.verification == 0
            || stage.envelope.max_storage_mass == 0
            || stage.io < bytes
            || stage.transport < bytes
        {
            return Err(invalid("GC2 carrier bounds fail to cover native verifier or carriage"));
        }
        demands.push(Stage {
            earliest_ordinal: 1,
            earliest_daa: stage.earliest_daa,
            deadline_daa: stage.deadline_daa,
            after_previous_daa: stage.after_previous_daa,
            units: usize::from(stage.units),
            demand: [1, bytes, mass.compute_mass, mass.transient_mass, stage.envelope.max_storage_mass, stage.verification],
        });
    }
    let request = Request { registration_order: 0, slot: slot.as_bytes(), stages: demands };
    let mut stock = calendar.retained_bytes_available;
    let reserved =
        reserve_batch_with_stock(&mut positions, &mut stock, std::slice::from_ref(&request), &[retained_bytes]).map_err(invalid)?;
    reserved
        .into_iter()
        .map(|stage| {
            let daa_windows = stage
                .ordinals
                .iter()
                .map(|ordinal| {
                    let index = positions
                        .binary_search_by_key(ordinal, |position| position.ordinal)
                        .map_err(|_| invalid("GC2 reserved ordinal outside its calendar"))?;
                    Ok([positions[index].daa_min, positions[index].daa_max])
                })
                .collect::<io::Result<Vec<_>>>()?;
            Ok(ReservedStage {
                positions: stage.ordinals,
                daa_windows,
                demand: request.stages[stage.stage].demand,
                io: stages[stage.stage].io,
                transport: stages[stage.stage].transport,
            })
        })
        .collect()
}

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::params::TESTNET_PARAMS;

    #[test]
    fn needs_remaining_marker_storage_verification_and_retention() {
        let params = TESTNET_PARAMS;
        let mass = NativeCarriageMassParamsV22::from_consensus_params(&params);
        let envelope = NativeCarrierEnvelopeV22 {
            max_payload_bytes: 128,
            max_inputs: 1,
            max_outputs: 1,
            max_signature_script_bytes: 128,
            max_output_script_bytes: 69,
            max_sig_ops: 1,
            max_storage_mass: 91,
        };
        let non_contextual = mass.non_contextual_envelope(&envelope).unwrap();
        let stage = CarrierStage {
            envelope: &envelope,
            earliest_daa: 11,
            deadline_daa: 11,
            after_previous_daa: 0,
            units: 1,
            verification: 12,
            io: 4096,
            transport: 4096,
        };
        let projected = PositionSupply {
            total: [1, 4096, non_contextual.compute_mass, non_contextual.transient_mass, 100, 13],
            ordinary: [0, 0, 0, 0, 0, 0],
            tb1: [0, 0, 0, 0, 0, 1],
            court: [0, 0, 0, 0, 9, 0],
            gc2: [0; 6],
            remaining_io: 4096,
            remaining_transport: 4096,
        };
        let result = |position, stock| {
            let positions = [position];
            let calendar = SelectedCalendar {
                parent: Hash64::from_u64_word(1),
                min_daa_per_block: 1,
                max_daa_per_block: 1,
                retained_bytes_available: stock,
                funded_service: Hash64::from_u64_word(2),
                service_fee_budget: 100,
                positions: &positions,
            };
            allocate(&params, 10, Hash64::from_u64_word(3), &calendar, std::slice::from_ref(&stage), 20)
        };
        assert_eq!(result(projected, 20).unwrap()[0].positions, vec![1]);
        assert!(result(projected, 19).is_err());
        assert!(result(PositionSupply { gc2: [1, 0, 0, 0, 0, 0], ..projected }, 20).is_err());
        assert!(result(PositionSupply { court: [0, 0, 0, 0, 10, 0], ..projected }, 20).is_err());
        assert!(result(PositionSupply { tb1: [0, 0, 0, 0, 0, 2], ..projected }, 20).is_err());
    }
}

crate::palw_native_resource_v1::native_struct!(ReservedStage; positions, daa_windows, demand, io, transport);
