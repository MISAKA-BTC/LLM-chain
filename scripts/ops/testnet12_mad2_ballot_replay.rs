//! Separate, deterministic test committees. Neither the public roster nor any
//! operational key is used for signing. No witness leaves this test process.
use kaspa_consensus_core::{
    Hash64,
    config::params::Params,
    palw_state_v2::PalwChainStateV2 as State,
    palw_tb1::{mad2_admission as admission, mad2_authority as auth},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::Transaction,
};
use libcrux_ml_dsa::ml_dsa_87;
use serde_json::{Value, json};
use sha2::{Digest, Sha512};

pub(super) fn verify(params: &Params, state: &State, anchor: Hash64, public_network: [u8; 64], daa: u64) -> Value {
    let proposal = state.common_admission_pending(anchor, daa).unwrap();
    let original = state.frozen_admission_authority(anchor).unwrap();
    assert!(state.registered_hex64_opening_matches(proposal.model, anchor));
    state.check_registered_hex64_market(proposal.model).unwrap();
    assert!(state.moe3_market(proposal.model).is_none());
    assert!(!state.moe3_legacy_market_pending(proposal.model));
    let claims = state.claims_iter().count();
    let affecting = state.claims_iter().filter(|(_, c)| c.can_change_legacy_reserve(proposal.model)).count();
    let old_market = state.model_market(&proposal.model).is_some();
    let domain: [u8; 64] = Sha512::digest(b"MISAKA/offline/isolated-mad2-votes/v1").into();
    assert_ne!(domain, public_network);
    let mut cases = vec![];
    // Disjoint keys, including between YES and NO. Each seat signs only once.
    for (base, yes) in [(10u8, true), (20, false)] {
        let keys = (base..base + 4).map(|n| ml_dsa_87::generate_key_pair([n; 32])).collect::<Vec<_>>();
        let epoch = 7u64;
        let marker = auth::roster_marker(domain, epoch, 1, keys.iter().map(|k| k.verification_key.as_slice()));
        let authority =
            auth::AdmissionAuthorityReceipt { block: Hash64::from_bytes(Sha512::digest([base; 64]).into()), marker, ..original };
        assert_ne!(marker, original.marker);
        let message = admission::ballot(proposal.commitment(authority), anchor, yes);
        let mut header = admission::QUORUM_TAG.to_vec();
        header.extend(epoch.to_be_bytes());
        header.extend(1u32.to_be_bytes());
        let mut votes = vec![];
        for (i, key) in keys.iter().enumerate() {
            header.extend_from_slice(key.verification_key.as_slice());
            let signature = ml_dsa_87::sign(&key.signing_key, &message, admission::SIGN_DOMAIN, [base + i as u8; 32]).unwrap();
            let mut row = (i as u32).to_be_bytes().to_vec();
            row.extend_from_slice(signature.as_slice());
            votes.push(row);
        }
        header.extend_from_slice(anchor.as_byte_slice());
        let choice = header.len();
        header.push(yes.into());
        let group = |slots: &[usize]| {
            let mut payload = header.clone();
            for &slot in slots {
                payload.extend_from_slice(&votes[slot]);
            }
            [Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload)]
        };
        let check = |txs: &[Transaction], at, p| admission::verify(|a| (a == anchor).then_some(p), domain, authority, at, txs);
        for seats in [[0, 1, 2], [0, 1, 3], [0, 2, 3], [1, 2, 3]] {
            let txs = group(&seats);
            let decision = check(&txs, daa, proposal).unwrap();
            assert_eq!((decision.yes, decision.anchor, decision.proposal), (yes, anchor, proposal));
            assert_eq!(check(&txs, proposal.deadline_exclusive - 1, proposal), Some(decision));
            assert!(check(&txs, proposal.deadline_exclusive, proposal).is_none());
            assert!(check(&txs, daa, admission::AdmissionProposal { generation: 2, ..proposal }).is_none());
            assert!(
                check(&txs, daa, admission::AdmissionProposal { deadline_exclusive: proposal.deadline_exclusive - 1, ..proposal })
                    .is_none()
            );
            assert!(check(&group(&seats[..2]), daa, proposal).is_none());
            assert!(check(&group(&[seats[0], seats[1], seats[1]]), daa, proposal).is_none());
            for index in [choice, choice - 1, txs[0].payload.len() - 1] {
                let mut payload = txs[0].payload.clone();
                payload[index] ^= 1;
                let bad = Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload);
                assert!(check(&[bad], daa, proposal).is_none());
            }
            // The actual selected-state reader must never accept our synthetic roster.
            assert!(state.common_admission_update(&txs, public_network, daa, params, |_, _| false).is_none());
            assert!(state.common_admission_update(&txs, domain, daa, params, |_, _| false).is_none());
            assert_eq!(txs[0].payload.len(), 24346);
            cases.push(json!({"yes":yes,"slots":seats,"marker":Hash64::from_bytes(decision.marker)}));
        }
    }
    assert_eq!(state.common_admission_pending(anchor, daa), Some(proposal));
    assert!(state.effective_admission_at_cut(proposal.model, daa, params.palw_current_protocol_cut()).is_none());
    assert!(!state.model_mining_authorized_at_cut(proposal.model, daa, params.palw_current_protocol_cut()));
    json!({"cases":cases,"claims":claims,"claimsAffectingModel":affecting,"legacyMarket":old_market,
           "marketPreflight":true,"voteBytes":24346,"publicAccepted":0,"decisionApplied":false})
}
