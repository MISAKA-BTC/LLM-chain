//! Source-only regressions for transient, authenticated minimal issuance sources.
use super::*;
use kaspa_consensus_core::{BlockHash,blockhash::BlockHashes,config::params::MAINNET_PARAMS,tx::scriptvec};
fn manager()->CoinbaseManager{
    let p=&MAINNET_PARAMS;
    CoinbaseManager::new(p.coinbase_payload_script_public_key_max_len,p.max_coinbase_payload_len,
        p.deflationary_phase_daa_score,p.pre_deflationary_phase_base_subsidy,p.target_time_per_block_history())
}
fn split(base:u16,validator:u16,service:u16)->FeeSplitParams{
    FeeSplitParams{subsidy_worker_base_bps:base,subsidy_worker_inclusion_bps:800,
        subsidy_validator_bps:validator,subsidy_service_bps:service,
        normal_fee_worker_bps:9000,normal_fee_validator_bps:1000,normal_fee_service_bps:0,
        finality_fee_validator_bps:7500,finality_fee_worker_bps:2500,finality_fee_service_bps:0}
}
#[test]
fn minimal_nominal_bypasses_only_subsidy_carve_and_build_matches_compare(){
    let cbm=manager();let h=BlockHash::from_u64_word;
    let script=|n|ScriptPublicKey::new(0,scriptvec![0xAA,n]);
    let dag=GhostdagData::new(10,0.into(),h(1),BlockHashes::new(vec![h(1),h(2)]),
        BlockHashes::new(vec![h(3),h(4),h(5),h(6)]),Default::default());
    let mut rewards=BlockHashMap::default();
    for (id,subsidy) in [(1,1000),(2,1000),(3,500),(4,500),(5,500),(6,0)]{
        rewards.insert(h(id),BlockRewardData::new(subsidy,100,40,script(id as u8)));
    }
    let non_daa:BlockHashSet=[h(4),h(6)].into_iter().collect();
    let rounds:BlockHashSet=[h(6)].into_iter().collect();
    let sources:BlockHashSet=[h(1),h(3),h(4)].into_iter().collect();
    let withheld:BlockHashMap<u64>=[(h(3),50),(h(4),500)].into_iter().collect();
    // Normal fee 60 -> worker54/validator6; finality fee40 -> worker10/validator30.
    // Only the two ordinary subsidy sources fund the 120 inclusion pool.
    for (fs,pool_expected,total_expected) in [(split(6200,2500,500),555,3455),(split(9200,0,0),180,3530)]{
        let pool=cbm.coinbase_validator_pool_with_minimal_sources_v1(&dag,&rewards,&non_daa,&fs,
            &Default::default(),&rounds,&sources);
        assert_eq!(pool,pool_expected);
        let payouts=vec![TransactionOutput::new(pool,script(88))];
        for own_red in [false,true]{
            let miner=MinerData::new(script(99),vec![]);
            let built=cbm.expected_coinbase_transaction_with_minimal_sources_v1(10,0,miner.clone(),&dag,&rewards,&non_daa,
                &payouts,Some(&fs),(1,1),20,&Default::default(),own_red,&withheld,&rounds,&Default::default(),&sources).unwrap();
            let value=|who|built.tx.outputs.iter().filter(|o|o.script_public_key==script(who)).map(|o|o.value).sum::<u64>();
            assert_eq!(value(1),1044,"C-U plus the unchanged worker fees");
            assert_eq!(value(2),u64::from(fs.subsidy_worker_base_bps)/10+64);
            assert_eq!(value(3),if own_red{514}else{0});
            assert_eq!(value(5),if own_red{u64::from(fs.subsidy_worker_base_bps)/20+64}else{0});
            assert_eq!(value(6),100,"round fees retain their original whole payout");
            assert_eq!(value(88),pool_expected);
            assert_eq!(value(99),if own_red{64+120}else{514+64+u64::from(fs.subsidy_worker_base_bps)/20+64+120});
            assert_eq!(built.tx.outputs.iter().map(|o|o.value).sum::<u64>(),total_expected);
            assert!(cbm.compare_coinbase_transaction_with_minimal_sources_v1(&built.tx,10,0,miner.clone(),&dag,&rewards,&non_daa,
                &payouts,Some(&fs),(1,1),20,&Default::default(),own_red,&withheld,&rounds,&Default::default(),&sources).unwrap().matches);
            assert!(!cbm.compare_coinbase_transaction_v2(&built.tx,10,0,miner.clone(),&dag,&rewards,&non_daa,
                &payouts,Some(&fs),(1,1),20,&Default::default(),own_red,&withheld,&rounds,&Default::default()).unwrap().matches);
            let old=cbm.expected_coinbase_transaction(10,0,miner.clone(),&dag,&rewards,&non_daa,&payouts,Some(&fs),
                (1,1),20,&Default::default(),own_red,&withheld,&rounds,&Default::default()).unwrap();
            let empty=cbm.expected_coinbase_transaction_with_minimal_sources_v1(10,0,miner,&dag,&rewards,&non_daa,&payouts,Some(&fs),
                (1,1),20,&Default::default(),own_red,&withheld,&rounds,&Default::default(),&Default::default()).unwrap();
            assert_eq!(borsh::to_vec(&old.tx).unwrap(),borsh::to_vec(&empty.tx).unwrap(),"legacy wrapper keeps exact bytes");
        }
    }
}
#[test]
fn oversized_unused_source_is_withheld_before_any_carved_blue_or_red_accumulation(){
    let cbm=manager();let h=BlockHash::from_u64_word;let script=|n|ScriptPublicKey::new(0,scriptvec![0xAA,n]);
    let dag=GhostdagData::new(10,0.into(),h(1),BlockHashes::new(vec![h(1),h(2)]),
        BlockHashes::new((3..=10).map(h).collect()),Default::default());
    let mut rewards=BlockHashMap::default();let mut withheld=BlockHashMap::default();let mut sources=BlockHashSet::default();
    for id in 1..=10{
        rewards.insert(h(id),BlockRewardData::new(u64::MAX,100,40,script(id as u8)));
        withheld.insert(h(id),u64::MAX);sources.insert(h(id));
    }
    let fs=split(9200,0,0);
    assert_eq!(cbm.coinbase_validator_pool_with_minimal_sources_v1(&dag,&rewards,&Default::default(),&fs,
        &Default::default(),&Default::default(),&sources),360);
    for own_red in [false,true]{
        let built=cbm.expected_coinbase_transaction_with_minimal_sources_v1(10,0,MinerData::new(script(99),vec![]),
            &dag,&rewards,&Default::default(),&[],Some(&fs),(1,1),u64::MAX,&Default::default(),
            own_red,&withheld,&Default::default(),&Default::default(),&sources).unwrap();
        assert_eq!(built.tx.outputs.iter().map(|o|o.value).sum::<u64>(),640);
    }
}
