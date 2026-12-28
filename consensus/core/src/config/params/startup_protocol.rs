//! Compiled Mainnet terms. Each fence is explicit. Neither a file overlay nor
//! a Testnet activation list can supply a missing release decision.
use super::{ForkActivation, Hash, Params};
use crate::{
    Hash64,
    palw_bond_budget_v1::first_lead,
    palw_court_capacity_v1::PalwCourtCapacityFenceV1,
    palw_tb1::{common_rebootstrap, mad2_profile::ModelGovernanceProfile, paid_profile::PaidTb1Profile},
};
use crate::{
    palw_g14_gates_v1::PalwG14ArmingRecordV1, palw_kernel_route_arming_v1::PalwKernelRouteArmingRecordV1,
    palw_rfc0018_v1::PalwRfc0018ArmingRecordV1,
};

pub(super) const APPROVED: Option<Protocol> = None;
const T13: Option<Protocol> = None;

pub(super) fn protocol_for(p: &Params) -> Option<Protocol> {
    let card = if p.net.is_mainnet() { APPROVED } else if p.uses_genesis_contract() { T13 } else { None };
    card.filter(|release| release.genesis == p.genesis.hash)
}

#[derive(Clone, Copy)]
pub(super) struct Protocol {
    genesis: Hash64,
    g14_records: &'static [PalwG14ArmingRecordV1],
    kernel_records: &'static [PalwKernelRouteArmingRecordV1],
    certification_records: &'static [PalwRfc0018ArmingRecordV1],
    /// Before the optional Falcon layer, whose own card checks both sides.
    params_id: Hash,
    schedule_id: Hash,
    kernel: ForkActivation,
    kernel_one: ForkActivation,
    public_filer: ForkActivation,
    held_da: ForkActivation,
    court: PalwCourtCapacityFenceV1,
    route: ForkActivation,
    certification: ForkActivation,
    model_one: ForkActivation,
    retention: ForkActivation,
    parents_first: ForkActivation,
    canonical_work: ForkActivation,
    exec_payload: Option<ForkActivation>,
}

// Public Mainnet never inherits T12 review records or private exceptions.
// The normal admission functions below still verify evidence and measurements.
impl Params {
    fn mainnet_protocol(&self) -> Option<Protocol> {
        protocol_for(self)
    }

    pub(crate) fn g14_arming_records(&self) -> &'static [PalwG14ArmingRecordV1] {
        if !self.uses_genesis_contract() {
            return crate::palw_g14_gates_v1::PALW_G14_ARMING_RECORDS_V1;
        }
        self.mainnet_protocol().map_or(&[], |release| release.g14_records)
    }

    pub(crate) fn kernel_arming_records(&self) -> &'static [PalwKernelRouteArmingRecordV1] {
        if !self.uses_genesis_contract() {
            return crate::palw_kernel_route_arming_v1::PALW_KERNEL_ROUTE_ARMING_RECORDS_V1;
        }
        self.mainnet_protocol().map_or(&[], |release| release.kernel_records)
    }

    pub(crate) fn certification_arming_records(&self) -> &'static [PalwRfc0018ArmingRecordV1] {
        if !self.uses_genesis_contract() {
            return crate::palw_rfc0018_v1::PALW_RFC0018_ARMING_RECORDS_V1;
        }
        self.mainnet_protocol().map_or(&[], |release| release.certification_records)
    }
}

fn check_review_set<T, F: Eq>(p: &Params, records: &[T], key: impl Fn(&T) -> (F, Hash64, u64, Option<u64>)) -> Result<(), String> {
    if records.is_empty() {
        return Err("missing Mainnet arming records".into());
    }
    for (index, record) in records.iter().enumerate() {
        let (fence, genesis, at, expected) = key(record);
        if genesis != p.genesis.hash || expected != Some(at) || records[..index].iter().any(|r| key(r).0 == fence) {
            return Err("duplicate, unrelated or mistimed Mainnet arming record".into());
        }
    }
    Ok(())
}

impl Protocol {
    pub(super) fn install(&self, p: &mut Params, governance: ModelGovernanceProfile) -> Result<(), String> {
        if !p.uses_genesis_contract()
            || self.genesis != p.genesis.hash
            || p.genesis.daa_score != 0
            || governance.full_protocol_daa != governance.activation_daa
        {
            return Err("Mainnet requires its exact Genesis and consistent full, admission and MAD2 boundaries".into());
        }
        // Full depends on admission, admission is bound to MAD2, and MAD2
        // may not precede Full. Keep each intermediate check in the normal
        // validators, including the measured capacity and review records.
        macro_rules! pin {
            ($field:ident, $value:expr) => {{
                let value = $value;
                if p.$field.is_some_and(|old| old != value) {
                    return Err(concat!("conflicting Mainnet release term: ", stringify!($field)).into());
                }
                p.$field = Some(value);
            }};
        }
        if self.canonical_work != ForkActivation::always()
            || p.palw_canonical_work != Some(self.canonical_work)
            || [
                self.kernel,
                self.kernel_one,
                self.public_filer,
                self.held_da,
                self.route,
                self.certification,
                self.model_one,
                self.retention,
                self.parents_first,
            ]
            .contains(&ForkActivation::never())
            || self.held_da.daa_score() < self.public_filer.daa_score()
        {
            return Err("Mainnet requires Genesis work and finite, ordered G14 and lane terms".into());
        }
        pin!(palw_probabilistic_constraints_v1, self.kernel);
        pin!(palw_kernel_route_panel_one_v1, self.kernel_one);
        pin!(palw_legacy_public_filer_v1, self.public_filer);
        // Each side needs the other in force on its first block.
        pin!(palw_court_outsider_lane_v1, self.public_filer);
        pin!(palw_legacy_held_da_v2, self.held_da);
        pin!(palw_court_capacity_v1, self.court);
        pin!(palw_g14_route_required_v1, self.route);
        pin!(palw_independently_work_certified_v1, self.certification);
        pin!(palw_model_panel_one_v1, self.model_one);
        pin!(palw_model_panel_one_retention_v1, self.retention);
        pin!(palw_lane_accept_parents_first, self.parents_first);
        if let Some(at) = self.exec_payload {
            if at == ForkActivation::never() || !crate::palw_exec_v2::palw_exec_payload_v2_armable_on(p) {
                return Err("Mainnet EXEC v2 requires a finite reviewed cut and public release approval".into());
            }
            pin!(palw_exec_payload_v2, at);
        } else if p.palw_exec_payload_v2_fence().is_some() {
            return Err("unexpected Mainnet EXEC v2 fence".into());
        }
        check_review_set(p, self.g14_records, |r| (r.fence, r.genesis, r.activation_daa, r.fence.armed(p).map(|at| at.daa_score())))
            .map_err(|e| format!("G14 and Court: {e}"))?;
        check_review_set(p, self.kernel_records, |r| {
            (r.fence, r.genesis, r.activation_daa, r.fence.armed(p).map(|at| at.daa_score()))
        })
        .map_err(|e| format!("kernel route: {e}"))?;
        check_review_set(p, self.certification_records, |r| (r.fence, r.genesis, r.activation_daa, r.fence.armed(p)))
            .map_err(|e| format!("certification: {e}"))?;
        p.sync_palw_legacy_public_filer_v1();
        p.sync_palw_2026_10_12_ruling_fences_v1();
        p.sync_palw_court_capacity_v1();
        p.sync_palw_rfc0018_v1();
        p.sync_palw_g14_gates_v1();
        p.sync_palw_exec_payload_v2();
        Ok(())
    }

    pub(super) fn verify_ids(&self, p: &Params) -> Result<(), String> {
        let params = p.consensus_params_id();
        let schedule = p.consensus_schedule_id();
        if (self.params_id, self.schedule_id) != (params, schedule) {
            return Err(format!("Mainnet release differs before Falcon: derived params={params}, schedule={schedule}"));
        }
        Ok(())
    }
}

/// Reproduce the exact typed suffix of the Genesis coinbase. This does not
/// grant a recovery mandate, produce a ballot or open a mining right.
pub fn mainnet_paid_payload(
    first: &first_lead::Policy,
    paid: &PaidTb1Profile,
    governance: ModelGovernanceProfile,
) -> Result<Vec<u8>, String> {
    paid_payload(crate::config::genesis::MAINNET_COINBASE_PREFIX, first, paid, governance)
}

fn paid_payload(prefix: &[u8], first: &first_lead::Policy, paid: &PaidTb1Profile, governance: ModelGovernanceProfile) -> Result<Vec<u8>, String> {
    if paid.activation_daa != governance.activation_daa
        || first.activation < paid.activation_daa
        || governance.full_protocol_daa != governance.activation_daa
    {
        return Err("inconsistent first Lead, paid TB1 and MAD2 cuts".into());
    }
    let mut payload = prefix.to_vec();
    payload.extend(first.genesis_trailer().map_err(|e| e.to_string())?);
    payload.extend(paid.genesis_trailer().map_err(|e| e.to_string())?);
    payload.extend(governance.autonomous_genesis_trailer().map_err(|e| e.to_string())?);
    Ok(payload)
}

pub(super) fn verify_paid(p: &Params) -> Result<(), String> {
    let paid = p.mainnet_paid_tb1_profile().ok_or("missing authenticated paid TB1 terms")?;
    let cut = paid.activation_daa;
    let governance = p.mainnet_model_profile_at(cut).ok_or("missing MAD2 governance at paid activation")?;
    let first = p.first_lead_genesis_policy().ok_or("missing FIRSTL01 policy")?;
    let payload = p.genesis.coinbase_payload;
    let prefix = if p.net == super::t13::NETWORK {
        super::t13::approved()?.prefix
    } else { crate::config::genesis::MAINNET_COINBASE_PREFIX };
    let expected = paid_payload(prefix, &first, paid, governance)?;
    if payload != expected.as_slice()
        || !p.autonomous_model_governance_at(cut)
        || p.palw_model_tier_v1.is_some()
        || p.palw_model_eligibility_v1.is_some()
        || p.palw_tb1_bootstrap_plan_at(cut) != Some(paid.predecessor_plan)
        || p.palw_tb1_panel_policy_at(cut) != Some(paid.panel.id())
        || p.palw_mad2_plan_at(cut) != Some(governance.admission_plan)
        || p.palw_paid_registration_target(cut) != Some((paid.difficulty, paid.target))
        || !p.palw_exec_service_active_at(cut)
        || common_rebootstrap::authorized_ruleset(p).is_none()
    {
        return Err("Mainnet Genesis does not resolve to the original TB1, PANEL, MAD2 and EXEC terms".into());
    }
    if let Some(before) = cut.checked_sub(1)
        && (p.palw_common_recovery_active_at(before)
            || p.palw_tb1_bootstrap_plan_at(before).is_some()
            || p.palw_tb1_panel_policy_at(before).is_some()
            || p.palw_paid_registration_target(before).is_some())
    {
        return Err("paid Mainnet terms leak across their activation boundary".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::params::{MAINNET_PARAMS, palw_t12_shipped_params};

    #[test]
    fn arming_reviews_cannot_cross_genesis_or_replace_a_fence() {
        let main = MAINNET_PARAMS;
        let other = palw_t12_shipped_params();
        let row = (1u8, main.genesis.hash, 11u64, Some(11u64));
        let check = |records: &[(u8, Hash64, u64, Option<u64>)]| check_review_set(&main, records, |&r| r);
        assert!(check(&[]).is_err());
        assert!(check(&[row]).is_ok());
        assert!(check(&[row, row]).is_err());
        assert!(check(&[(row.0, other.genesis.hash, row.2, row.3)]).is_err());
        assert!(check(&[(row.0, row.1, row.2, Some(12))]).is_err());
        assert!(check(&[(row.0, row.1, row.2, None)]).is_err());
        assert_eq!(other.g14_arming_records(), crate::palw_g14_gates_v1::PALW_G14_ARMING_RECORDS_V1);
        assert!(main.g14_arming_records().iter().all(|r| r.genesis == main.genesis.hash));
        assert!(main.kernel_arming_records().iter().all(|r| r.genesis == main.genesis.hash));
        assert!(main.certification_arming_records().iter().all(|r| r.genesis == main.genesis.hash));
    }
}
