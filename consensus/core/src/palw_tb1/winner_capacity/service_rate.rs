//! Protected service for one winning slot. A reservation serves a complete native
//! stage at a time. A second stage for this slot consumes a later opportunity.
use super::*;
use crate::palw_tb1::{qf1_terminal_carrier::TAG, winner_clock::Policy};

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, borsh::BorshSerialize, borsh::BorshDeserialize, serde::Serialize, serde::Deserialize,
)]
pub struct ServiceVector {
    pub compute_mass: u64,
    pub transient_mass: u64,
    pub verification_units: u64,
}

impl ServiceVector {
    /// The shared-stage contract carries the consent and archive-independent award
    /// reference on the same block as the normal worker's other transactions.
    pub fn include_shared_worker_groups(
        &mut self,
        params: &Params,
        context_bytes: usize,
        job_tokens: u32,
    ) -> Result<[(&'static str, u64, u64); 2], &'static str> {
        let panel = super::super::panel_reply_carrier::TAG.len() + MLDSA87_PUBKEY_LEN + MLDSA87_SIGNATURE_LEN;
        let reference = LENGTH as u64;
        let award_reference = reference
            .checked_add(u64::try_from(context_bytes).map_err(|_| "winner reference overflow")?)
            .ok_or("winner reference overflow")?;
        let approval = [panel as u64, reference, crate::palw_bmr1_consent::Responsibility::PAYLOAD_BYTES as u64];
        let award = [
            crate::palw_state_v2::moe3_award::TAG.len() as u64,
            award_reference,
            super::super::qf1_work_carrier::TAG.len() as u64 + 4 * u64::from(job_tokens),
        ];
        let groups =
            [carrier_stage(params, "bondedPanelApproval", &approval, true)?, carrier_stage(params, "fundedAward", &award, true)?];
        for (_, compute, transient) in groups {
            self.compute_mass = self.compute_mass.max(compute);
            self.transient_mass = self.transient_mass.max(transient);
        }
        Ok(groups)
    }

    /// Native estimated serialized bytes available in this stage. Consensus
    /// computes transient Mass as this size times a network-wide constant.
    pub fn included_byte_limit(self) -> u64 {
        self.transient_mass / crate::constants::TRANSIENT_BYTE_TO_MASS_FACTOR
    }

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
    params: &Params,
    context_bytes: usize,
    job_tokens: u32,
    trace_leaves: u64,
    policy: Policy,
    mandatory_direct: (u64, u64),
    split: Option<super::SplitFilingPolicy>,
) -> Result<ServiceVector, &'static str> {
    winner_service_rate_for(params, context_bytes, job_tokens, trace_leaves, policy, mandatory_direct, split, false)
}

pub fn winner_service_rate_gc2(
    params: &Params,
    context_bytes: usize,
    job_tokens: u32,
    trace_leaves: u64,
    policy: Policy,
    mandatory_direct: (u64, u64),
    split: Option<super::SplitFilingPolicy>,
) -> Result<ServiceVector, &'static str> {
    winner_service_rate_for(params, context_bytes, job_tokens, trace_leaves, policy, mandatory_direct, split, true)
}

fn winner_service_rate_for(
    params: &Params,
    context_bytes: usize,
    job_tokens: u32,
    trace_leaves: u64,
    policy: Policy,
    mandatory_direct: (u64, u64),
    split: Option<super::SplitFilingPolicy>,
    gc2: bool,
) -> Result<ServiceVector, &'static str> {
    if !policy.valid() {
        return Err("invalid winner service clock");
    }
    let stages = winner_contract_stage_masses_for(params, context_bytes, job_tokens, trace_leaves, true, gc2)?;
    let supplier =
        supplier_original_stage_for(params, context_bytes, params.palw_qf1_supplier_attribution.is_some(), gc2.then_some(job_tokens))?;
    let (compute, transient) = mandatory_direct;
    if compute == 0 || transient == 0 || compute.max(transient) > params.max_block_mass {
        return Err("invalid mandatory Court filing Mass");
    }
    let direct = ("mandatoryDirectCourt", compute, transient);
    let limits = &crate::palw_qf1::tir_court::LIMITS;
    let verification_units = policy
        .replay_units_per_daa
        .checked_add(limits.max_elements)
        .and_then(|n| n.checked_add(limits.max_terms))
        .ok_or("winner verification rate overflow")?;
    // Like independent-witness streams below, the new O2 declaration pays
    // for its additional canonical wire bytes in the shared verification axis.
    // This is new-contract capacity accounting; legacy vectors are unchanged.
    let verification_units = if gc2 {
        let annex = u64::try_from(crate::palw_gc2::original::annex_bytes_for_job(job_tokens)?)
            .map_err(|_| "GC2 Original verification size overflow")?;
        verification_units.checked_add(annex).ok_or("GC2 Original verification rate overflow")?
    } else {
        verification_units
    };
    let mut rate = ServiceVector { verification_units, ..Default::default() };
    for (_, compute, transient) in stages.into_iter().chain([supplier, direct]) {
        rate.compute_mass = rate.compute_mass.max(compute);
        rate.transient_mass = rate.transient_mass.max(transient);
    }
    if let Some(split) = split {
        if !split.valid() {
            return Err("invalid split witness service policy");
        }
        let overhead = crate::palw_tb1::split_filing::SPLIT_HEADER_BYTES as u64;
        let (_, compute, transient) =
            carrier_stage(params, "independentWitnessPart", &[overhead + u64::from(split.chunk_bytes), LENGTH as u64], true)?;
        // Stages inside one signed slot are serial, so the slot keeps their maximum.
        // Shared-calendar admission places slots on distinct marker turns, so those
        // Mass peaks are not simultaneous. Verification units remain additive.
        rate.compute_mass = rate.compute_mass.max(compute);
        rate.transient_mass = rate.transient_mass.max(transient);
        // Count all bytes hashed/assembled at final-part admission, including
        // a manifest-sized traversal allowance per part. The original vector
        // already includes one bounded Court adjudication and ongoing replay.
        let chunks = u64::from(split.witness_bytes.div_ceil(split.chunk_bytes));
        let stream = chunks
            .checked_mul(overhead)
            .and_then(|n| n.checked_add(u64::from(split.witness_bytes)))
            .ok_or("independent witness verification cost overflows")?;
        rate.verification_units =
            rate.verification_units.checked_add(stream).ok_or("independent witness verification budget overflows")?;
    }
    Ok(rate)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_worker_groups_price_the_actual_approval_and_award_carriers() {
        use crate::{Hash64, palw_bmr1_consent::Responsibility, palw_state_v2::PalwBondKeyV2, tx::TransactionOutpoint};
        let id = Hash64::default();
        let terms = Responsibility {
            chain: [0; 64],
            profile: id,
            claim: id,
            original_block: id,
            execution: id,
            model: id,
            certificate: id,
            duty: [0; 64],
            actor: id,
            bond: PalwBondKeyV2(TransactionOutpoint::default()),
            lot: 1,
            cap: 2,
            until_exclusive: 3,
        };
        let key = libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey::new([0; MLDSA87_PUBKEY_LEN]);
        let sig = libcrux_ml_dsa::ml_dsa_87::MLDSA87Signature::new([0; MLDSA87_SIGNATURE_LEN]);
        let consent = terms.payload(&key, &sig, &sig);
        assert_eq!(consent.len(), Responsibility::PAYLOAD_BYTES);
        let params = &crate::config::params::TESTNET_PARAMS;
        let reply = crate::palw_tb1::panel_reply_carrier::encode_panel_replies(&[(&key, &sig)]);
        let approved = carrier_stage(params, "approval", &[reply.len() as u64, LENGTH as u64, consent.len() as u64], true).unwrap();
        let award = carrier_stage(params, "award", &[8, LENGTH as u64 + 25000, 8 + 4 * 23], true).unwrap();
        let mut rate = ServiceVector::default();
        rate.include_shared_worker_groups(params, 25000, 23).unwrap();
        assert_eq!((rate.compute_mass, rate.transient_mass), (approved.1.max(award.1), approved.2.max(award.2)));
    }

    #[test]
    fn byte_limit_uses_only_the_transient_axis() {
        let factor = crate::constants::TRANSIENT_BYTE_TO_MASS_FACTOR;
        let rate = ServiceVector { compute_mass: 1, transient_mass: factor * 17 + factor - 1, verification_units: 9 };
        assert_eq!(rate.included_byte_limit(), 17);
    }

    #[test]
    fn slot_rate_preserves_unfragmentable_filings_and_leaves_native_capacity() {
        let params = &crate::config::params::TESTNET_PARAMS;
        let policy = Policy {
            from_daa: 1,
            notice: 1,
            hard: 6,
            material: 6,
            liability: 6,
            data: 1,
            reexecution: 1,
            filing: 1,
            adjudication: 1,
            inclusion: 1,
            daa_per_service_unit: 1,
            replay_units_per_daa: 9,
            network_stock_bytes: 1 << 20,
            evidence_bytes: 1,
            source_body_bytes: 1,
            max_position_tiles: 1,
        };
        let (_, compute, transient) = carrier_stage(params, "directCourt", &[36_000, LENGTH as u64], true).unwrap();
        let rate = winner_service_rate(params, 300, 3, 10, policy, (compute, transient), None).unwrap();
        assert!(rate.includes_transport(compute, transient));
        assert!(rate.transient_mass < params.max_block_mass);
        let limits = &crate::palw_qf1::tir_court::LIMITS;
        assert_eq!(rate.verification_units, 9 + limits.max_elements + limits.max_terms);
        let gc2 = winner_service_rate_gc2(params, 300, 3, 10, policy, (compute, transient), None).unwrap();
        assert_eq!(gc2.verification_units, rate.verification_units + (4961 + 4 * 3));
        assert!(gc2.compute_mass >= rate.compute_mass && gc2.transient_mass >= rate.transient_mass);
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
