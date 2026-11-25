use super::*;
use crate::pipeline::virtual_processor::tests::new_miner_data;
use libcrux_ml_dsa::ml_dsa_65;

async fn include(env: &mut Env, marker: [u8; 64]) -> Block {
    let mut miner = new_miner_data();
    miner.extra_data = marker.to_vec();
    env.chain.heartbeat_paying(miner, env.config.params.target_time_per_block(), vec![]).await
}

#[tokio::test]
async fn mad2_reads_yes_and_no_from_separate_native_proposals() {
    use misaka_palw_remote::tb1_exposure::mad2_ballot::{
        AdmissionEnrollment, AdmissionRoster, AdmissionSignature, ModelClass, OpenProposal, Proposal, Vote,
    };
    let mut env = Env::over(t12_tir_config_strict_win(0));
    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let pairs = (0..4).map(|i| ml_dsa_65::generate_key_pair([180 + i; 32])).collect::<Vec<_>>();
    let public = pairs.iter().map(|p| p.verification_key.clone()).collect::<Vec<_>>();
    let chain_id = env.config.params.net.to_string();
    let roster =
        AdmissionRoster { chain_id: &chain_id, genesis: env.config.params.genesis.hash, epoch: 7, keys: &public, fault_budget: 1 };
    let digest = roster.commitment(4).unwrap();
    let enrollment_block = include(&mut env, digest).await;
    let before = enrollment_block.hash();
    let enrollment = AdmissionEnrollment { accepting_block: before, authorized_marker: digest, max_roster: 4 };
    for (i, decision) in [Vote::Yes, Vote::No].into_iter().enumerate() {
        let proposal = Proposal {
            id: Hash64::from_u64_word(i as u64 + 1),
            descriptor: Hash64::from_u64_word(2),
            kernel_contract: Hash64::from_u64_word(3),
            requested: ModelClass::ForkDesignated,
            origin: ModelClass::Additional,
            policy: Hash64::from_u64_word(4),
            policy_version: 2,
            generation: i as u64 + 1,
            deadline_exclusive: 100,
        };
        let anchor = include(&mut env, proposal.commitment(before, digest)).await.hash();
        let native = env.chain.ctx.consensus.as_ref();
        let opened = OpenProposal::read(native, &roster, &enrollment, &proposal, anchor).unwrap();
        assert!(
            OpenProposal::read(native, &roster, &enrollment, &Proposal { requested: ModelClass::Additional, ..proposal }, anchor)
                .is_err()
        );
        let sigs = pairs[..3]
            .iter()
            .enumerate()
            .map(|(i, p)| opened.sign_vote(native, dir.path(), i as u32, p, decision, [75; 32]).unwrap())
            .collect::<Vec<_>>();
        let rows = sigs.iter().enumerate().map(|(i, signature)| AdmissionSignature { slot: i as u32, signature }).collect::<Vec<_>>();
        let opposite = if decision == Vote::Yes { Vote::No } else { Vote::Yes };
        let reopened = OpenProposal::read(native, &roster, &enrollment, &proposal, anchor).unwrap();
        assert!(reopened.sign_vote(native, dir.path(), 0, &pairs[0], opposite, [76; 32]).is_err());
        assert!(reopened.sign_vote(native, dir.path(), 0, &pairs[0], decision, [76; 32]).is_ok());
        assert!(opened.quorum_marker(opposite, &rows).is_err());
        assert!(opened.quorum_marker(decision, &rows[..2]).is_err());
        let duplicate = [
            AdmissionSignature { slot: 0, signature: &sigs[0] },
            AdmissionSignature { slot: 0, signature: &sigs[0] },
            AdmissionSignature { slot: 2, signature: &sigs[2] },
        ];
        assert!(opened.quorum_marker(decision, &duplicate).is_err());
        let marker = opened.quorum_marker(decision, &rows).unwrap();
        let result = include(&mut env, marker).await.hash();
        let native = env.chain.ctx.consensus.as_ref();
        assert_eq!(opened.read_quorum(native, result, result, decision, &rows).unwrap(), decision);
        assert!(opened.read_quorum(native, result, anchor, decision, &rows).is_err());
        assert_eq!(opened.read_quorum(native, anchor, result, decision, &rows).unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
        if decision == Vote::No {
            let (fork, _) = heavier_fork(&env, &enrollment_block).await;
            for block in fork {
                arrive(&env.chain, block, "MAD2 branch without the proposal").await;
            }
            let native = env.chain.ctx.consensus.as_ref();
            let tip = native.get_sink();
            assert_ne!(tip, result);
            assert!(opened.read_quorum(native, tip, result, decision, &rows).is_err());
            assert!(OpenProposal::read(native, &roster, &enrollment, &proposal, anchor).is_err());
            let replacement = include(&mut env, proposal.commitment(before, digest)).await.hash();
            let native = env.chain.ctx.consensus.as_ref();
            let replacement_case = OpenProposal::read(native, &roster, &enrollment, &proposal, replacement).unwrap();
            assert!(replacement_case.quorum_marker(decision, &rows).is_err());
            assert!(replacement_case.sign_vote(native, dir.path(), 0, &pairs[0], opposite, [76; 32]).is_err());
            let expired = Proposal { deadline_exclusive: env.chain.daa_of(replacement), ..proposal };
            let expired_anchor = include(&mut env, expired.commitment(before, digest)).await.hash();
            assert!(OpenProposal::read(env.chain.ctx.consensus.as_ref(), &roster, &enrollment, &expired, expired_anchor).is_err());
        }
    }
}
