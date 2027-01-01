//! Native AccountPolicy and registered UTXO inputs. The authority table, dual
//! signatures, emergency roster and owner occupancy checks are shared. EVM
//! envelopes, execution, fees and sender authorization use evm_pq_launch only.
use super::Params;
use crate::pq_accounts::LaunchRules;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativePqV1 {
    pub activation_daa: u64,
    pub recovery_generation: u64,
    pub recovery_roster: &'static [[u8; 64]],
}

impl NativePqV1 {
    fn authority(self) -> LaunchRules {
        LaunchRules {
            activation_daa: self.activation_daa,
            recovery_generation: self.recovery_generation,
            recovery_roster: self.recovery_roster,
            falcon: None,
            // Not an EVM gas schedule. Never install this adapter in evm_pq_launch.
            slh_verify_gas: std::num::NonZeroU64::MAX,
            contracts: &[],
            legacy_reserved: &[],
        }
    }
}

impl Params {
    /// Historical combined launches continue to authorize native inputs.
    pub fn native_pq_launch(&self) -> Option<LaunchRules> {
        self.native_pq_v1.map(NativePqV1::authority).or(self.evm_pq_launch)
    }

    pub(crate) fn check_native_pq_v1(&self) -> Result<(), &'static str> {
        let Some(rules) = self.native_pq_v1 else {
            // A combined paid launch can arrive through a direct Config or
            // a restored profile without traversing the trial JSON loader.
            #[cfg(feature = "private-integration-config")]
            if self.is_paid_devnet()
                && let Some(launch) = self.evm_pq_launch.filter(|p| p.falcon.is_some())
                && launch.activation_daa < self.paid_pq_first_daa()?
            {
                return Err("paid Falcon activation precedes recovery, address occupancy or common protocol");
            }
            return Ok(());
        };
        if self.evm_pq_launch.is_some() || self.t12_pq_rules.is_some() {
            return Err("native PQ v1 cannot install or replace an EVM launch");
        }
        if !self.is_paid_devnet() || self.is_palw_testnet12_genesis() {
            return Err("native PQ v1 requires a fresh isolated paid genesis");
        }
        #[cfg(feature = "private-integration-config")]
        self.check_paid_native_daa(rules.activation_daa)?;
        rules.authority().validate_pins()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::params::{DEVNET_PARAMS, palw_t12_shipped_params};

    #[test]
    fn native_only_activation_does_not_arm_evm_or_reuse_its_identity() {
        let mut params = DEVNET_PARAMS;
        let prior = params.consensus_params_id();
        let schedule = params.consensus_schedule_id();
        let rules = NativePqV1 { activation_daa: 100, recovery_generation: 1, recovery_roster: &[[1; 64], [2; 64], [3; 64], [4; 64]] };
        params.native_pq_v1 = Some(rules);
        let native = params.consensus_params_id();
        let cuts = params.consensus_schedule_id();
        assert_ne!(native, prior);
        assert_ne!(cuts, schedule);
        for daa in [99, 100, 101] {
            assert_eq!(params.native_pq_launch().is_some_and(|p| daa >= p.activation_daa), daa >= 100);
            assert!(params.evm_pq_launch.is_none());
        }
        assert!(params.native_pq_launch().unwrap().falcon.is_none());
        params.native_pq_v1.as_mut().unwrap().recovery_generation += 1;
        assert_ne!(params.consensus_params_id(), native);
        assert_eq!(params.consensus_schedule_id(), cuts);
        params.native_pq_v1 = Some(NativePqV1 { activation_daa: 101, ..rules });
        assert_ne!(params.consensus_schedule_id(), cuts);
        params.evm_pq_launch = Some(rules.authority());
        assert!(params.check_native_pq_v1().is_err());
        params.native_pq_v1 = None;
        assert_eq!(params.native_pq_launch(), params.evm_pq_launch);
        assert_ne!(params.consensus_params_id(), native);
        assert_ne!(params.consensus_schedule_id(), cuts);
        params.evm_pq_launch = None;
        assert_eq!(params.consensus_params_id(), prior);
        assert_eq!(params.consensus_schedule_id(), schedule);

        let mut public = palw_t12_shipped_params();
        public.native_pq_v1 = Some(rules);
        assert!(super::super::checked_t12_fence(&public).is_err());
        assert!(public.validated_runtime_params().is_err());
    }
}
