use super::*;
use crate::{
    config::params::{DEVNET_PARAMS, PqEnforcementMode},
    pq_accounts::LaunchRules,
};
fn profile() -> (Params, Window) {
    let mut params = DEVNET_PARAMS;
    params.pq_enforcement = PqEnforcementMode::Consensus;
    params.pq_activation_daa_score = 0;
    params.evm_pq_launch = Some(LaunchRules {
        falcon: None,
        activation_daa: 10,
        slh_verify_gas: 1.try_into().unwrap(),
        contracts: &[],
        legacy_reserved: &[],
        recovery_roster: &[[1; 64], [2; 64], [3; 64], [4; 64]],
        recovery_generation: 1,
    });
    let window = Window {
        genesis: params.genesis.hash,
        params_id: params.consensus_params_id(),
        parent: Hash64::from_u64_word(3),
        opens_daa: 50,
        closes_daa: 80,
    };
    (params, window)
}
#[test]
fn isolated_recovery_checks_both_clocks_and_exact_chain() {
    let (mut p, w) = profile();
    assert!(w.allows(&p, w.parent, 50, 80));
    for (c, a) in [(49, 50), (50, 49), (51, 50), (80, 81)] {
        assert!(!w.allows(&p, w.parent, c, a))
    }
    assert!(!w.allows(&p, Hash64::from_u64_word(4), 50, 50));
    assert!(!w.allows(&DEVNET_PARAMS, w.parent, 50, 50));
    p.evm_pq_launch.as_mut().unwrap().recovery_generation += 1;
    assert!(!w.allows(&p, w.parent, 50, 50));
    p.net.network_type = NetworkType::Testnet;
    assert!(!Window { params_id: p.consensus_params_id(), ..w }.allows(&p, w.parent, 50, 50));
}
