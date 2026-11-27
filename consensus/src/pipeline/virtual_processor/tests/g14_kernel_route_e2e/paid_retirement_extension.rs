//! Exercise BMR1 on an explicitly disposable model in a copy of the paid v9 archive.
use super::*;
use kaspa_consensus_core::{
    config::drill::{PalwDrillKeyRoleV1, PalwDrillKeyV1, palw_t12_drill_fee_float_outpoint_v1},
    palw_tb1::mad2_admission::{retirement, review},
};
use libcrux_ml_dsa::ml_dsa_65;
use misaka_palw_remote::tb1_exposure::mad2_ballot::{AdmissionEnrollment, AdmissionRoster, AdmissionSignature};
use sha3::{Digest, Sha3_512};

pub(super) async fn append(
    node: &crate::consensus::Consensus,
    cfg: &Config,
    clock: &FixtureClockV1,
    model: Hash64,
    awarded: Hash64,
    journal: &std::path::Path,
) -> (Block, Block) {
    let kaspa_consensus_core::palw_mode_v2::PalwConsensusMode::ConsensusV2(bundle) = &cfg.params.palw_consensus_mode else {
        panic!("expected native PALW")
    };
    assert!(cfg.params.private_paid_qf1() && model != awarded && model != bundle.base_class_id);
    let (parent, state) = node.storage.palw_state_v2_store.read().load_tip(&bundle.state).unwrap().unwrap();
    assert_eq!(parent, node.get_sink());
    assert!(state.common_model_authorized(model) && state.bmr1_retirement(model).is_none());
    let class = state.class(&model).expect("choose a different locally registered or designated test model");
    let last = state.last_point().unwrap();
    let authority = state.mad2_admission_authority().unwrap();
    let previous = state.retirement_review(model);
    let case_id = Hash64::from_bytes(
        Sha3_512::new()
            .chain_update(b"MISAKA/private/paid-restore/retirement-case/v1")
            .chain_update(parent.as_byte_slice())
            .chain_update(model.as_byte_slice())
            .finalize()
            .into(),
    );
    let terms = review::Terms {
        action: review::Action::Open,
        case_id,
        model,
        artifact: class.artifact_root,
        parent,
        predecessor: previous.map(|r| r.block),
        sequence: previous.map_or(0, |r| r.terms.sequence).checked_add(1).unwrap(),
        deadline: last.daa_score.checked_add(40).unwrap(),
    };
    let chain = cfg.params.net.to_string();
    let domain = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(chain.as_bytes(), Some(cfg.params.genesis.hash));
    let keys = (170..174u8).map(|i| ml_dsa_65::generate_key_pair([i; 32])).collect::<Vec<_>>();
    let public = keys.iter().map(|key| key.verification_key.clone()).collect::<Vec<_>>();
    let roster = AdmissionRoster { chain_id: &chain, genesis: cfg.params.genesis.hash, epoch: 1, keys: &public, fault_budget: 1 };
    let enrollment = AdmissionEnrollment { accepting_block: authority.block, authorized_marker: authority.marker, max_roster: 64 };
    assert_eq!(roster.commitment(enrollment.max_roster).unwrap(), authority.marker);
    let signatures = keys[..3]
        .iter()
        .map(|key| {
            ml_dsa_65::sign(&key.signing_key, &terms.message(domain.as_bytes(), authority), terms.action.domain(), [48; 32]).unwrap()
        })
        .collect::<Vec<_>>();
    let rows =
        signatures.iter().enumerate().map(|(i, signature)| AdmissionSignature { slot: i as u32, signature }).collect::<Vec<_>>();
    let open = roster.retirement_review_payload(node, &enrollment, &terms, &rows).unwrap();
    // Use two distinct, actual fee floats. Never use collateral or somebody else's live change.
    let salt = cfg.palw_drill_genesis_salt.as_ref().unwrap();
    let floats = (0..public.len() + 1)
        .filter_map(|i| {
            let point = palw_t12_drill_fee_float_outpoint_v1(salt, i as u32);
            let coin = node.get_virtual_utxo_entry(point)?;
            if state.bond(&kaspa_consensus_core::palw_state_v2::PalwBondKeyV2(point)).is_some() {
                return None;
            }
            let key = PalwDrillKeyV1::derive(salt, PalwDrillKeyRoleV1::Bond, i as u32);
            Some((point, coin, key))
        })
        .take(2)
        .collect::<Vec<_>>();
    assert_eq!(floats.len(), 2, "two unspent rehearsal fee floats required");
    let fund = |payload, i: usize| {
        let (point, coin, key) = &floats[i];
        kaspa_pq_validator_core::palw_carrier::fund_holder_carrier(cfg, &key.keypair(), *point, coin, payload, 1_000_000).unwrap()
    };
    drop(state);
    let step = cfg.params.target_time_per_block();
    let pow = Some((chain.as_str(), cfg.params.heartbeat_work_log2_for_genesis()));
    let opening = launch_heartbeat_with_carriers(node, clock, step, 0xc310, 1, pow, &[fund(open, 0)]).await.pop().unwrap();
    let active = node.palw_bmr1_review_collateral(opening.hash(), case_id).unwrap().expect("funded review must be accepted");
    let ballot = retirement::Ballot::from_review(roster.genesis, &active).unwrap();
    let signatures = keys[..3]
        .iter()
        .enumerate()
        .map(|(slot, key)| roster.sign_model_retirement(node, &enrollment, &ballot, journal, slot as u32, key, [49; 32]).unwrap())
        .collect::<Vec<_>>();
    let rows =
        signatures.iter().enumerate().map(|(i, signature)| AdmissionSignature { slot: i as u32, signature }).collect::<Vec<_>>();
    let close = roster.model_retirement_payload(node, &enrollment, case_id, &rows).unwrap();
    let terminal = launch_heartbeat_with_carriers(node, clock, step, 0xc320, 1, pow, &[fund(close, 1)]).await.pop().unwrap();
    let (tip, state) = node.storage.palw_state_v2_store.read().load_tip(&bundle.state).unwrap().unwrap();
    assert_eq!(tip, terminal.hash());
    let record = state.bmr1_retirement(model).unwrap();
    assert_eq!((record.block, record.ballot), (tip, ballot));
    assert!(state.moe3_market(model).is_none() && state.moe3_market(awarded).is_some());
    (opening, terminal)
}
