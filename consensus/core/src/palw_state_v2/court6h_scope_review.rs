//! Project only authenticated pending books and rebound live Court phases.
//! Separate groupings of the same obligations must never be added together.
use super::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
struct Usage {
    count: u64,
    service: ServiceVector,
    material: u128,
    reward: u128,
    original_payload: u128,
}
impl Usage {
    fn add(&mut self, turn: ServiceVector, material: u64, reward: u64, payload: u64) -> io::Result<()> {
        self.count = self.count.checked_add(1).ok_or_else(invalid)?;
        self.service = add_service(self.service, turn)?;
        self.material = self.material.checked_add(material.into()).ok_or_else(invalid)?;
        self.reward = self.reward.checked_add(reward.into()).ok_or_else(invalid)?;
        self.original_payload = self.original_payload.checked_add(payload.into()).ok_or_else(invalid)?;
        Ok(())
    }
    fn view(&self) -> Value {
        json!({"owners":self.count,"computeMass":self.service.compute_mass.to_string(),
               "transientMass":self.service.transient_mass.to_string(),
               "verificationUnits":self.service.verification_units.to_string(),
               "courtMaterialCapBytes":self.material.to_string(),
               "originalPayloadCapBytes":self.original_payload.to_string(),
               "originalRewardQuoteSompi":self.reward.to_string()})
    }
}

#[derive(Default)]
struct Scope {
    phases: BTreeSet<u16>,
    models: BTreeMap<Hash64, Usage>,
    payers: BTreeMap<Hash64, Usage>,
    leases: BTreeMap<Hash64, Usage>,
    deadlines: BTreeMap<Option<u64>, Usage>,
}
impl Scope {
    fn insert(&mut self, state: &PalwChainStateV2, id: Hash64, target: Option<u64>) -> io::Result<()> {
        let b = book(state, id)?.ok_or_else(invalid)?;
        let row = state.fast_cycle_offer(id)?.ok_or_else(invalid)?;
        if !self.phases.insert(b.phase) {
            return Err(invalid());
        }
        for group in [
            self.models.entry(row.offer.job.class_id).or_default(),
            self.payers.entry(row.fee_payer).or_default(),
            self.leases.entry(b.lease).or_default(),
            self.deadlines.entry(target).or_default(),
        ] {
            group.add(
                b.policy.per_turn,
                b.policy.work_material_cap().map_err(|_| invalid())?,
                row.reserved_reward_sompi,
                row.offer.original_fee.envelope.max_payload_bytes,
            )?;
        }
        Ok(())
    }
    fn view(&self) -> Value {
        fn entries(rows: &BTreeMap<Hash64, Usage>) -> Vec<Value> {
            rows.iter().map(|(id, usage)| json!({"id":id,"usage":usage.view()})).collect()
        }
        let targets: Vec<_> =
            self.deadlines.iter().map(|(target, usage)| json!({"inclusionEndMs":target,"usage":usage.view()})).collect();
        json!({"byModel":entries(&self.models),"byOriginalFeePayer":entries(&self.payers),
               "byServiceLease":entries(&self.leases),"byCourtTarget":targets,
               "qualification":"Alternative groupings of live Court service owners. A null target retains service before the public window opens. Signed payload and reward quotes are not remaining balances. The global phase and service limits cover coincident targets."})
    }
}

impl PalwChainStateV2 {
    /// Never charge an accepted Job another Court phase at Miner admission.
    pub(crate) fn fast_review_owns_court(&self, id: Hash64, claim: Hash64) -> io::Result<bool> {
        let Some(route) = &self.kernel_route else { return Ok(false) };
        let Some(c) = checked_contract(route, claim)? else { return Ok(false) };
        let Some(b) = book(self, id)? else { return Ok(false) };
        Ok(matches!(read::<End>(route,END,id)?,Some(End::Rebound{claim:owner,block}) if owner==claim && block==c.original_block)
            && c.service_phase == b.phase
            && c.court == b.policy
            && read::<bool>(route, ACTIVE_SERVICE, claim)? == Some(true)
            && read::<bool>(route, ACTIVE_STOCK, claim)? == Some(true))
    }
    pub(crate) fn fast_court_scope_review(&self) -> io::Result<Value> {
        let (count, _) = self.fast_court_reserved_service()?;
        let mut scope = Scope::default();
        if let Some(route) = &self.kernel_route {
            for prefix in [ACTIVE, ACTIVE_SERVICE] {
                for ((_, k), _) in
                    route.aux.range((TABLE, prefix.to_vec())..).take_while(|((t, k), _)| *t == TABLE && k.starts_with(prefix))
                {
                    let id = Hash64::from_bytes(k[prefix.len()..].try_into().map_err(|_| invalid())?);
                    if prefix == ACTIVE {
                        scope.insert(self, id, None)?;
                    } else {
                        let c = checked_contract(route, id)?.ok_or_else(invalid)?;
                        let offer = self.fast_cycle_offer_for_terms(&c.terms)?.ok_or_else(invalid)?;
                        let stages =
                            self.fast_public_window(id)?.map(|w| c.court.stages(w.opened_ms)).transpose().map_err(|_| invalid())?;
                        scope.insert(self, offer.id(), stages.map(|s| s.inclusion_end_ms))?;
                    }
                }
            }
        }
        if scope.phases.len() != count {
            return Err(invalid());
        }
        Ok(scope.view())
    }
}

#[test]
fn simultaneous_targets_sum_service_without_charging_unopened_windows() {
    let mut scope = Scope::default();
    let turn = ServiceVector { compute_mass: 4, transient_mass: 6, verification_units: 7 };
    for target in [Some(900), Some(900), None] {
        scope.deadlines.entry(target).or_default().add(turn, 10, 12, 15).unwrap();
    }
    let view = scope.view();
    assert!(view["byCourtTarget"][0]["inclusionEndMs"].is_null());
    assert_eq!(view["byCourtTarget"][0]["usage"]["owners"], 1);
    let usage = &view["byCourtTarget"][1]["usage"];
    assert_eq!(usage["owners"], 2);
    assert_eq!(usage["verificationUnits"], "14");
    assert_eq!(usage["originalPayloadCapBytes"], "30");
    assert_eq!(usage["courtMaterialCapBytes"], "20");
    assert!(scope.deadlines.entry(None).or_default().add(ServiceVector { compute_mass: u64::MAX, ..turn }, 1, 1, 1).is_err());
}
