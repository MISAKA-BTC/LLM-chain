//! Protected service for one winning slot. A reservation serves a complete native
//! stage at a time. A second stage for this slot consumes a later opportunity.
use super::*;
use crate::palw_tb1::{qf1_terminal_carrier::TAG, winner_clock::Policy};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, borsh::BorshSerialize, borsh::BorshDeserialize, serde::Serialize, serde::Deserialize)]
pub struct ServiceVector {
    pub compute_mass: u64,
    pub transient_mass: u64,
    pub verification_units: u64,
}

impl ServiceVector {
    pub(crate) fn includes_transport(self, compute: u64, transient: u64) -> bool {
        compute <= self.compute_mass && transient <= self.transient_mass
    }
}

/// Compare the canonical pair against the rate fixed at EXEC close. A large
/// full history witness can always use the retained-opening/parameter route.
pub(crate) fn covered_filing_fits(params: &Params, size: usize, rate: ServiceVector) -> bool {
    let Some(payload) = (TAG.len() + 65).checked_add(size).and_then(|n| u64::try_from(n).ok()) else { return false };
    carrier_stage(params, "directCourt", &[payload, LENGTH as u64], true)
        .is_ok_and(|(_, compute, transient)| rate.includes_transport(compute, transient))
}

/// Worst simultaneous Mass in one promised native stage. The full reference,
/// funding signatures and change outputs count. Storage Mass is contextual and
/// continues to be checked on actual inputs, including both supplier inputs.
/// Signed replay may run while the Node adjudicates one filed local relation:
/// meter the independent replay and the permitted element/term evaluations.
pub fn winner_service_rate(
    params: &Params, context_bytes: usize, job_tokens: u32, trace_leaves: u64, policy: Policy, mandatory_direct: (u64, u64), split: Option<super::SplitFilingPolicy>,
) -> Result<ServiceVector, &'static str> {
    if !policy.valid() { return Err("invalid winner service clock"); }
    let stages = winner_contract_stage_masses(params, context_bytes, job_tokens, trace_leaves, true)?;
    let supplier = supplier_original_stage(params, context_bytes, params.palw_qf1_supplier_attribution.is_some())?;
    let (compute, transient) = mandatory_direct;
    if compute == 0 || transient == 0 || compute.max(transient) > params.max_block_mass {
        return Err("invalid mandatory Court filing Mass");
    }
    let direct = ("mandatoryDirectCourt", compute, transient);
    let limits = &crate::palw_qf1::tir_court::LIMITS;
    let verification_units = policy.replay_units_per_daa.checked_add(limits.max_elements)
        .and_then(|n| n.checked_add(limits.max_terms)).ok_or("winner verification rate overflow")?;
    let mut rate = ServiceVector { verification_units, ..Default::default() };
    for (_, compute, transient) in stages.into_iter().chain([supplier, direct]) {
        rate.compute_mass = rate.compute_mass.max(compute);
        rate.transient_mass = rate.transient_mass.max(transient);
    }
    if let Some(split) = split {
        if !split.valid() { return Err("invalid split witness service policy"); }
        let overhead = crate::palw_tb1::split_filing::SPLIT_HEADER_BYTES as u64;
        let (_, compute, transient) = carrier_stage(params, "independentWitnessPart",
            &[overhead + u64::from(split.chunk_bytes), LENGTH as u64], true)?;
        // Stages inside one signed slot are serial, so the slot keeps their maximum.
        // Shared-calendar admission places slots on distinct marker turns, so those
        // Mass peaks are not simultaneous. Verification units remain additive.
        rate.compute_mass = rate.compute_mass.max(compute);
        rate.transient_mass = rate.transient_mass.max(transient);
        // Count all bytes hashed/assembled at final-part admission, including
        // a manifest-sized traversal allowance per part. The original vector
        // already includes one bounded Court adjudication and ongoing replay.
        let chunks = u64::from(split.witness_bytes.div_ceil(split.chunk_bytes));
        let stream = chunks.checked_mul(overhead).and_then(|n| n.checked_add(u64::from(split.witness_bytes)))
            .ok_or("independent witness verification cost overflows")?;
        rate.verification_units = rate.verification_units.checked_add(stream).ok_or("independent witness verification budget overflows")?;
    }
    Ok(rate)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_rate_preserves_unfragmentable_filings_and_leaves_native_capacity() {
        let params = &crate::config::params::TESTNET_PARAMS;
        let policy = Policy {
            from_daa: 1, notice: 1, hard: 6, material: 6, liability: 6, data: 1,
            reexecution: 1, filing: 1, adjudication: 1, inclusion: 1,
            daa_per_service_unit: 1, replay_units_per_daa: 9, network_stock_bytes: 1 << 20,
            evidence_bytes: 1, source_body_bytes: 1, max_position_tiles: 1,
        };
        let (_, compute, transient) = carrier_stage(params, "directCourt", &[36_000, LENGTH as u64], true).unwrap();
        let rate = winner_service_rate(params, 300, 3, 10, policy, (compute, transient), None).unwrap();
        assert!(rate.includes_transport(compute, transient));
        assert!(rate.transient_mass < params.max_block_mass);
        let limits = &crate::palw_qf1::tir_court::LIMITS;
        assert_eq!(rate.verification_units, 9 + limits.max_elements + limits.max_terms);
        for (_, c, t) in winner_contract_stage_masses(params, 300, 3, 10, true).unwrap() {
            assert!(rate.includes_transport(c, t));
        }
        let overflow = Policy { replay_units_per_daa: u64::MAX, ..policy };
        assert!(winner_service_rate(params, 300, 3, 10, overflow, (compute, transient), None).is_err());
    }

    #[test]
    fn covered_direct_filing_uses_both_complete_carriers_and_each_mass_axis() {
        let params = &crate::config::params::TESTNET_PARAMS;
        let disclosure = 137;
        let (_, compute_mass, transient_mass) =
            carrier_stage(params, "directCourt", &[TAG.len() as u64 + 65 + disclosure as u64, LENGTH as u64], true).unwrap();
        let rate = ServiceVector { compute_mass, transient_mass, verification_units: 1 };
        assert!(covered_filing_fits(params, disclosure, rate));
        assert!(!covered_filing_fits(params, disclosure, ServiceVector { compute_mass: compute_mass - 1, ..rate }));
        assert!(!covered_filing_fits(params, disclosure, ServiceVector { transient_mass: transient_mass - 1, ..rate }));
        assert!(!covered_filing_fits(params, disclosure + 1, rate));
        assert!(!covered_filing_fits(params, usize::MAX, rate));
    }
}
