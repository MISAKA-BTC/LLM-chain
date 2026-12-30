//! Independent genesis pin for rehearsing native AccountPolicy on paid devnet.
use super::{
    gc2_input::read_pinned_bytes,
    params::{Params, pq_fence::NativePqV1},
};
use crate::Hash64;
use kaspa_hashes::Hash;
use serde::Deserialize;
use std::{path::Path, sync::OnceLock};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Trial {
    version: u16,
    genesis: Hash64,
    prior_params_id: Hash,
    prior_schedule_id: Hash,
    activation_daa: u64,
    recovery_generation: u64,
    recovery_roster: Vec<Hash64>,
}

impl Params {
    /// Both private trials require the selected EVM address-occupancy
    /// view. An unscheduled lane is not evidence that an owner is vacant.
    pub(crate) fn paid_pq_first_daa(&self) -> Result<u64, &'static str> {
        let manifest = self.paid_devnet_manifest().ok_or("missing paid genesis")?;
        if self.evm_activation_daa_score == u64::MAX {
            return Err("paid PQ enrollment requires a scheduled EVM address-occupancy view");
        }
        let protocol = self.palw_current_protocol_cut().ok_or("missing common protocol")?;
        Ok(manifest.recovery_daa().max(self.evm_activation_daa_score).max(protocol))
    }

    pub(crate) fn check_paid_native_daa(&self, activation: u64) -> Result<(), &'static str> {
        if matches!(activation, 0 | u64::MAX) {
            return Err("native PQ v1 requires a finite activation after genesis");
        }
        if activation < self.paid_pq_first_daa()? {
            return Err("native PQ v1 requires recovery, address occupancy and common protocol");
        }
        Ok(())
    }

    pub fn install_paid_native_pq(&mut self, path: &Path, pin: &str) -> Result<serde_json::Value, String> {
        if !self.is_paid_devnet()
            || self.native_pq_launch().is_some()
            || self.t12_pq_rules.is_some()
            || self.isolated_gc2_profile().is_some()
            || self.palw_common_role_release_v2.is_some()
            || self.palw_tb1_generation.is_some()
        {
            return Err("native PQ trial requires a fresh isolated paid base".into());
        }
        let raw = read_pinned_bytes(path, pin, 16_384)?;
        let trial: Trial = serde_json::from_slice(&raw).map_err(|e| format!("invalid native PQ trial: {e}"))?;
        if trial.version != 1
            || trial.genesis != self.genesis.hash
            || trial.prior_params_id != self.consensus_params_id()
            || trial.prior_schedule_id != self.consensus_schedule_id()
        {
            return Err("native PQ trial does not match the paid genesis or base profile".into());
        }
        // A rejected activation must not pin the wrong roster for a retry.
        self.check_paid_native_daa(trial.activation_daa)?;
        let keys: Vec<_> = trial.recovery_roster.iter().map(|k| k.as_bytes()).collect();
        if !misaka_pq_auth::freeze::valid_roster(&keys) || keys.contains(&[0; 64]) {
            return Err("invalid native PQ trial recovery roster".into());
        }
        static ROSTER: OnceLock<Vec<[u8; 64]>> = OnceLock::new();
        let roster = ROSTER.get_or_init(|| keys.clone());
        if roster != &keys {
            return Err("another native PQ recovery roster is already pinned".into());
        }
        let mut next = self.clone();
        next.native_pq_v1 = Some(NativePqV1 {
            activation_daa: trial.activation_daa,
            recovery_generation: trial.recovery_generation,
            recovery_roster: roster,
        });
        next.validate_palw_v1().map_err(|e| e.to_string())?;
        next.validate_palw_v2().map_err(|e| e.to_string())?;
        *self = next;
        Ok(serde_json::json!({
            "inputSha256":pin, "genesis":trial.genesis, "priorParamsId":trial.prior_params_id,
            "priorScheduleId":trial.prior_schedule_id, "activationDaa":trial.activation_daa,
            "recoverySeats":roster.len(), "recoveryGeneration":trial.recovery_generation,
            "paramsId":self.consensus_params_id(),"scheduleId":self.consensus_schedule_id(),
            "nativePqVersion":1, "evmPq":false, "publicDeployment":false
        }))
    }
}
