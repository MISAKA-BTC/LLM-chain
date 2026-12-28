//! An initial Mainnet card, never a migration or a runtime override. Install
//! before the ROLE/Court/P2 descriptors commit to their predecessors.
use crate::{
    Hash64,
    config::params::Params,
    palw_state_v2::PalwChainStateV2,
    pq_accounts::LaunchRules,
};
use kaspa_hashes::Hash;

#[derive(Clone, Copy)]
struct FirstLaunch {
    genesis: Hash64,
    prior_params: Hash,
    prior_schedule: Hash,
    next_params: Hash,
    next_schedule: Hash,
    evm_activation_daa: u64,
    launch: LaunchRules,
}

// RFC-0001 §10.5.1 and §11. No suite, launch date or recovery seat is
// assigned by this implementation. A released card needs independent review.
const APPROVED: Option<FirstLaunch> = None;
const T13: Option<FirstLaunch> = None;

fn release(p: &Params) -> Option<FirstLaunch> {
    if p.net.is_mainnet() { APPROVED } else if p.uses_genesis_contract() { T13 } else { None }
}

pub(crate) fn install(p: Params) -> Result<Params, &'static str> {
    match release(&p) {
        None => Ok(p),
        Some(card) => card.install(p),
    }
}

impl FirstLaunch {
    fn check_contract(&self) -> Result<(), &'static str> {
        self.launch.validate_pins()?;
        let schedule = self.launch.falcon.ok_or("missing Mainnet Falcon schedule")?;
        if self.genesis == Hash64::default()
            || schedule.genesis != self.genesis
            || self.launch.activation_daa != self.evm_activation_daa
            || !self.launch.legacy_reserved.is_empty()
            || [self.prior_params, self.prior_schedule, self.next_params, self.next_schedule].contains(&Hash::default())
            || self.prior_params == self.next_params
            || self.prior_schedule == self.next_schedule
        {
            return Err("invalid first Mainnet Falcon contract");
        }
        Ok(())
    }

    fn install(&self, mut p: Params) -> Result<Params, &'static str> {
        self.check_contract()?;
        let g = &p.genesis;
        if !p.uses_genesis_contract()
            || g.daa_score != 0
            || g.hash != self.genesis
            || g.hash_merkle_root != crate::merkle::calc_hash_merkle_root(g.build_genesis_transactions().iter())
            || crate::header::Header::from(g).hash != self.genesis
            || !p.mainnet_paid_tb1_matches_genesis()
            || !p.autonomous_model_governance_at(self.launch.activation_daa)
            || p.palw_current_protocol_cut().is_none_or(|cut| self.launch.activation_daa < cut)
        {
            return Err("Mainnet Falcon requires its authenticated paid Genesis and common protocol");
        }
        if p.palw_tb1_generation.is_some()
            || p.palw_public_court.is_some()
            || p.palw_public_gc2.is_some()
            || p.evm_activation_daa_score != u64::MAX
            || p.evm_pq_launch.is_some()
            || p.native_pq_v1.is_some()
            || p.t12_pq_rules.is_some()
            || p.consensus_params_id() != self.prior_params
            || p.consensus_schedule_id() != self.prior_schedule
        {
            return Err("expected the initial Mainnet predecessor without prior EVM rights");
        }
        // The first EVM state already enforces PQ. Registration and mandatory
        // Falcon spending retain their separate, explicitly committed cuts.
        p.evm_activation_daa_score = self.evm_activation_daa;
        p.evm_pq_launch = Some(self.launch);
        self.check_installed(&p)?;
        p.validate_palw_v1().map_err(|_| "invalid Mainnet Falcon V1 parameters")?;
        p.validate_palw_v2().map_err(|_| "invalid Mainnet Falcon V2 parameters")?;
        Ok(p)
    }

    fn check_installed(&self, p: &Params) -> Result<(), &'static str> {
        if !p.uses_genesis_contract()
            || p.genesis.hash != self.genesis
            || p.native_pq_v1.is_some()
            || p.t12_pq_rules.is_some()
            || p.evm_activation_daa_score != self.evm_activation_daa
            || p.evm_pq_launch != Some(self.launch)
        {
            return Err("Mainnet Falcon parameters differ from the release");
        }
        // Reopen the retained ROLE predecessor even for standalone readers.
        // A copied pair of IDs in a later generation is insufficient by itself.
        let first = match (p.palw_public_court, p.public_court_predecessor()) {
            (None, None) if p.palw_public_gc2.is_none() => p,
            (Some(stage), Some(prior)) if stage.is_mainnet() && prior.palw_tb1_generation == p.palw_tb1_generation => prior,
            _ => return Err("missing Mainnet Falcon launch predecessor"),
        };
        let mut initial = first.clone();
        if let Some(generation) = initial.palw_tb1_generation.take() {
            if generation.genesis != self.genesis
                || (generation.prior_params, generation.prior_schedule) != (self.next_params, self.next_schedule)
            {
                return Err("Mainnet Falcon generation pins differ from the release");
            }
        } else if p.palw_public_court.is_some() {
            return Err("missing Mainnet Falcon generation");
        }
        if initial.consensus_params_id() != self.next_params || initial.consensus_schedule_id() != self.next_schedule {
            return Err("Mainnet Falcon predecessor IDs differ from the release");
        }
        Ok(())
    }
}

/// The node and wallet must agree on a build-time card. Historical V1 launch
/// rules never gain a Falcon schedule through a local Params override.
pub fn checked(p: &Params) -> Result<Option<LaunchRules>, &'static str> {
    // Validate even for library callers that bypass the daemon. The T12
    // reader uses its own fence and never supplies a fresh registry.
    if p.is_palw_testnet12_genesis() {
        return Ok(None);
    }
    if p.genesis.hash == crate::config::genesis::PALW_T12_GENESIS.hash || p.t12_pq_rules.is_some() {
        return Err("T12 authority on a different Genesis or network");
    }
    if !p.uses_genesis_contract() {
        if p.net == crate::config::params::t13::NETWORK {
            return Err("unapproved T13 Genesis");
        }
        if let Some(launch) = p.evm_pq_launch.filter(|rules| rules.falcon.is_some()) {
            launch.validate_pins()?;
            if !p.is_paid_devnet() || !launch.falcon.is_some_and(|s| s.genesis == p.genesis.hash) {
                return Err("Falcon schedule outside the original paid Genesis");
            }
        }
        return Ok(None);
    }
    let Some(card) = release(p) else {
        return if p.evm_pq_launch.is_some_and(|launch| launch.falcon.is_some()) {
            Err("no approved Mainnet Falcon launch")
        } else {
            Ok(None)
        };
    };
    card.check_contract()?;
    card.check_installed(p)?;
    Ok(Some(card.launch))
}

/// Restarts and authenticated pruning imports share the first-launch
/// registry rules. A T12 migration receipt has no meaning on this chain.
pub fn check_restored_state(p: &Params, block: Hash64, state: &PalwChainStateV2) -> Result<(), &'static str> {
    let Some(launch) = checked(p)? else {
        // Preserve original V1 authority and all unrelated auxiliary rows.
        // A snapshot cannot silently lose its Falcon contract on restart.
        if p.uses_genesis_contract()
            && let Some(route) = state.kernel_route_state_v1()
        {
            if route.has_falcon_rows() || route.pq_t12_receipt().map_err(|_| "invalid foreign PQ receipt")?.is_some() {
                return Err("unconfigured Falcon registry or Testnet12 receipt on Mainnet");
            }
        }
        return Ok(());
    };
    let point = state.last_point().filter(|point| point.block == block).ok_or("missing selected Mainnet Falcon restore point")?;
    let Some(route) = state.kernel_route_state_v1() else {
        return if point.daa_score < launch.activation_daa { Ok(()) } else { Err("missing activated Mainnet Falcon registry") };
    };
    let domain = crate::palw_attempt_v2::palw_network_domain_v2_for(p.net.to_string().as_bytes(), Some(p.genesis.hash));
    if route.header.policy.network_domain != domain.as_bytes() {
        return Err("Mainnet Falcon registry belongs to another chain");
    }
    route
        .check_fresh_registry(&launch, point.daa_score)
        .map_err(|_| "restored registry differs from Mainnet Falcon contract")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::params::MAINNET_PARAMS,
        pq_accounts::{FalconSchedule, wallet::reader_launch},
    };

    // Identity fixtures only. No funded genesis, signatures or public suite.
    fn candidate() -> (FirstLaunch, Params) {
        let mut p = MAINNET_PARAMS;
        let genesis = p.genesis.hash;
        let launch = LaunchRules {
            falcon: Some(FalconSchedule { genesis, generation: 1, suite: 42, register_from: 5, spend_from: 10 }),
            activation_daa: 4,
            slh_verify_gas: std::num::NonZeroU64::new(500_000).unwrap(),
            contracts: &[],
            legacy_reserved: &[],
            recovery_roster: &[[1; 64], [2; 64], [3; 64], [4; 64]],
            recovery_generation: 1,
        };
        let prior_params = p.consensus_params_id();
        let prior_schedule = p.consensus_schedule_id();
        p.evm_activation_daa_score = launch.activation_daa;
        p.evm_pq_launch = Some(launch);
        let card = FirstLaunch {
            genesis,
            prior_params,
            prior_schedule,
            launch,
            evm_activation_daa: launch.activation_daa,
            next_params: p.consensus_params_id(),
            next_schedule: p.consensus_schedule_id(),
        };
        (card, p)
    }

    #[test]
    fn no_runtime_injection_or_conversion_from_v1() {
        let (card, mut p) = candidate();
        card.check_contract().unwrap();
        assert!(card.install(MAINNET_PARAMS).is_err());
        assert!(p.clone().validated_runtime_params().is_err());
        assert!(reader_launch(&p).is_none());
        p.evm_pq_launch.as_mut().unwrap().falcon = None;
        assert_eq!(checked(&p), Ok(None));
        assert!(reader_launch(&p).is_none());
        let base = install(MAINNET_PARAMS).unwrap();
        assert_eq!(base.consensus_params_id(), card.prior_params);
        assert_eq!(base.consensus_schedule_id(), card.prior_schedule);
    }

    #[test]
    fn fresh_launch_rejects_a_relabelled_genesis_even_if_the_schedule_matches() {
        use crate::config::{genesis::PALW_T12_GENESIS, params::{TESTNET_PARAMS, t13}};
        let (card, mut p) = candidate();
        p.net = t13::NETWORK;
        assert!(checked(&p).is_err());
        p.evm_pq_launch = None;
        assert!(checked(&p).is_err());
        p = MAINNET_PARAMS;
        p.genesis = PALW_T12_GENESIS;
        assert!(checked(&p).is_err());
        p = TESTNET_PARAMS;
        assert_eq!(checked(&p), Ok(None));
        let mut launch = card.launch;
        launch.falcon.as_mut().unwrap().genesis = p.genesis.hash;
        p.evm_pq_launch = Some(launch);
        assert!(checked(&p).is_err());
        assert!(reader_launch(&p).is_none());
        assert!(check_restored_state(&p, p.genesis.hash, &PalwChainStateV2::genesis()).is_err());
    }

    #[test]
    fn first_launch_binds_boundaries_and_forbids_migration() {
        let (card, _) = candidate();
        let mut bad = card;
        bad.launch.legacy_reserved = &[[9; 20]];
        assert!(bad.check_contract().is_err());
        let mut bad = card;
        bad.evm_activation_daa -= 1;
        assert!(bad.check_contract().is_err());
        let mut bad = card;
        bad.launch.falcon.as_mut().unwrap().spend_from = 5;
        assert!(bad.check_contract().is_err());
        let mut bad = card;
        bad.launch.falcon.as_mut().unwrap().genesis = Hash64::default();
        assert!(bad.check_contract().is_err());
        let mut bad = card;
        bad.launch.recovery_roster = &[[1; 64], [2; 64], [3; 64], [1; 64]];
        assert!(bad.check_contract().is_err());
    }

    #[test]
    fn later_descriptors_must_keep_the_same_falcon_predecessor() {
        use crate::palw_tb1::common_role::handover::generation::Rules;
        let (card, mut p) = candidate();
        card.check_installed(&p).unwrap();
        let stale = FirstLaunch { next_schedule: card.prior_schedule, ..card };
        assert!(stale.check_installed(&p).is_err());
        // Only the predecessor binding is under test. These dummy windows
        // cannot be used to authorize an actual generation or Court.
        p.palw_tb1_generation = Some(Rules {
            prior_params: card.next_params,
            prior_schedule: card.next_schedule,
            genesis: card.genesis,
            activation_daa: 500,
            blue_after_result: [[0; 6]; 3],
            daa_after_start: [[0; 2]; 3],
            max_shift: 3,
            receipt_calendar: true,
            candidate_intent: false,
            bounded_role_controls: false,
            protected_key_intake: false,
            shared_job_capacity: false,
            edge_commitments: None,
            follow_plan: None,
            restart: None,
        });
        card.check_installed(&p).unwrap();
        p.palw_tb1_generation.as_mut().unwrap().prior_params = card.prior_params;
        assert!(card.check_installed(&p).is_err());
        p.palw_tb1_generation.as_mut().unwrap().prior_params = card.next_params;
        let mut altered = p.clone();
        altered.max_block_mass += 1;
        assert!(card.check_installed(&altered).is_err());
        p.evm_pq_launch.as_mut().unwrap().recovery_generation += 1;
        assert!(card.check_installed(&p).is_err());
    }

    #[test]
    fn unconfigured_mainnet_restore_cannot_inherit_falcon_or_t12_rows() {
        let mut state = PalwChainStateV2::genesis();
        let point = MAINNET_PARAMS.genesis.hash;
        state.set_kernel_aux_row_for_tests(212, b"other/".to_vec(), Some(vec![1]));
        assert!(check_restored_state(&MAINNET_PARAMS, point, &state).is_ok());
        for key in [crate::pq_accounts::falcon::PREFIX, crate::pq_accounts::T12_RECEIPT] {
            state.set_kernel_aux_row_for_tests(212, key.to_vec(), Some(vec![1]));
            assert!(check_restored_state(&MAINNET_PARAMS, point, &state).is_err());
            state.set_kernel_aux_row_for_tests(212, key.to_vec(), None);
        }
    }

    #[test]
    fn cold_restore_rejects_preactivation_authority_but_ignores_other_tables() {
        use crate::palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1};
        let (card, _) = candidate();
        let policy = palw_kernel_route_policy_v1(card.genesis, Hash64::from_u64_word(1));
        let mut route = PalwKernelRouteStateV1::new(policy, None, Default::default());
        let before = card.launch.activation_daa - 1;
        route.aux.insert((212, b"other/".to_vec()), vec![1]);
        route.check_fresh_registry(&card.launch, before).unwrap();
        route.check_fresh_registry(&card.launch, card.launch.activation_daa).unwrap();
        route.aux.insert((212, crate::pq_accounts::PREFIX.to_vec()), vec![1]);
        assert!(route.check_fresh_registry(&card.launch, before).is_err());
    }
}
