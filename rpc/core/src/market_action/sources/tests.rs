use super::*;

fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}

#[test]
fn source_hint_is_bound_to_both_publication_clocks_and_the_selected_order() {
    let blocks = vec![h(3), h(5), h(8)];
    let fresh = || Hint {
        kind: VIEW.to_string(),
        tip: h(1),
        accepting: h(2),
        ordered_root: h(4),
        import_epoch: "5".into(),
        virtual_generation: "9007199254740993".into(),
        blocks: blocks.clone(),
    };
    let validate = |hint: Hint| hint.checked(h(1), h(2), h(3), h(4), 5, 9007199254740993);
    let wire = serde_json::to_string(&fresh()).unwrap();
    assert_eq!(validate(serde_json::from_str(&wire).unwrap()).unwrap(), blocks);
    for mixed in [
        Hint { tip: h(9), ..fresh() },
        Hint { accepting: h(8), ..fresh() },
        Hint { ordered_root: h(11), ..fresh() },
        Hint { import_epoch: "05".into(), ..fresh() },
        Hint { virtual_generation: "9007199254740992".into(), ..fresh() },
        Hint { kind: super::super::VIEW.into(), ..fresh() },
    ] {
        assert!(validate(mixed).is_err());
    }
    for invalid in [
        vec![],
        vec![h(3), h(2)],
        vec![h(3), Hash64::default()],
        vec![h(5), h(3)],
        vec![h(3), h(4), h(4)],
        (3..=3 + MAX_GROUPS as u64).map(h).collect(),
    ] {
        assert!(validate(Hint { blocks: invalid, ..fresh() }).is_err());
    }
}

#[test]
fn regroup_preserves_parent_coinbase_empty_group_and_original_body_indices() {
    let ids = Locations::from([(h(30), (h(10), 0)), (h(20), (h(8), 49)), (h(21), (h(8), 1))]);
    let groups = regroup(&[h(10), h(3), h(8)], &ids).unwrap();
    assert_eq!(groups.iter().map(|g| g.block_hash).collect::<Vec<_>>(), [h(10), h(3), h(8)]);
    assert_eq!(groups[0].accepted_transactions[0].index_within_block, 0);
    assert!(groups[1].accepted_transactions.is_empty());
    assert_eq!(
        groups[2].accepted_transactions.iter().map(|t| (t.transaction_id, t.index_within_block)).collect::<Vec<_>>(),
        [(h(21), 1), (h(20), 49)]
    );
    assert!(regroup(&[h(10), h(3)], &ids).is_err());
    assert!(regroup(&[h(10)], &Locations::new()).is_err());
}
