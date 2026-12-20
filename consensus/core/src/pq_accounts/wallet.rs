//! Read-only projection for selected wallet preflight. No additional persisted rows.
use super::{FalconSchedule, LaunchRules, internal_address, protocol_address};
use crate::{
    Hash64,
    evm::{EvmAddress, EvmU256, WMISAKA_ADDRESS},
    palw_kernel_route_v1::PalwKernelRouteStateV1,
};
use serde::{Deserialize, Serialize};

// Null is explicit absence. A missing field is an incomplete response.
fn required_option<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    Option::<T>::deserialize(d)
}

/// Public wallet reads require the same approved descriptor as the node.
/// An advertised suite or an arbitrary override alone is insufficient.
pub fn reader_launch(params: &crate::config::params::Params) -> Option<LaunchRules> {
    let launch = params.evm_pq_launch?;
    let schedule = launch.falcon?;
    if schedule.genesis != params.genesis.hash || !schedule.valid(launch.activation_daa) {
        return None;
    }
    if !params.is_paid_devnet() {
        crate::config::params::pq_fence::checked_t12_fence(params).ok()??;
    }
    Some(launch)
}

pub const VIEW: &str = "paid-pq-account-v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Authority {
    pub generation: u64,
    pub key_commitment: Hash64,
    pub dual_required: bool,
    #[serde(deserialize_with = "required_option")]
    pub falcon: Option<(u64, Hash64)>,
}

impl Authority {
    pub fn read(registry: &PalwKernelRouteStateV1, owner: Hash64, schedule: FalconSchedule) -> std::io::Result<Option<Self>> {
        let network = Hash64::from_bytes(registry.header.policy.network_domain);
        let address = internal_address(network, owner);
        Ok(registry.evm_binding(owner, address, Some(schedule))?.map(|(a, key)| Self {
            generation: a.generation,
            key_commitment: a.key_commitment,
            dual_required: a.require_both_for_spend,
            falcon: key.map(|k| (k.generation, k.key_digest)),
        }))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Snapshot {
    pub selected: Hash64,
    pub daa: u64,
    pub network: Hash64,
    pub owner: Hash64,
    pub address: EvmAddress,
    pub normal_active: bool,
    #[serde(deserialize_with = "required_option")]
    pub account: Option<Authority>,
    pub evm_exists: bool,
    pub balance: EvmU256,
    pub nonce: u64,
    pub deposit_locked: bool,
    pub position_or_settlement: bool,
}

impl Snapshot {
    pub fn check(&self, tip: Hash64, daa: u64, network: Hash64, owner: Hash64, profile: &LaunchRules) -> Result<(), &'static str> {
        if (self.selected, self.daa, self.network, self.owner) != (tip, daa, network, owner)
            || self.address.as_bytes() != internal_address(network, owner)
            || daa < profile.activation_daa
            || (!self.evm_exists && (self.nonce != 0 || self.balance != EvmU256::ZERO))
        {
            return Err("wrong selected account, address, balance or activation");
        }
        Ok(())
    }

    pub fn enrollment_vacant(&self, profile: &LaunchRules) -> bool {
        let address = self.address.as_bytes();
        self.account.is_none()
            && !self.evm_exists
            && !self.deposit_locked
            && !self.position_or_settlement
            && self.address != WMISAKA_ADDRESS
            && !protocol_address(address)
            && profile.legacy_reserved.binary_search(&address).is_err()
            && !profile.contracts.iter().any(|p| p.address == address)
    }
}

#[cfg(test)]
mod reader_tests {
    use super::*;

    #[test]
    fn falcon_reader_rejects_an_unapproved_testnet_override() {
        let mut params = crate::config::params::palw_t12_shipped_params();
        params.t12_pq_rules = None;
        params.evm_pq_launch = Some(LaunchRules {
            falcon: Some(FalconSchedule {
                genesis: params.genesis.hash,
                generation: 1,
                suite: 42,
                register_from: 5,
                spend_from: 10,
            }),
            activation_daa: 4,
            slh_verify_gas: std::num::NonZeroU64::new(500_000).unwrap(),
            contracts: &[],
            legacy_reserved: &[],
            recovery_roster: &[],
            recovery_generation: 0,
        });
        assert!(reader_launch(&params).is_none());
    }
}
