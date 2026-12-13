//! Diagnostic only. One independent Court action still needs one major marker.
//! No reservation, aggregation codec, change to fees or deadline inference.
use super::{
    LENGTH, NativeCarriageMassParamsV22, NativeCarrierEnvelopeV22, Params, deadline_calendar::PositionBudget, funded_control_envelope,
    gc2_budget::PositionSupply,
};

/// One funded Court action and its own award reference. Extra I/O and
/// transport are in addition to the complete serialized transaction pair.
/// Supply the original verifier charge and contextual storage bounds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CourtAction {
    pub payload_bytes: u64,
    pub storage_mass: [u64; 2],
    pub verification: u64,
    pub extra_io: u64,
    pub extra_transport: u64,
    pub retained_bytes: u64,
}

/// Axis order follows PositionSupply, then I/O, transport and simultaneous stock.
/// A zero-cost axis has no finite limit from that axis alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CourtCapacity {
    pub available: [u64; 9],
    pub demand: [u64; 9],
    pub limits: [Option<u64>; 9],
    /// Complete groups allowed by all resource limits including markers.
    pub current_max: u64,
    /// Diagnostic ceiling assuming one shared marker, zero framing overhead
    /// and no deduplication credit. An occupied marker remains unavailable.
    pub grouped_upper_bound: u64,
}

impl CourtAction {
    fn demand(&self, params: &Params) -> Result<[u64; 9], &'static str> {
        if self.payload_bytes == 0 || self.verification == 0 || self.storage_mass.contains(&0) {
            return Err("Court action requires funded storage and verification bounds");
        }
        let native = NativeCarriageMassParamsV22::from_consensus_params(params);
        let mut demand = [1, 0, 0, 0, 0, self.verification, self.extra_io, self.extra_transport, self.retained_bytes];
        for (max_payload_bytes, max_storage_mass) in [self.payload_bytes, LENGTH as u64].into_iter().zip(self.storage_mass) {
            let envelope = NativeCarrierEnvelopeV22 { max_payload_bytes, max_storage_mass, ..funded_control_envelope() };
            let mass = native.non_contextual_envelope(&envelope).map_err(|_| "invalid Court carrier envelope")?;
            if mass.max().max(max_storage_mass) > native.max_block_mass.min(crate::palw_mode_v2::PALW_MIRRORED_STANDARD_TX_MASS) {
                return Err("Court carrier exceeds native or standard Mass");
            }
            let bytes =
                mass.transient_mass.checked_div(native.transient_byte_to_mass_factor).ok_or("invalid transient Mass factor")?;
            let cost = [0, bytes, mass.compute_mass, mass.transient_mass, max_storage_mass, 0, bytes, bytes, 0];
            for (total, charge) in demand.iter_mut().zip(cost) {
                *total = total.checked_add(charge).ok_or("Court action cost overflow")?;
            }
        }
        Ok(demand)
    }
}

/// Measure repeated independent actions at one candidate position. Caller
/// supplies selected liabilities exactly once, including legacy Court and
/// dealer obligations. I/O, transport and retained stock must already be net
/// of competing use. No forecast of eligibility or future service.
pub fn measure(
    params: &Params,
    supply: &PositionSupply,
    ordinary_actual: [u64; 6],
    retained_available: u64,
    action: &CourtAction,
) -> Result<CourtCapacity, &'static str> {
    measure_group(params, supply, ordinary_actual, retained_available, std::slice::from_ref(action))
}

/// Evaluate a fixed mix of independent actions. Limits count complete groups.
/// Every action keeps its own funded pair, storage and verification charges.
pub fn measure_group(
    params: &Params,
    supply: &PositionSupply,
    ordinary_actual: [u64; 6],
    retained_available: u64,
    actions: &[CourtAction],
) -> Result<CourtCapacity, &'static str> {
    if actions.is_empty() || supply.total[2..=4].iter().any(|&cap| cap == 0 || cap > params.max_block_mass) {
        return Err("empty Court group or invalid native Mass ceilings");
    }
    let ordinary = std::array::from_fn(|axis| supply.ordinary[axis].max(ordinary_actual[axis]));
    let budget = PositionBudget { total: supply.total, ordinary, tb1: supply.tb1, existing_court: supply.court };
    let mut available = [0; 9];
    for ((free, left), held) in available.iter_mut().zip(budget.remaining()?).zip(supply.gc2) {
        *free = left.checked_sub(held).ok_or("GC2 obligation exceeds remaining Court position")?;
    }
    available[6..].copy_from_slice(&[supply.remaining_io, supply.remaining_transport, retained_available]);
    let mut demand = [0u64; 9];
    for action in actions {
        for (total, charge) in demand.iter_mut().zip(action.demand(params)?) {
            *total = total.checked_add(charge).ok_or("Court group cost overflow")?;
        }
    }
    let limits: [Option<u64>; 9] = std::array::from_fn(|i| available[i].checked_div(demand[i]));
    let physical = limits[1..].iter().flatten().copied().min().ok_or("missing Court carrier demand")?;
    let current_max = physical.min(available[0] / demand[0]);
    let grouped_upper_bound = if available[0] == 0 { 0 } else { physical };
    Ok(CourtCapacity { available, demand, limits, current_max, grouped_upper_bound })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        palw_qf1::tir_court::LIMITS,
        palw_tb1::{
            panel_material::{MAX_TRACE_PATH_DEPTH, material_reply_max_bytes},
            stage_capacity::TESTNET12_INITIAL_POLICY,
        },
    };

    // Synthetic public V2 fixture, never a source of deployed supply. Compare
    // already retained material using a storage ceiling per tx equal to its
    // non-contextual peak, plus one full local verification budget per action.
    fn fixture() -> (Params, PositionSupply, CourtAction) {
        let (params, activation) = crate::palw_gc2::public_activation::fixture_v2();
        let shared = activation.rules.shared;
        let supply = PositionSupply {
            total: shared.total,
            ordinary: shared.ordinary,
            tb1: [0; 6],
            gc2: [0; 6],
            court: [0; 6],
            remaining_io: shared.io_available,
            remaining_transport: shared.transport_available,
        };
        let payload_bytes = material_reply_max_bytes(MAX_TRACE_PATH_DEPTH) as u64;
        let native = NativeCarriageMassParamsV22::from_consensus_params(&params);
        let storage_mass = [payload_bytes, LENGTH as u64].map(|max_payload_bytes| {
            native.packet_mass(&NativeCarrierEnvelopeV22 { max_payload_bytes, ..funded_control_envelope() }).unwrap()
        });
        let action = CourtAction {
            payload_bytes,
            storage_mass,
            verification: LIMITS.max_elements + LIMITS.max_terms + activation.rules.court.replay_units_per_daa,
            extra_io: 0,
            extra_transport: 0,
            retained_bytes: 0,
        };
        (params, supply, action)
    }

    #[test]
    fn t12_court_pair_diagnostic_preserves_marker_and_background_load() {
        let (params, mut supply, reply) = fixture();
        let free = measure(&params, &supply, [0; 6], 0, &reply).unwrap();
        let (_, compute, transient) =
            super::super::carrier_stage(&params, "reply", &[reply.payload_bytes, LENGTH as u64], true).unwrap();
        assert_eq!(&free.demand[2..4], &[compute, transient]);
        assert_eq!(free.current_max, 1);
        assert!(free.grouped_upper_bound > 1);
        // Initial TB1 EXEC exchange and complaint service slices. Assume the
        // complaint occupies the shared marker, the off-chain exchange does not.
        for (phase, marker) in [(0, 0), (1, 1)] {
            let [c, t, work, io, transport, _] = TESTNET12_INITIAL_POLICY.phases[0][phase].0;
            let mut loaded = supply;
            loaded.tb1 = [marker, t.div_ceil(crate::constants::TRANSIENT_BYTE_TO_MASS_FACTOR), c, t, 0, work];
            loaded.remaining_io -= io;
            loaded.remaining_transport -= transport;
            let report = measure(&params, &loaded, [0; 6], 0, &reply).unwrap();
            println!("T12 synthetic V2 maximum-depth funded reply, TB1 EXEC phase={phase} {report:?}");
            assert_eq!(report.current_max, 1 - marker);
            assert_eq!(report.available[5], free.available[5] - work);
            if marker == 1 {
                assert_eq!(report.grouped_upper_bound, 0);
            }
        }
        supply.gc2[0] = 1;
        assert_eq!(measure(&params, &supply, [0; 6], 0, &reply).unwrap().grouped_upper_bound, 0);
        supply.court[0] = 1;
        assert!(measure(&params, &supply, [0; 6], 0, &reply).is_err());
    }

    #[test]
    fn mixed_court_group_charges_every_axis_and_rejects_invalid_inputs() {
        let (params, supply, reply) = fixture();
        let other =
            CourtAction { payload_bytes: reply.payload_bytes - 1, extra_io: 7, extra_transport: 5, retained_bytes: 3, ..reply };
        let group = [reply, other];
        let report = measure_group(&params, &supply, [0; 6], 3, &group).unwrap();
        assert_eq!((report.current_max, report.grouped_upper_bound), (0, 1));
        assert_eq!(report.demand[6], report.demand[1] + 7);
        assert_eq!(report.demand[7], report.demand[1] + 5);
        for axis in 1..9 {
            let mut s = supply;
            let mut actual = [0; 6];
            let mut stock = 3;
            let short = report.demand[axis] - 1;
            match axis {
                1 => actual[axis] = s.total[axis] - short,
                2 => s.tb1[axis] = report.available[axis] - short,
                3 => s.court[axis] = report.available[axis] - short,
                4 | 5 => s.gc2[axis] = report.available[axis] - short,
                6 => s.remaining_io = short,
                7 => s.remaining_transport = short,
                _ => stock = short,
            }
            let blocked = measure_group(&params, &s, actual, stock, &group).unwrap();
            assert_eq!(blocked.limits[axis], Some(0));
            assert_eq!(blocked.grouped_upper_bound, 0);
        }
        assert!(measure_group(&params, &supply, [0; 6], 0, &[]).is_err());
        for invalid in [
            CourtAction { extra_io: u64::MAX, ..reply },
            CourtAction { payload_bytes: u64::MAX, ..reply },
            CourtAction { verification: 0, ..reply },
            CourtAction { storage_mass: [0, 1], ..reply },
        ] {
            assert!(measure(&params, &supply, [0; 6], 0, &invalid).is_err());
        }
        let huge = CourtAction { verification: u64::MAX, ..reply };
        assert!(measure_group(&params, &supply, [0; 6], 0, &[huge, reply]).is_err());
        let mut invalid = supply;
        invalid.total[0] = 2;
        assert!(measure(&params, &invalid, [0; 6], 0, &reply).is_err());
    }
}
