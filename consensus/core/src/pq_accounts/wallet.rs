//! Read-only projection for selected wallet preflight. No additional persisted rows.
use super::{FalconSchedule, LaunchRules, internal_address, protocol_address};
use crate::{
    Hash64,
    evm::{EvmAddress, EvmU256, MAX_EVM_ACCEPTED_GAS_PER_CHAIN_BLOCK, WMISAKA_ADDRESS},
    palw_kernel_route_v1::PalwKernelRouteStateV1,
};
use kaspa_math::Uint256;
use misaka_pq_auth::evm::{EvmRequest, SpendContext, falcon512::CallResources};
use serde::{Deserialize, Serialize};

pub mod public_keys;

/// No items in an ordinary build. This module has no wire representation.
pub mod isolated_owner {
    #[cfg(feature = "private-integration-config")]
    mod review;
    #[cfg(feature = "private-integration-config")]
    pub use review::*;
}

// Null is explicit absence. A missing field is an incomplete response.
fn required_option<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    Option::<T>::deserialize(d)
}

/// Public wallet reads require the same approved descriptor as the node.
/// An advertised suite or an arbitrary override alone is insufficient.
pub fn reader_launch(params: &crate::config::params::Params) -> Option<LaunchRules> {
    let launch = params.evm_pq_launch?;
    launch.validate_pins().ok()?;
    let schedule = launch.falcon?;
    if schedule.genesis != params.genesis.hash {
        return None;
    }
    let fence = crate::config::params::pq_fence::checked_t12_fence(params).ok()?;
    if params.uses_genesis_contract() {
        return crate::config::params::pq_fence::mainnet::checked(params).ok()?;
    }
    if !params.is_paid_devnet() {
        fence?;
    }
    Some(launch)
}

pub const VIEW: &str = "paid-pq-account-v1";
pub const NATIVE_VIEW: &str = "paid-native-pq-account-v1";

/// Never fall back from one wallet profile to another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reader {
    Falcon,
    Native,
}

impl Reader {
    pub fn from_view(view: &str) -> Option<Self> {
        match view {
            VIEW => Some(Self::Falcon),
            NATIVE_VIEW => Some(Self::Native),
            _ => None,
        }
    }

    pub fn launch(self, params: &crate::config::params::Params) -> Option<LaunchRules> {
        match self {
            Self::Falcon => reader_launch(params),
            Self::Native => {
                params.native_pq_v1?;
                params.check_native_pq_v1().ok()?;
                params.native_pq_launch()
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Authority {
    pub generation: u64,
    pub key_commitment: Hash64,
    pub dual_required: bool,
    #[serde(deserialize_with = "required_option")]
    pub falcon: Option<(u64, Hash64)>,
}

/// A retained Falcon row can outlive its account generation. Only the
/// existing evm_binding path decides which key is currently bound.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FalconRegistration {
    pub account_generation: u64,
    pub policy_generation: u64,
    pub suite: u32,
    pub key_generation: u64,
    pub key_digest: Hash64,
}

impl FalconRegistration {
    pub fn retained(
        registry:&PalwKernelRouteStateV1, owner:Hash64,
    ) -> std::io::Result<Option<Self>> {
        let network=Hash64::from_bytes(registry.header.policy.network_domain);
        let address=internal_address(network,owner);
        let account=registry.pq_account(owner,address)?;
        let Some(((bound,account_generation,policy_generation,suite),(key_generation,key_digest)))=
            registry.checked_falcon_row(address,account)? else { return Ok(None) };
        if bound!=owner {return Err(std::io::ErrorKind::InvalidData.into())}
        Ok(Some(Self{account_generation,policy_generation,suite,key_generation,key_digest}))
    }
}

impl Authority {
    pub fn read(registry: &PalwKernelRouteStateV1, owner: Hash64, schedule: FalconSchedule) -> std::io::Result<Option<Self>> {
        Self::read_for(registry, owner, Some(schedule))
    }

    pub fn read_for(registry: &PalwKernelRouteStateV1, owner: Hash64, schedule: Option<FalconSchedule>) -> std::io::Result<Option<Self>> {
        let network = Hash64::from_bytes(registry.header.policy.network_domain);
        let address = internal_address(network, owner);
        let row = registry.evm_binding(owner, address, schedule)?;
        if row.is_none() {
            if registry.pq_address_bound(address)? {
                return Err(std::io::Error::other("PQ address occupied by another owner"));
            }
            // A missing owner must not be presented as an enrollment slot
            // when the selected registry still holds an EVM key there.
            registry.checked_falcon_row(address, None)?;
        }
        Ok(row.map(|(a, key)| Self {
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

/// Read an existing, branch-local stop decision. No new authorization, fee
/// carrier, registry row or codec is introduced by this projection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Freeze {
    pub roster_generation: u64,
    pub signed_parent: Hash64,
    pub boundary: u64,
    pub decision: Hash64,
}

impl Freeze {
    /// Admission and wallet observations must agree on the complete selected
    /// decision, including its original roster, signed parent and boundary.
    pub fn normal_active(registry: &PalwKernelRouteStateV1, profile: &LaunchRules, daa: u64) -> std::io::Result<bool> {
        let freeze = Self::read(registry, profile)?;
        Ok(daa >= profile.activation_daa && freeze.is_none_or(|row| daa < row.boundary))
    }

    pub fn read(registry: &PalwKernelRouteStateV1, profile: &LaunchRules) -> std::io::Result<Option<Self>> {
        let Some(raw) = registry.aux.get(&(super::TABLE, super::FREEZE.to_vec())) else {
            return Ok(None);
        };
        let row: super::FreezeRecord = borsh::from_slice(raw)?;
        let context = misaka_pq_auth::freeze::FreezeContext {
            network: Hash64::from_bytes(registry.header.policy.network_domain),
            parent: row.signed_parent, generation: profile.recovery_generation, recovery_keys: profile.recovery_roster,
        };
        if row.roster_generation != profile.recovery_generation || row.signed_parent == Hash64::default()
            || row.boundary <= profile.activation_daa || context.message(row.boundary) != Some(row.decision)
        {
            return Err(std::io::Error::other("selected freeze differs from approved profile"));
        }
        Ok(Some(Self { roster_generation: row.roster_generation, signed_parent: row.signed_parent,
            boundary: row.boundary, decision: row.decision }))
    }
}

/// Event identifier shared by the read-only wallet and the RPC projection.
pub fn action_queued_topic() -> kaspa_hashes::EvmH256 {
    use sha3::{Digest, Keccak256};
    kaspa_hashes::EvmH256::from_bytes(Keccak256::digest(b"ActionQueued(address,uint8,bytes)").into())
}

/// Signed EVM maximum, in wei. No local verification tariff or cache
/// discount enters this bound. The actual debit depends on execution.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CallQuote {
    pub resources: CallResources,
    pub gas_fee_cap: EvmU256,
    pub maximum_debit: EvmU256,
}

pub use super::call_limit;

pub fn quote_call(request: &EvmRequest<'_>) -> Result<CallQuote, &'static str> {
    let resources = CallResources::measure(request, call_limit()).ok_or("invalid Falcon size or fees")?;
    if request.nonce == u64::MAX || !(resources.intrinsic_gas..=MAX_EVM_ACCEPTED_GAS_PER_CHAIN_BLOCK).contains(&request.gas_limit) {
        return Err("invalid Falcon nonce or gas limit");
    }
    let (gas, carry) = Uint256::from_u128(request.max_fee).overflowing_mul_u64(request.gas_limit);
    let (total, overflow) = gas.overflowing_add(Uint256::from_be_bytes(request.value));
    if carry || overflow {
        return Err("Falcon maximum debit overflow");
    }
    Ok(CallQuote {
        resources,
        gas_fee_cap: EvmU256::from_be_bytes(gas.to_be_bytes()),
        maximum_debit: EvmU256::from_be_bytes(total.to_be_bytes()),
    })
}

impl Snapshot {
    /// Parse the original RPC string. Parsing and reserializing through JS
    /// numbers can truncate nonces and generations above 2^53.
    pub fn from_rpc(raw: &str) -> Result<Self, &'static str> {
        if raw.len() > 8192 {
            return Err("oversized selected account");
        }
        serde_json::from_str(raw).map_err(|_| "invalid selected account")
    }

    /// A declared budget must use an independently approved format. The
    /// estimate includes its signed fields even if every allowance is zero.
    pub fn check_metered_call(
        &self,
        tip: Hash64,
        network: Hash64,
        ctx: &SpendContext,
        request: &EvmRequest<'_>,
        expires: u64,
        budget: misaka_pq_auth::evm::metered::Budget,
    ) -> Result<CallQuote, &'static str> {
        let mut quote = self.check_call_account(tip, network, ctx, request, expires)?;
        super::auth_limits::check_metered_call(ctx, budget)?;
        quote.resources = CallResources::measure_metered(request, call_limit()).ok_or("metered Falcon CALL too large")?;
        Ok(quote)
    }

    /// The caller supplies an independently pinned branch, profile and key
    /// binding. RPC data can refuse a call but cannot authorize a different one.
    pub fn check_call(
        &self,
        tip: Hash64,
        network: Hash64,
        ctx: &SpendContext,
        request: &EvmRequest<'_>,
        expires: u64,
    ) -> Result<CallQuote, &'static str> {
        let quote = self.check_call_account(tip, network, ctx, request, expires)?;
        super::auth_limits::check_legacy_falcon_call(ctx.genesis, ctx.daa, request.gas_limit)?;
        Ok(quote)
    }

    // Metered requests have their own signed bounds. Apply only the
    // common account, nonce and balance rules before choosing the format.
    fn check_call_account(
        &self,
        tip: Hash64,
        network: Hash64,
        ctx: &SpendContext,
        request: &EvmRequest<'_>,
        expires: u64,
    ) -> Result<CallQuote, &'static str> {
        let schedule = ctx.falcon.ok_or("missing Falcon schedule")?;
        let key = ctx.falcon_key.ok_or("missing Falcon key")?;
        let authority = Authority {
            generation: ctx.policy.generation,
            key_commitment: ctx.policy.key_commitment,
            dual_required: false,
            falcon: Some((key.generation, key.key_digest)),
        };
        if !schedule.valid(0)
            || schedule.genesis != ctx.genesis
            || ctx.chain_id != crate::evm::EVM_CHAIN_ID
            || ctx.daa < schedule.spend_from
            || expires < ctx.daa
            || ctx.policy.require_both_for_spend
            || key.key_digest == Hash64::default()
            || !ctx.normal_active
            || !self.normal_active
            || self.account != Some(authority)
            || (self.selected, self.network, self.owner, self.daa) != (tip, network, ctx.policy.owner, ctx.daa)
            || self.address.as_bytes() != ctx.sender
            || ctx.sender != internal_address(network, ctx.policy.owner)
            || self.nonce != request.nonce
            || (!self.evm_exists && (self.nonce != 0 || self.balance != EvmU256::ZERO))
        {
            return Err("stale Falcon account, authority, boundary or nonce");
        }
        let quote = quote_call(request)?;
        if self.balance < quote.maximum_debit {
            return Err("insufficient selected balance for value and maximum gas fee");
        }
        Ok(quote)
    }

    pub fn check(&self, tip: Hash64, daa: u64, network: Hash64, owner: Hash64, profile: &LaunchRules) -> Result<(), &'static str> {
        if (self.selected, self.daa, self.network, self.owner) != (tip, daa, network, owner)
            || self.address.as_bytes() != internal_address(network, owner)
            || daa < profile.activation_daa
            || self.account.is_some_and(|account| {
                account.falcon.is_some_and(|(_, digest)| {
                    account.dual_required
                        || digest == Hash64::default()
                        || profile.falcon.is_none_or(|s| !s.valid(profile.activation_daa) || daa < s.register_from)
                })
            })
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
    fn selected_stop_rechecks_roster_generation_and_survives_only_its_branch() {
        use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;
        let h = Hash64::from_u64_word;
        let mut rules = LaunchRules {
            activation_daa:1, falcon:None, slh_verify_gas:1u64.try_into().unwrap(), contracts:&[], legacy_reserved:&[],
            recovery_roster:&[[1; 64], [2; 64], [3; 64], [4; 64]], recovery_generation:7,
        };
        let policy = palw_kernel_route_policy_v1(h(1), h(2));
        let context = misaka_pq_auth::freeze::FreezeContext {
            network:Hash64::from_bytes(policy.network_domain), parent:h(3), generation:7, recovery_keys:rules.recovery_roster,
        };
        let mut registry = PalwKernelRouteStateV1::new(policy, None, Default::default());
        let key = (super::super::TABLE, super::super::FREEZE.to_vec());
        let record = super::super::FreezeRecord {
            roster_generation:7, signed_parent:h(3), boundary:11, decision:context.message(11).unwrap(),
        };
        registry.aux.insert(key.clone(), borsh::to_vec(&record).unwrap());
        assert_eq!(Freeze::read(&registry, &rules).unwrap().unwrap().decision, record.decision);
        assert!(!Freeze::normal_active(&registry, &rules, 0).unwrap());
        assert!(Freeze::normal_active(&registry, &rules, 10).unwrap());
        assert!(!Freeze::normal_active(&registry, &rules, 11).unwrap());
        assert!(!Freeze::normal_active(&registry, &rules, 12).unwrap());
        assert!(registry.pq_normal_active(10).unwrap());
        assert!(!registry.pq_normal_active(11).unwrap());
        rules.recovery_generation += 1;
        assert!(Freeze::read(&registry, &rules).is_err());
        assert!(Freeze::normal_active(&registry, &rules, 10).is_err());
        rules.recovery_generation -= 1;
        let bad = super::super::FreezeRecord { decision: h(99), ..record };
        registry.aux.insert(key.clone(), borsh::to_vec(&bad).unwrap());
        assert!(Freeze::normal_active(&registry, &rules, 11).is_err());
        registry.aux.remove(&key);
        assert!(Freeze::read(&registry, &rules).unwrap().is_none());
        assert!(registry.pq_normal_active(11).unwrap());
        assert!(Freeze::normal_active(&registry, &rules, 11).unwrap());
    }

    #[test]
    fn selected_falcon_quote_binds_nonce_balance_and_authority() {
        use misaka_pq_auth::{account::AccountPolicy, evm::falcon512::Binding};
        let h = Hash64::from_u64_word;
        let (network, owner, tip) = (h(1), h(2), h(3));
        let sender = internal_address(network, owner);
        let ctx = SpendContext {
            genesis: h(4),
            chain_id: crate::evm::EVM_CHAIN_ID,
            daa: 10,
            sender,
            policy: AccountPolicy { owner, generation: 2, key_commitment: h(5), require_both_for_spend: false },
            normal_active: true,
            falcon: Some(FalconSchedule { genesis: h(4), generation: 3, suite: 42, register_from: 5, spend_from: 10 }),
            falcon_key: Some(Binding { generation: 7, key_digest: h(6) }),
        };
        let request = EvmRequest {
            nonce: (1 << 54) + 1,
            destination: Some([1; 20]),
            value: EvmU256::from_u128(3).to_be_bytes(),
            gas_limit: 21_020,
            max_fee: 2,
            priority_fee: 1,
            data: &[0, 1],
        };
        let row = Snapshot {
            selected: tip,
            network,
            owner,
            daa: 10,
            address: EvmAddress::from_bytes(sender),
            normal_active: true,
            account: Some(Authority { generation: 2, key_commitment: h(5), dual_required: false, falcon: Some((7, h(6))) }),
            evm_exists: true,
            balance: EvmU256::from_u128(42_043),
            nonce: request.nonce,
            deposit_locked: false,
            position_or_settlement: false,
        };
        let profile = LaunchRules {
            falcon: ctx.falcon,
            activation_daa: 4,
            slh_verify_gas: std::num::NonZeroU64::new(500_000).unwrap(),
            contracts: &[],
            legacy_reserved: &[],
            recovery_roster: &[[1; 64], [2; 64], [3; 64], [4; 64]],
            recovery_generation: 0,
        };
        row.check(tip, 10, network, owner, &profile).unwrap();
        let early = Snapshot { daa: 4, ..row.clone() };
        assert!(early.check(tip, 4, network, owner, &profile).is_err());
        let ready = Snapshot { daa: 5, ..row.clone() };
        ready.check(tip, 5, network, owner, &profile).unwrap();
        assert!(row.check(tip, 10, network, owner, &LaunchRules { falcon: None, ..profile }).is_err());
        let authority = row.account.unwrap();
        for inconsistent in [
            Authority { dual_required: true, ..authority },
            Authority { falcon: Some((7, Hash64::default())), ..authority },
        ] {
            let bad = Snapshot { account: Some(inconsistent), ..row.clone() };
            assert!(bad.check(tip, 10, network, owner, &profile).is_err());
        }
        let check = |row: &Snapshot| row.check_call(tip, network, &ctx, &request, 10);
        let zero = misaka_pq_auth::evm::metered::Budget::new([0; 3], [0; 3]).unwrap();
        assert!(row.check_metered_call(tip, network, &ctx, &request, 10, zero).is_err());
        let q = check(&Snapshot::from_rpc(&serde_json::to_string(&row).unwrap()).unwrap()).unwrap();
        assert_eq!(q.gas_fee_cap, EvmU256::from_u128(42_040));
        assert_eq!(q.maximum_debit, row.balance);
        assert_eq!((q.resources.verifications, q.resources.intrinsic_gas), (1, 21_020));
        for bad in [
            Snapshot { nonce: row.nonce + 1, ..row.clone() },
            Snapshot { balance: EvmU256::from_u128(42_042), ..row.clone() },
            Snapshot { selected: h(9), ..row.clone() },
            Snapshot { normal_active: false, ..row.clone() },
            Snapshot { account: None, ..row.clone() },
            Snapshot { account: Some(Authority { falcon: Some((8, h(6))), ..row.account.unwrap() }), ..row.clone() },
        ] {
            assert!(check(&bad).is_err());
        }
        assert!(quote_call(&EvmRequest { gas_limit: 21_019, ..request }).is_err());
        assert!(quote_call(&EvmRequest { nonce: u64::MAX, ..request }).is_err());
        assert!(quote_call(&EvmRequest { value: [255; 32], ..request }).is_err());
        assert!(quote_call(&EvmRequest { max_fee: u128::MAX, ..request }).unwrap().gas_fee_cap.try_to_u128().is_none());
    }

    #[test]
    fn native_reader_is_distinct_and_never_enabled_by_an_override_alone() {
        use crate::config::params::{DEVNET_PARAMS, palw_t12_shipped_params, pq_fence::NativePqV1};
        assert_eq!(Reader::from_view(NATIVE_VIEW), Some(Reader::Native));
        assert_eq!(Reader::from_view(VIEW), Some(Reader::Falcon));
        assert_eq!(Reader::from_view("paid-native-pq-account-v2"), None);
        for mut params in [DEVNET_PARAMS, palw_t12_shipped_params()] {
            assert!(Reader::Native.launch(&params).is_none());
            params.native_pq_v1 = Some(NativePqV1 {
                activation_daa: 64,
                recovery_generation: 1,
                recovery_roster: &[[1; 64], [2; 64], [3; 64], [4; 64]],
            });
            assert!(Reader::Native.launch(&params).is_none());
        }
    }

    #[test]
    fn falcon_reader_rejects_an_unapproved_testnet_override() {
        let mut params = crate::config::params::palw_t12_shipped_params();
        params.t12_pq_rules = None;
        params.evm_pq_launch = Some(LaunchRules {
            falcon: Some(FalconSchedule { genesis: params.genesis.hash, generation: 1, suite: 42, register_from: 5, spend_from: 10 }),
            activation_daa: 4,
            slh_verify_gas: std::num::NonZeroU64::new(500_000).unwrap(),
            contracts: &[],
            legacy_reserved: &[],
            recovery_roster: &[[1; 64], [2; 64], [3; 64], [4; 64]],
            recovery_generation: 0,
        });
        params.evm_pq_launch.unwrap().validate_pins().unwrap();
        assert!(reader_launch(&params).is_none());
    }
}
