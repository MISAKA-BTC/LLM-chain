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
    let withheld:BlockHashMap<u64>=[(h(3),500),(h(4),500)].into_iter().collect();
    // The nonselected red keeps only fees. A partial subsidy release is parent-only.
    // Normal fee 60 -> worker54/validator6; finality fee40 -> worker10/validator30.
    // Only the two ordinary subsidy sources fund the 120 inclusion pool.
    for (fs,pool_expected,total_expected) in [(split(6200,2500,500),555,3005),(split(9200,0,0),180,3080)]{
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
            assert_eq!(value(3),if own_red{64}else{0});
            assert_eq!(value(5),if own_red{u64::from(fs.subsidy_worker_base_bps)/20+64}else{0});
            assert_eq!(value(6),100,"round fees retain their original whole payout");
            assert_eq!(value(88),pool_expected);
            assert_eq!(value(99),if own_red{64+120}else{64+64+u64::from(fs.subsidy_worker_base_bps)/20+64+120});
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

#[test]
fn t12_fallback_normal_fees_round_per_source_and_reorg_restores_each_payee_once() {
    use kaspa_consensus_core::{tx::PopulatedTransaction, utxo::utxo_diff::UtxoDiff};

    // accounting26/report.gz rows joined to fees.json by (merging hash, source hash).
    // Each row is a distinct merge (including both at 30515). Source hashes and DAG
    // colors below are synthetic. Preserve the observed fees, scripts and split.
    let scripts: [ScriptPublicKey; 2] = [
        "000076c440319168f2e62af7b1f30b07c12431a2c61be6dd667da33e2b612172fd5afb803fd9d41106cf795767e3c5bc7fda9820e47c6474c82b4e1c2ded38d79fb3c2934d88a6".parse().unwrap(),
        "000076c44036133d6684f4a3810ea77259f35576aadcf81c616fbf6b5c650a9086aedfbf12d3e32de5c96cc2442311226b42ab5901526b059551f04498b6da97ba1d18289688a6".parse().unwrap(),
    ];
    type Source = (&'static [u64], usize, u64, u64); // accepted fees, script index, worker, validator
    let merges: &[(u64, &[Source])] = &[
        (30_489, &[(&[805_387], 1, 724_849, 80_538)]),
        (30_490, &[(&[835_412], 1, 751_871, 83_541)]),
        (30_491, &[(&[781_000], 1, 702_900, 78_100)]),
        (30_493, &[(&[705_000], 1, 634_500, 70_500)]),
        (30_494, &[(&[854_487, 772_200], 1, 1_464_019, 162_668)]),
        (30_502, &[(&[732_437], 1, 659_194, 73_243)]),
        (30_503, &[(&[624_200], 1, 561_780, 62_420)]),
        (30_504, &[(&[752_187], 1, 676_969, 75_218)]),
        (30_506, &[(&[593_812], 0, 534_431, 59_381)]),
        (30_507, &[(&[735_637, 695_062], 0, 1_287_630, 143_069)]),
        (30_515, &[(&[798_862], 0, 718_976, 79_886)]),
        (30_515, &[(&[800_112], 0, 720_101, 80_011)]),
        (30_517, &[(&[834_800], 1, 751_320, 83_480)]),
        (30_519, &[(&[800_962], 0, 720_866, 80_096)]),
        (30_520, &[(&[830_275, 613_125], 0, 1_299_060, 144_340)]),
        (30_528, &[(&[676_375], 0, 608_738, 67_637)]),
        (30_529, &[(&[781_787], 0, 703_609, 78_178)]),
        (30_530, &[(&[809_150], 1, 728_235, 80_915)]),
        (30_532, &[(&[770_362], 1, 693_326, 77_036)]),
        (30_533, &[(&[800_312, 684_025], 0, 1_335_904, 148_433)]),
        (30_541, &[(&[763_150], 0, 686_835, 76_315)]),
        (30_542, &[(&[703_350], 0, 633_015, 70_335)]),
        (30_543, &[(&[729_762], 1, 656_786, 72_976)]),
        (30_545, &[(&[732_200], 0, 658_980, 73_220)]),
        (30_546, &[(&[886_062, 768_675], 1, 1_489_264, 165_473)]),
        (30_554, &[(&[680_412], 0, 612_371, 68_041)]),
        (30_555, &[(&[783_487], 1, 705_139, 78_348)]),
        (30_556, &[(&[779_487], 1, 701_539, 77_948)]),
        (30_557, &[(&[650_675], 0, 585_608, 65_067)]),
        (30_559, &[(&[762_825], 1, 686_543, 76_282), (&[696_275], 0, 626_648, 69_627)]),
        (30_567, &[(&[806_462], 0, 725_816, 80_646)]),
        (30_568, &[(&[708_962], 0, 638_066, 70_896)]),
        (30_569, &[(&[754_600], 0, 679_140, 75_460)]),
        (30_571, &[(&[868_712], 0, 781_841, 86_871)]),
        (30_572, &[(&[924_637, 726_475], 0, 1_486_001, 165_111)]),
        (30_580, &[(&[795_237], 0, 715_714, 79_523)]),
        (30_581, &[(&[656_225], 0, 590_603, 65_622)]),
        (30_582, &[(&[770_312], 0, 693_281, 77_031)]),
        (30_584, &[(&[800_137], 0, 720_124, 80_013)]),
        (30_585, &[(&[870_675, 736_625], 0, 1_446_570, 160_730)]),
        (30_593, &[(&[738_437], 0, 664_594, 73_843)]),
        (30_594, &[(&[728_975], 0, 656_078, 72_897)]),
        (30_595, &[(&[701_000], 0, 630_900, 70_100)]),
        (30_597, &[(&[785_037], 0, 706_534, 78_503)]),
        (30_598, &[(&[771_837, 708_437], 0, 1_332_247, 148_027)]),
    ];

    let cbm = manager();
    let fs = split(9200, 0, 0);
    let mut original = UtxoDiff::default();
    let mut replacement = UtxoDiff::default();
    let mut totals = (0_u64, 0_u64, 0_u64);
    let mut fee_count = 0;
    let mut per_tx_mismatches = Vec::new();
    let mut per_merge_mismatches = Vec::new();
    for (index, &(daa, sources)) in merges.iter().enumerate() {
        let mut rewards = BlockHashMap::default();
        let mut ids = Vec::new();
        let mut expected = Vec::new();
        let mut validator = 0;
        let mut merge_fees = 0;
        for &(fees, payee, worker, share) in sources {
            let id = BlockHash::from_u64_word(1 + index as u64 * 2 + ids.len() as u64);
            ids.push(id);
            // Same boundary as mergeset_rewards in calculate_utxo_state. No subsidy or finality fees.
            let gross = fees.iter().sum::<u64>();
            merge_fees += gross;
            fee_count += fees.len();
            let by_transaction = fees.iter().map(|&fee| split_normal_tx_fees(fee, &fs).worker_sompi).sum::<u64>();
            if by_transaction != worker {
                assert_eq!(by_transaction, worker + 1);
                per_tx_mismatches.push(daa);
            }
            rewards.insert(id, BlockRewardData::new(0, gross, 0, scripts[payee].clone()));
            expected.push(TransactionOutput::new(worker, scripts[payee].clone()));
            validator += share;
            totals.0 += gross;
            totals.1 += worker;
            totals.2 += share;
        }
        let merged = split_normal_tx_fees(merge_fees, &fs);
        if merged.validator_sompi != validator {
            assert_eq!(merged.worker_sompi + 1, merge_fees - validator);
            per_merge_mismatches.push(daa);
        }
        // Exercise both in-window payment paths for the second source at 30559.
        // Distinct extra data gives each branch its own coinbase outpoints.
        for (branch, diff) in [(0_u8, &mut original), (1, &mut replacement)] {
            let (blues, reds) = ids.split_at(if branch == 0 { 1 } else { ids.len() });
            let dag = GhostdagData::new(
                daa,
                0.into(),
                ids[0],
                BlockHashes::new(blues.to_vec()),
                BlockHashes::new(reds.to_vec()),
                Default::default(),
            );
            let empty = BlockHashSet::default();
            // The pool is not a payment to an individual validator.
            let pool = cbm.coinbase_validator_pool(&dag, &rewards, &empty, &fs, &empty, &empty);
            assert_eq!(pool, validator, "validator pool at {daa}");
            let miner = MinerData::new(ScriptPublicKey::new(0, scriptvec![0xAA]), vec![branch, index as u8]);
            let built = cbm
                .expected_coinbase_transaction(
                    daa,
                    0,
                    miner,
                    &dag,
                    &rewards,
                    &empty,
                    &[],
                    Some(&fs),
                    (1, 1),
                    0,
                    &empty,
                    true,
                    &Default::default(),
                    &empty,
                    &Default::default(),
                )
                .unwrap();
            assert_eq!(built.tx.outputs, expected, "worker outputs at {daa}");
            diff.add_transaction(&PopulatedTransaction::new(&built.tx, vec![]), daa).unwrap();
        }
    }
    assert_eq!(fee_count, 54);
    assert_eq!(per_tx_mismatches, [30_520, 30_572, 30_585, 30_598]);
    assert_eq!(per_merge_mismatches, [30_559]);
    assert_eq!(totals, (40_876_110, 36_788_515, 4_087_595));
    assert_eq!(original.add.len(), 46);
    assert_eq!(replacement.add.len(), 46);
    assert!(original.add.keys().all(|point| !replacement.add.contains_key(point)));

    let mut selected = original.clone();
    for (old, new) in [(&original, &replacement), (&replacement, &original)] {
        selected.with_diff_in_place(&old.as_reversed()).unwrap();
        assert_eq!(selected, UtxoDiff::default());
        selected.with_diff_in_place(new).unwrap();
        assert_eq!(&selected, new);
        assert_eq!(selected.add.values().map(|entry| entry.amount).sum::<u64>(), totals.1);
        assert!(selected.with_diff(new).is_err(), "duplicate coinbase outpoints must be rejected");
    }
}

#[test]
fn only_the_selected_minimal_source_can_release_subsidy_after_a_parent_change() {
    let cbm = manager();
    let h = BlockHash::from_u64_word;
    let script = |n| ScriptPublicKey::new(0, scriptvec![0xAA, n]);
    let miner = MinerData::new(script(7), vec![]);
    let sources: BlockHashSet = [h(1), h(2), h(3)].into_iter().collect();
    let rewards: BlockHashMap<_> = (1..=3)
        .map(|n| (h(n), BlockRewardData::new(n * 100, 5, 0, script(n as u8))))
        .collect();
    let fs = split(6200, 2500, 500);
    for (selected, sibling) in [(1, 2), (2, 1)] {
        let dag = GhostdagData::new(10, 0.into(), h(selected), BlockHashes::new(vec![h(selected), h(sibling)]),
            BlockHashes::new(vec![h(3)]), Default::default());
        let held: BlockHashMap<u64> = [(h(sibling), sibling * 100), (h(3), 300)].into_iter().collect();
        for carve in [None, Some(&fs)] {
            for own_red in [false, true] {
                let build = |dag: &GhostdagData, parent_hold, others: &BlockHashMap<u64>| {
                    cbm.expected_coinbase_transaction_with_minimal_sources_v1(10, 0, miner.clone(), dag, &rewards,
                        &Default::default(), &[], carve, (0, 0), parent_hold, &Default::default(), own_red, others,
                        &Default::default(), &Default::default(), &sources)
                };
                let fees = if carve.is_some() { split_normal_tx_fees(5, &fs).worker_sompi } else { 5 };
                for parent_hold in [0, 11, selected * 100] {
                    let built = build(&dag, parent_hold, &held).unwrap();
                    assert_eq!(built.tx.outputs.iter().map(|o| o.value).sum::<u64>(), selected * 100 - parent_hold + 3 * fees);
                }
                let actual = build(&dag, 11, &held).unwrap().tx;
                for n in [sibling, 3] {
                    for other_hold in [None, Some(0), Some(n * 100 - 1), Some(n * 100 + 1)] {
                        let mut bad = held.clone();
                        bad.remove(&h(n));
                        if let Some(v) = other_hold { bad.insert(h(n), v); }
                        assert!(matches!(build(&dag, 11, &bad), Err(CoinbaseError::LocalNativeCapacityUnavailable(_))));
                        assert!(matches!(cbm.compare_coinbase_transaction_with_minimal_sources_v1(
                            &actual, 10, 0, miner.clone(), &dag, &rewards, &Default::default(), &[], carve,
                            (0, 0), 11, &Default::default(), own_red, &bad, &Default::default(), &Default::default(), &sources,
                        ), Err(NativeDecodeErrorV1::Resource(_))));
                    }
                }
                assert!(build(&dag, selected * 100 + 1, &held).is_err());
                let mut duplicate = dag.clone();
                BlockHashes::make_mut(&mut duplicate.mergeset_reds).push(h(selected));
                assert!(build(&duplicate, 11, &held).is_err());
                let mut repeated = dag.clone();
                BlockHashes::make_mut(&mut repeated.mergeset_blues).push(h(selected));
                assert!(build(&repeated, 11, &held).is_err());
            }
        }
    }
}
