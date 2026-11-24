//! Isolated pool-size fixture. Does not start nodes or submit attestations.
use kaspa_consensus_core::{
    config::drill::{PalwDrillSaltV1, palw_chain_params_v1, palw_drill_network_v1},
    palw_mode_v2::PalwConsensusMode,
    palw_model_eligibility_v1::PalwEligibilityVerifierV1,
    palw_security_certification_v1::{palw_certification_draw_v1, palw_certification_pool_admits_v1},
};

fn main() {
    let mut bytes = [1; 32];
    bytes[..15].copy_from_slice(b"MISAKA/TFO3/S3/");
    let salt = PalwDrillSaltV1::from_bytes(bytes).unwrap();
    let params = palw_chain_params_v1(palw_drill_network_v1(), Some(&salt)).unwrap();
    assert!(params.has_tfo3_short_award_genesis());
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { panic!("missing S3 bundle") };
    let policy = &bundle.state.rfc0018_v1().unwrap().certification;
    let producer = [1; 64];
    let peer = [2; 64];
    let stake = policy.verifier_min_collateral_sompi.max(1);
    let eligible = |operator| {
        palw_certification_pool_admits_v1(policy, policy.verifier_maturity_daa, &producer, true, 0, stake, operator)
    };
    assert!(!eligible(&producer));
    assert!(eligible(&peer));
    let verifier = PalwEligibilityVerifierV1 { bond: [3; 64], operator: peer, stake };
    let seed = [4; 64];
    let claim = [5; 64];
    assert!(palw_certification_draw_v1(&seed, &claim, &[], policy.m).is_none());
    let pool = std::slice::from_ref(&verifier);
    let draws = palw_certification_draw_v1(&seed, &claim, pool, policy.m).unwrap();
    assert_eq!((policy.m, policy.k), (75, 41));
    assert_eq!(draws, vec![verifier.bond; usize::from(policy.m)]);
    println!("independent operators=1, positions={}, required positive positions={}", draws.len(), policy.k);
}
