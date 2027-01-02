//! One independent public Genesis. Only the reviewed build can supply it.
//! No wire input, private manifest or local override can introduce a base.
use super::{PalwRcGenesisBondCard, Params, mainnet_tir, startup_genesis, startup_protocol};
use crate::{
    Hash, Hash64,
    config::{genesis::*, premine},
    network::{NetworkId, NetworkType},
    palw_tb1::mad2_profile::ModelGovernanceProfile,
};

pub const NETWORK: NetworkId = NetworkId::with_suffix(NetworkType::Testnet, 13);

/// The base contains the independently minted header, ordinary network
/// limits and clock. No previous network's active state is an input.
pub(in crate::config) struct Release {
    pub base: fn() -> Params,
    pub genesis: Hash64,
    pub prefix: &'static [u8],
    pub treasury: &'static str,
    pub txid: Hash64,
    pub bonds: &'static [PalwRcGenesisBondCard],
    pub collateral: Option<u64>,
    pub artifact: Hash64,
    pub hybrid: Option<Hash64>,
    pub dense: Option<Hash64>,
    pub params_id: Hash,
    pub schedule_id: Hash,
    /// RFC-0012 §13. Only the approved independent Genesis may designate
    /// its first Minimal contract. Never infer this from a market version.
    pub minimal_supplier_custody: bool,
}

pub(in crate::config) const APPROVED: Option<&Release> = None;

pub(in crate::config) fn approved() -> Result<&'static Release, String> {
    APPROVED.ok_or_else(|| "testnet-13 requires an approved independent Genesis and release".into())
}

pub(crate) fn owns_genesis(hash: Hash64) -> bool {
    APPROVED.is_some_and(|r| r.genesis == hash && independent(hash))
}

fn independent(hash: Hash64) -> bool {
    hash != Hash64::default()
        && ![GENESIS, TESTNET_GENESIS, TESTNET11_GENESIS, PALW_RC_GENESIS, PALW_T12_GENESIS, SIMNET_GENESIS, DEVNET_GENESIS]
            .iter()
            .any(|g| g.hash == hash)
}

fn supplier_scope(network: NetworkId, genesis: Hash64, reviewed: Option<(Hash64, bool)>) -> bool {
    network == NETWORK && independent(genesis) && reviewed == Some((genesis, true))
}

pub(crate) fn approved_supplier_genesis() -> Option<Hash64> {
    let release = APPROVED?;
    supplier_scope(NETWORK, release.genesis, Some((release.genesis, release.minimal_supplier_custody))).then_some(release.genesis)
}

impl Params {
    /// Testnet12.1 uses the reserved T13 network slot. Authorization of a
    /// release and its Genesis remains a separate check in validate_palw_v2.
    pub fn native_market_only(&self) -> bool {
        #[cfg(feature = "private-integration-config")]
        if self.paid_devnet_manifest().is_some_and(|m| m.native_market_only()) {
            return true;
        }
        self.net == NETWORK
            || (self.net == NetworkId::new(NetworkType::Mainnet) && self.palw_mainnet_paid_tb1.is_some())
    }

    fn evm_closed(&self) -> bool {
        self.palw_model_evm.is_none()
            && self.evm_pq_launch.is_none()
            && self.t12_pq_rules.is_none()
            && [
                self.evm_activation_daa_score,
                self.evm_gas_pool_v2_activation_daa_score,
                self.evm_f002_withdraw_cap_activation_daa_score,
                self.evm_bridge_ledger_activation_daa_score,
                self.evm_f003_mldsa_verify_activation_daa_score,
                self.evm_typed_receipt_root_activation_daa_score,
            ].iter().all(|&cut| cut == u64::MAX)
    }

    pub fn check_native_market(&self) -> Result<(), &'static str> {
        if self.native_market_only() && !self.evm_closed() {
            return Err("native market Genesis forbids EVM, bridge and EVM account activation");
        }
        Ok(())
    }

    pub(crate) fn permits_minimal_supplier_custody(&self) -> bool {
        supplier_scope(self.net, self.genesis.hash, APPROVED.map(|r| (r.genesis, r.minimal_supplier_custody)))
    }

    /// The reviewed scope alone cannot activate Minimal. The installed
    /// descriptor and the selected parent's adoption are checked separately.
    pub fn enforces_minimal_supplier_custody(&self) -> bool {
        self.permits_minimal_supplier_custody()
            && self.palw_public_gc2.and_then(|p| p.public_minimal_activation()).is_some_and(|m| m.genesis == self.genesis.hash)
    }

    /// Select the Genesis-card contract without changing the wire network,
    /// address prefix, custody owner, or cryptographic domain.
    pub fn uses_genesis_contract(&self) -> bool {
        self.net == NetworkId::new(NetworkType::Mainnet) || (self.net == NETWORK && owns_genesis(self.genesis.hash))
    }
}

// A new network has no historical liabilities that could justify
// scheduling a retired issuer or opening a trial-only ingress.
fn check_new_base(p: &Params) -> Result<(), String> {
    if !matches!(&p.palw_consensus_mode, crate::palw_mode_v2::PalwConsensusMode::Disabled)
        || p.dns_bft_gate.is_some()
        || p.palw_credit.is_some()
        || p.palw_claim_compact_v4.is_some()
        || p.palw_shard_licensing.is_some()
        || p.palw_tir_shard_v1.is_some()
        || p.palw_verification_v2.is_some()
        || p.palw_verification_s2.is_some()
        || p.palw_verification_s3.is_some()
        || p.palw_verification_vertex_v1.is_some()
        || p.palw_panel_free_v1.is_some()
        || p.palw_audit_mesh_v1.is_some()
        || p.palw_capped_onboarding_v1.is_some()
        || p.palw_paid_claim_trap_v1.is_some()
        || p.palw_beacon_source_opt_in_v1.is_some()
        || p.palw_model_verification_gate_v1.is_some()
        || p.palw_improvement_v1.is_some()
        || p.palw_model_tier_v1.is_some()
        || p.palw_model_eligibility_v1.is_some()
        || p.palw_manifest_ingress_v3.is_some()
        || p.palw_protected_planning_v3.is_some()
        || p.palw_public_gc2.is_some()
        || p.palw_public_gc2_predecessor.is_some()
        || p.palw_public_court_predecessor.is_some()
        || p.palw_mad2_first_predecessor.is_some()
        || p.palw_mainnet_paid_tb1.is_some()
        || p.palw_genesis_work_v1.is_some()
        || p.palw_fast_final600.is_some()
        || p.palw_resident_service_v3.is_some()
        || p.palw_batch_auction.is_some()
        || p.palw_tx_profile.is_some()
        || p.palw_exec_schedule.is_some()
    {
        return Err("T13 cannot inherit prior consensus, retired, private or post-Genesis terms".into());
    }
    Ok(())
}

impl Release {
    fn check_base(&self, p: &Params) -> Result<(), String> {
        check_new_base(p)?;
        let g = &p.genesis;
        if p.net != NETWORK
            || !independent(g.hash)
            || g.hash != self.genesis
            || g.daa_score != 0
            || self.prefix.is_empty()
            || self.prefix == MAINNET_COINBASE_PREFIX
            || !g.coinbase_payload.starts_with(self.prefix)
            || !g.coinbase_payload.ends_with(ModelGovernanceProfile::AUTONOMOUS_TAG)
            || p.skip_proof_of_work
            || p.has_isolated_g14_genesis_v1()
            || p.has_isolated_native_calibration_v34()
            || p.is_paid_devnet()
            || p.isolated_gc2_profile().is_some()
            || p.palw_public_court.is_some()
            || p.palw_tb1_generation.is_some()
            || p.palw_t12_model_governance.is_some()
            || p.palw_mad2_first.is_some()
            || p.palw_first_lead_t12.is_some()
            || p.palw_t12_initial_recovery_v1.is_some()
            || p.t12_pq_rules.is_some()
            || !p.evm_closed()
            || self.bonds.is_empty()
            || self.collateral.is_none()
        {
            return Err("invalid T13 release base, foreign generation or inherited activation".into());
        }
        if self.txid == Hash64::default()
            || self.txid == premine::premine_txid_for(NetworkId::new(NetworkType::Mainnet))
            || self.txid == premine::premine_txid_for(NetworkId::with_suffix(NetworkType::Testnet, 12))
            || self.txid == premine::testnet12_community_txid()
            || self.txid == premine::premine_txid_for(NetworkId::with_suffix(NetworkType::Testnet, 11))
            || self.artifact == Hash64::default()
            || self.dense.is_some() && self.hybrid.is_none()
            || [self.dense, self.hybrid].into_iter().flatten().any(|id| id == Hash64::default())
            || self.params_id == Hash::default()
            || self.schedule_id == Hash::default()
        {
            return Err("missing or foreign T13 funding, artifact or writer pin".into());
        }
        Ok(())
    }

    fn assemble(&self) -> Result<Params, String> {
        let base = (self.base)();
        self.check_base(&base)?;
        let governance =
            ModelGovernanceProfile::from_genesis_payload(base.genesis.coinbase_payload).ok_or("T13 requires autonomous governance")?;
        let catalog = mainnet_tir::catalog(&base).ok_or("missing T13 catalog")?;
        let protocol = startup_protocol::protocol_for(&base).ok_or("missing T13 activation records")?;
        let (bonds, outputs) = startup_genesis::funding(NETWORK, self.bonds, self.collateral)?;
        let mut p =
            super::funded_card_params(base, self.artifact, self.hybrid, self.dense, bonds, outputs).map_err(|e| e.to_string())?;
        catalog.install_service(&mut p).map_err(|e| e.to_string())?;
        protocol.install(&mut p, governance)?;
        let p = super::with_registered_models(p).with_mainnet_model_manifest().map_err(|e| e.to_string())?;
        p.validate_startup_registry().map_err(|e| e.to_string())?;
        startup_protocol::verify_paid(&p)?;
        protocol.verify_ids(&p)?;
        startup_genesis::verify_shipped(&p)?;
        let p = super::pq_fence::mainnet::install(p)?.validated_runtime_params()?;
        if (p.consensus_params_id(), p.consensus_schedule_id()) != (self.params_id, self.schedule_id) {
            return Err("T13 base differs from approved parameters or schedule".into());
        }
        Ok(p)
    }
}

pub fn shipped() -> Result<Params, String> {
    approved()?.assemble()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_market_rejects_partial_bridge_and_future_evm_schedules() {
        let mut p = super::super::MAINNET_PARAMS;
        assert!(!p.native_market_only());
        p.net = NETWORK;
        assert!(p.native_market_only());
        p.check_native_market().unwrap();
        assert!(!p.is_evm_active(u64::MAX));
        assert!(!p.is_evm_gas_pool_v2_active(u64::MAX));
        p.evm_bridge_ledger_activation_daa_score = 0;
        assert!(p.check_native_market().is_err());
        p.evm_bridge_ledger_activation_daa_score = u64::MAX;
        p.evm_activation_daa_score = 999;
        assert!(p.check_native_market().is_err());
        assert!(!p.is_evm_active(999));
    }

    #[test]
    fn supplier_lock_scope_requires_explicit_independent_genesis_and_installed_minimal() {
        let fresh = Hash64::from_u64_word(75);
        let review = Some((fresh, true));
        assert!(supplier_scope(NETWORK, fresh, review));
        assert!(!supplier_scope(NETWORK, fresh, None));
        assert!(!supplier_scope(NETWORK, fresh, Some((fresh, false))));
        assert!(!supplier_scope(NETWORK, Hash64::from_u64_word(76), review));
        assert!(!supplier_scope(NetworkId::new(NetworkType::Mainnet), fresh, review));
        assert!(!supplier_scope(NETWORK, PALW_T12_GENESIS.hash, Some((PALW_T12_GENESIS.hash, true))));
        let mut p = super::super::TESTNET_PARAMS;
        p.net = NETWORK;
        p.genesis.hash = fresh;
        assert!(!p.enforces_minimal_supplier_custody());
    }

    #[test]
    fn t13_has_no_predecessor_or_retired_issuer() {
        use super::super::{ForkActivation, MAINNET_PARAMS};
        let mut p = MAINNET_PARAMS;
        p.net = NETWORK;
        p.palw_model_eligibility_v1 = Some(ForkActivation::always());
        assert!(check_new_base(&p).is_err());
        p.palw_model_eligibility_v1 = None;
        p.palw_paid_claim_trap_v1 = Some(ForkActivation::new(17));
        assert!(check_new_base(&p).is_err());
        p.palw_paid_claim_trap_v1 = None;
        p.palw_verification_v2 = Some(ForkActivation::new(18));
        assert!(check_new_base(&p).is_err());
        p.palw_verification_v2 = None;
        p.palw_verification_s2 = Some(ForkActivation::new(19));
        assert!(check_new_base(&p).is_err());
        p.palw_verification_s2 = None;
        p.palw_verification_s3 = Some(ForkActivation::new(20));
        assert!(check_new_base(&p).is_err());
        p.palw_verification_s3 = None;
        assert!(check_new_base(&p).is_ok());
        p.palw_tir_shard_v1 = Some(ForkActivation::new(21));
        assert!(check_new_base(&p).is_err());
        p.palw_tir_shard_v1 = None;
        p.palw_public_gc2_predecessor = Some(Box::new(super::super::TESTNET_PARAMS));
        assert!(check_new_base(&p).is_err());
    }

    #[test]
    fn independent_header_excludes_every_shipped_predecessor() {
        for g in [GENESIS, TESTNET_GENESIS, TESTNET11_GENESIS, PALW_RC_GENESIS, PALW_T12_GENESIS, SIMNET_GENESIS, DEVNET_GENESIS] {
            assert!(!independent(g.hash));
            assert_ne!(crate::palw_gc2::public_activation::genesis_contract_network(g.hash), NETWORK);
            let domain = crate::palw_attempt_v2::palw_network_domain_v2_for(NETWORK.to_string().as_bytes(), Some(g.hash));
            assert!(!crate::palw_gc2::public_activation::mainnet_scope(domain, g.hash));
            let mut p = super::super::TESTNET_PARAMS;
            p.genesis = g;
            p.net = NETWORK;
            assert!(!p.uses_genesis_contract());
            assert!(p.validate_palw_v2().is_err());
            assert!(startup_genesis::verify_shipped(&p).is_err());
            assert!(super::super::mainnet_activation::network_history(&p).is_err());
        }
        assert!(!independent(Hash64::default()));
        assert!(independent(Hash64::from_bytes([19; 64])));
    }

    #[test]
    fn t13_award_source_requires_the_genesis_bound_candidate_schedule() {
        use super::super::{ForkActivation, TESTNET_PARAMS};
        use crate::palw_state_v2::moe3_award::public_source_active;
        let mut foreign = TESTNET_PARAMS;
        foreign.net = NETWORK;
        foreign.genesis = PALW_T12_GENESIS;
        foreign.palw_common_admission_v1 = Some(ForkActivation::always());
        assert!(!foreign.palw_common_admission_active_at(u64::MAX));
        assert!(!public_source_active(&foreign, u64::MAX));

        if APPROVED.is_some() {
            let mut candidate = shipped().unwrap();
            let cut = candidate.mainnet_model_profile().unwrap().activation_daa;
            assert!(public_source_active(&candidate, cut));
            if let Some(parent) = cut.checked_sub(1) {
                assert!(!public_source_active(&candidate, parent));
                assert!(public_source_active(&candidate, cut));
            }
            candidate.palw_common_admission_v1 = None;
            assert!(!public_source_active(&candidate, cut));
        }
    }

    #[test]
    fn unapproved_release_never_uses_default_testnet_funding_or_model_terms() {
        if APPROVED.is_some() {
            let p = shipped().unwrap();
            assert_eq!(p.net, NETWORK);
            assert!(p.uses_genesis_contract());
            assert!(p.mainnet_paid_tb1_matches_genesis());
            assert_eq!(crate::palw_gc2::public_activation::genesis_contract_network(p.genesis.hash), NETWORK);
            assert!(crate::config::drill::palw_node_genesis_check_applies_v1(NETWORK, None));
            startup_genesis::verify_shipped(&p).unwrap();
            assert_eq!(
                super::super::mainnet_activation::network_history(&p).unwrap()[0],
                (0, p.consensus_params_id(), p.consensus_schedule_id())
            );
        } else {
            assert!(shipped().is_err());
            assert!(crate::config::drill::palw_chain_params_v1(NETWORK, None).is_err());
            assert!(premine::misaka_premine_utxos_for(NETWORK).is_empty());
            assert!(premine::genesis_premine_utxos_for(NETWORK).is_empty());
            assert!(super::super::TransactionParams::try_from(NETWORK).is_err());
        }
    }
}
