//! Optional genesis-time configuration for a fresh, isolated paid rehearsal.
//! Not a migration descriptor. No T12 cut or public profile can be supplied here.
use super::{gc2_input::read_pinned_bytes, params::Params};
use crate::{
    Hash64,
    pq_accounts::{FalconSchedule, LaunchRules},
};
use kaspa_hashes::Hash;
use serde::Deserialize;
use std::{num::NonZeroU64, path::Path, sync::OnceLock};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Trial {
    version: u16,
    genesis: Hash64,
    prior_params_id: Hash,
    prior_schedule_id: Hash,
    activation_daa: u64,
    register_from: u64,
    spend_from: u64,
    generation: u64,
    suite: u32,
    slh_verify_gas: NonZeroU64,
    recovery_generation: u64,
    recovery_roster: Vec<Hash64>,
}

impl Trial {
    fn check(&self, genesis: Hash64, params: Hash, schedule: Hash, first: u64) -> Result<FalconSchedule, String> {
        if self.version != 1 || self.genesis != genesis || self.prior_params_id != params || self.prior_schedule_id != schedule {
            return Err("Falcon trial does not match this paid genesis and base profile".into());
        }
        let timing = FalconSchedule {
            genesis,
            generation: self.generation,
            suite: self.suite,
            register_from: self.register_from,
            spend_from: self.spend_from,
        };
        if self.activation_daa < first || !timing.valid(self.activation_daa) {
            return Err("expected paid protocol, PQ activation, registration and later Falcon spending".into());
        }
        Ok(timing)
    }

    fn roster(&self) -> Result<Vec<[u8; 64]>, String> {
        let keys: Vec<_> = self.recovery_roster.iter().map(|k| k.as_bytes()).collect();
        if !misaka_pq_auth::freeze::valid_roster(&keys) || keys.contains(&[0; 64]) {
            return Err("expected ordered distinct nonzero SLH recovery keys for 3f+1 seats".into());
        }
        Ok(keys)
    }
}

impl Params {
    /// Only the isolated, fresh-genesis setup can use this path. A live
    /// T12 migration requires its own checked descriptor and receipt.
    pub fn check_paid_falcon_restore(
        &self,
        state: &crate::palw_state_v2::PalwChainStateV2,
    ) -> Result<(), &'static str> {
        let native = self.native_pq_v1.is_some();
        self.check_native_pq_v1()?;
        let Some(profile) = self.native_pq_launch().filter(|p| native || p.falcon.is_some()) else {
            if self.is_paid_devnet() && let Some(route) = state.kernel_route_state_v1() {
                if self.native_pq_launch().is_none() && route.has_pq_authority_rows() {
                    return Err("paid registry has PQ authority without its original contract");
                }
                // Historical combined launches may carry native policies
                // without authorizing any Falcon bindings.
                if route.has_falcon_rows() {
                    return Err("paid registry has Falcon bindings without their original contract");
                }
            }
            return Ok(());
        };
        if !self.is_paid_devnet() || self.is_palw_testnet12_genesis() || self.t12_pq_rules.is_some() {
            return Err("expected a fresh paid PQ genesis");
        }
        if !native && !profile.falcon.is_some_and(|s| s.genesis == self.genesis.hash && s.valid(profile.activation_daa)) {
            return Err("paid Falcon schedule belongs to a different genesis or boundary");
        }
        let Some(route) = state.kernel_route_state_v1() else {
            return if state.last_point().is_some_and(|p| p.daa_score >= profile.activation_daa) {
                Err("missing activated paid PQ registry")
            } else {
                Ok(())
            };
        };
        let point = state.last_point().ok_or("missing paid PQ restore point")?;
        let domain = crate::palw_attempt_v2::palw_network_domain_v2_for(
            self.net.to_string().as_bytes(),
            Some(self.genesis.hash),
        );
        if route.header.policy.network_domain != domain.as_bytes() {
            return Err("paid PQ authority does not belong to this genesis");
        }
        if native {
            return route.check_fresh_native_registry(&profile, point.daa_score).map_err(|_| "paid native PQ registry differs from profile");
        }
        route.check_fresh_registry(&profile, point.daa_score).map_err(|_| "paid Falcon registry differs from profile")
    }

    /// Called before the independently pinned GC2 and common-role layers.
    /// The private DB owner marker binds the resulting full params ID.
    pub fn install_paid_falcon(&mut self, path: &Path, pin: &str) -> Result<serde_json::Value, String> {
        self.paid_devnet_manifest().ok_or("Falcon trial requires paid devnet-1")?;
        if self.native_pq_launch().is_some()
            || self.t12_pq_rules.is_some()
            || self.isolated_gc2_profile().is_some()
            || self.palw_common_role_release_v2.is_some()
            || self.palw_tb1_generation.is_some()
        {
            return Err("Falcon trial requires an unmodified paid base".into());
        }
        let raw = read_pinned_bytes(path, pin, 16_384)?;
        let trial: Trial = serde_json::from_slice(&raw).map_err(|e| format!("invalid Falcon trial: {e}"))?;
        let first = self.paid_pq_first_daa()?;
        let timing = trial.check(self.genesis.hash, self.consensus_params_id(), self.consensus_schedule_id(), first)?;
        let keys = trial.roster()?;
        // LaunchRules references process-lifetime pins. Bound storage to one
        // roster per private process and never silently substitute a prior one.
        static ROSTER: OnceLock<Vec<[u8; 64]>> = OnceLock::new();
        let roster = ROSTER.get_or_init(|| keys.clone());
        if roster != &keys {
            return Err("another recovery roster is already pinned by this process".into());
        }
        let mut next = self.clone();
        next.evm_pq_launch = Some(LaunchRules {
            falcon: Some(timing),
            activation_daa: trial.activation_daa,
            slh_verify_gas: trial.slh_verify_gas,
            contracts: &[],
            legacy_reserved: &[],
            recovery_roster: roster,
            recovery_generation: trial.recovery_generation,
        });
        next.validate_palw_v1().map_err(|e| e.to_string())?;
        next.validate_palw_v2().map_err(|e| e.to_string())?;
        *self = next;
        Ok(serde_json::json!({
            "inputSha256":pin, "genesis":timing.genesis, "priorParamsId":trial.prior_params_id,
            "priorScheduleId":trial.prior_schedule_id, "activationDaa":trial.activation_daa,
            "registerFrom":timing.register_from, "spendFrom":timing.spend_from,
            "suite":timing.suite, "generation":timing.generation, "recoverySeats":roster.len(),
            "recoveryGeneration":trial.recovery_generation, "slhVerifyGas":trial.slh_verify_gas.get(),
            "publicDeployment":false,
        }))
    }
}
