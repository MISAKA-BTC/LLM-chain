//! Signed continuation on two branches of the same finalized owner.
//! The same two-input transaction is accepted at different sibling scores.
use super::*;
use owner::spend;
use rocksdb::WriteBatch;
use std::sync::Arc;

fn row(id: Hash64) -> Vec<u8> {
    [b"isolated/PQ02/spend/".as_slice(), id.as_byte_slice()].concat()
}

fn following<'a>(parent: &Block<'_>, stock: Resources, block: Hash64, daa: u64, selected: &'a View<'_>) -> Block<'a> {
    let mut reserved = parent.reserved;
    reserved.used.0[5] += stock.0[5];
    let window = Window { parent: parent.block, ..parent.window };
    Block { window, block, containing_daa: daa, accepting_daa: daa, reserved, selected }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn exercise(
    params: &Params,
    validator: &TransactionValidator,
    policy: &Policy<'_>,
    ledger: &owner::Ledger,
    enrollment: &owner::Enrollment,
    key: &[u8; 64],
    signer: &PrivateKey,
    rng: &mut StdRng,
    view: &View<'_>,
    first: Block<'_>,
    pos: Origin,
    split: &Transaction,
    first_cost: Resources,
    reconnect: impl Fn() -> Arc<DB>,
    interrupted: &std::path::Path,
    replay: impl Fn(
        &Journal,
        &[(Origin, &Transaction)],
        Option<SpendSwitch<'_>>,
        &[Block<'_>],
    ) -> io::Result<(UtxoCollection, Option<WriteBatch>)>,
) {
    let prefix = [(pos, split)];
    let coins = {
        let db = reconnect();
        let journal = Journal::new(db.clone());
        let read = || replay(&journal, &prefix, None, &[first]);
        let bytes = db.get(row(first.block)).unwrap().unwrap();
        db.put(row(first.block), &bytes[1..]).unwrap();
        assert!(read().is_err());
        db.put(row(first.block), &bytes).unwrap();
        let (coins, batch) = read().unwrap();
        assert!(batch.is_none());
        assert_eq!(coins.len(), 3);
        let amount = |i| coins[&TransactionOutpoint::new(split.id(), i)].amount;
        assert_eq!((amount(0), amount(1), amount(2)), (30_000_000, 40_000_000, 28_500_000));
        let fee = 98_600_000 - amount(0) - amount(1) - amount(2);
        assert_eq!(fee, 100_000);
        eprintln!("successor daa=90 recipient={} change={} fee={fee} restart=true", amount(0), amount(1) + amount(2));
        coins
    };
    let mut history = (*view.history).clone();
    history.insert(first.block);
    let shared = View { parent: first.block, history: &history, funds: &coins, ..*view };
    let a = following(&first, first_cost, h(403), 91, &shared);
    let b = following(&first, first_cost, h(405), 94, &shared);
    let lookup =
        |funds: &UtxoCollection, tx: &Transaction| tx.inputs.iter().map(|i| funds[&i.previous_outpoint].clone()).collect::<Vec<_>>();
    let make =
        |block: &Block<'_>, funds: &UtxoCollection, points: &[TransactionOutpoint], recipient: u64, value: u64, rng: &mut StdRng| {
            let inputs =
                points.iter().map(|p| TransactionInput::new(*p, spend::witness(key, &[0; SIGNATURE_BYTES]).unwrap(), 0, 1)).collect();
            let balance = points.iter().map(|p| funds[p].amount).sum::<u64>();
            let outputs = vec![
                TransactionOutput::new(value, p2pkh_mldsa87_spk(&h(recipient).as_bytes())),
                TransactionOutput::new(balance - value - 100_000, funds[&points[0]].script_public_key.clone()),
            ];
            let mut tx =
                Transaction::new(TX_VERSION, inputs, outputs, 0, kaspa_consensus_core::subnets::SUBNETWORK_ID_NATIVE, 0, vec![]);
            let populated = PopulatedTransaction::new(&tx, lookup(funds, &tx));
            let mass = validator.mass_calculator.calc_contextual_masses(&populated).unwrap();
            tx.set_mass(mass.storage_mass);
            let digests = ledger.spend_digests(params, policy, block, enrollment, &populated).unwrap();
            if points.len() == 2 {
                assert_ne!(digests[0], digests[1]);
            }
            for (input, digest) in tx.inputs.iter_mut().zip(digests) {
                let sig = signer.try_sign_with_rng(rng, digest.as_byte_slice(), spend::DOMAIN, false).unwrap();
                input.signature_script = spend::witness(key, &sig).unwrap();
            }
            tx
        };
    let verify = |block: &Block<'_>, funds: &UtxoCollection, signed: &Transaction| {
        let entries = lookup(funds, signed);
        validator.accept_isolated_successor_spend(
            params,
            ledger,
            policy,
            block,
            &FundingFixture::new(block).at(funds),
            2,
            enrollment,
            &PopulatedTransaction::new(signed, entries),
            0,
            None,
        )
    };
    let points = [TransactionOutpoint::new(split.id(), 1), TransactionOutpoint::new(split.id(), 2)];
    let merge = make(&a, &coins, &points, 801, 18_400_000, rng);
    let populated = PopulatedTransaction::new(&merge, lookup(&coins, &merge));
    let check = |fixture: &FundingFixture, available: &UtxoCollection| {
        validator.accept_isolated_successor_spend(
            params,
            ledger,
            policy,
            &a,
            &fixture.at(available),
            2,
            enrollment,
            &populated,
            0,
            None,
        )
    };
    let mut locked = FundingFixture::new(&a);
    locked.lock(points[1]);
    assert!(matches!(check(&locked,&coins),Err(TxRuleError::SpendsNonReleasableBond(p)) if p==points[1]));
    FundingFixture::new(&a).check_second_input(params, &a, &coins, &populated);
    let wrong_parent = View { parent: h(991), ..shared };
    let other = Block { selected: &wrong_parent, ..a };
    assert!(matches!(check(&FundingFixture::new(&other), &coins), Err(TxRuleError::LocalNativeCapacityUnavailable(_))));
    let mut different = coins.clone();
    different.get_mut(&points[1]).unwrap().block_daa_score -= 1;
    assert!(matches!(check(&FundingFixture::new(&a), &different), Err(TxRuleError::PqInputUnauthorized(1))));
    assert!(matches!(check(&FundingFixture::new(&b), &coins), Err(TxRuleError::LocalNativeCapacityUnavailable(_))));
    let mut duplicate = merge.clone();
    duplicate.inputs[1] = duplicate.inputs[0].clone();
    duplicate.finalize();
    assert!(matches!(verify(&a, &coins, &duplicate), Err(TxRuleError::TxDuplicateInputs)));
    let mut swapped = merge.clone();
    let (left, right) = swapped.inputs.split_at_mut(1);
    std::mem::swap(&mut left[0].signature_script, &mut right[0].signature_script);
    assert_eq!(swapped.id(), merge.id());
    assert!(verify(&a, &coins, &swapped).is_err());
    let mut short = a;
    short.reserved.gc2.0[2] = policy.total.0[2] - 2 * policy.slh_verify_work + 1;
    assert!(verify(&short, &coins, &merge).is_err());
    short.reserved.gc2.0[2] -= 1;
    let work = verify(&short, &coins, &merge).unwrap().required();
    assert_eq!(work.0[2], 254);
    let after = |block: &Block<'_>| {
        let spent = verify(block, &coins, &merge).unwrap();
        let mut next = coins.clone();
        for point in points {
            next.remove(&point).unwrap();
        }
        next.extend(spent.diff().add.clone());
        next
    };
    let coins_a = after(&a);
    let coins_b = after(&b);
    let change = TransactionOutpoint::new(merge.id(), 1);
    assert_eq!(coins_a[&change].amount, 50_000_000);
    let mut ha = history.clone();
    ha.insert(a.block);
    let mut hb = history.clone();
    hb.insert(b.block);
    let selected_a = View { history: &ha, parent: a.block, funds: &coins_a, ..shared };
    let selected_b = View { history: &hb, parent: b.block, funds: &coins_b, ..shared };
    let a2 = following(&a, work, h(404), 92, &selected_a);
    let b2 = following(&b, work, h(406), 95, &selected_b);
    let left = make(&a2, &coins_a, &[change], 802, 10_000_000, rng);
    let right = make(&b2, &coins_b, &[change], 803, 9_000_000, rng);
    let old = [(pos, split), (origin(first.block, a.block, 2), &merge), (origin(a.block, a2.block, 2), &left)];
    let new = [(pos, split), (origin(first.block, b.block, 2), &merge), (origin(b.block, b2.block, 2), &right)];
    let views = [first, a, a2, b, b2];
    let read = |journal: &Journal, current: &[(Origin, &Transaction)]| {
        replay(journal, current, None, &views).map(|(coins, batch)| {
            assert!(batch.is_none());
            coins
        })
    };
    let replace = |journal: &Journal, current: &[(Origin, &Transaction)], keep, replacement: &[(Origin, &Transaction)], limit| {
        replay(journal, current, Some(SpendSwitch { keep, replacement, limit }), &views).map(|(_, batch)| batch.unwrap())
    };
    // Construct the expected outputs independently of the journal and its diff.
    let expected = |last: &Transaction, merge_score, score, recipient, amount, remainder| {
        let mut result = UtxoCollection::new();
        for (id, index, value, owner, daa) in [
            (split.id(), 0, 30_000_000, h(800), 90),
            (merge.id(), 0, 18_400_000, h(801), merge_score),
            (last.id(), 0, amount, h(recipient), score),
            (last.id(), 1, remainder, view.payer.owner, score),
        ] {
            result
                .insert(TransactionOutpoint::new(id, index), UtxoEntry::new(value, p2pkh_mldsa87_spk(&owner.as_bytes()), daa, false));
        }
        result
    };
    let prefix_snapshot;
    {
        let db = reconnect();
        let journal = Journal::new(db.clone());
        prefix_snapshot = snapshot(&db);
        let batch = replace(&journal, &prefix, 1, &old[1..], LIMIT).unwrap();
        db.write(batch).unwrap();
    }
    let old_snapshot;
    {
        let db = reconnect();
        let journal = Journal::new(db.clone());
        let current = read(&journal, &old).unwrap();
        old_snapshot = snapshot(&db);
        assert_eq!(current, expected(&left, 91, 92, 802, 10_000_000, 39_900_000));
        let retained = TransactionOutpoint::new(merge.id(), 0);
        assert_eq!(current[&retained].block_daa_score, 91);
        assert_eq!(current[&TransactionOutpoint::new(left.id(), 1)].amount, 39_900_000);
        assert!(!current.contains_key(&change));
        let transition = |limit| replace(&journal, &old, 1, &new[1..], limit);
        assert!(replace(&journal, &old, 4, &[], LIMIT).is_err());
        assert!(replace(&journal, &old, 1, &old[1..], LIMIT).is_err());
        assert!(replace(&journal, &old, 1, &new[2..], LIMIT).is_err());
        assert!(replace(&journal, &old, 1, &[(new[1].0, &swapped), new[2]], LIMIT).is_err());
        assert!(replace(&journal, &old, 1, &[new[1], (new[2].0, &merge)], LIMIT).is_err());
        let saved = db.get(row(a.block)).unwrap().unwrap();
        db.delete(row(a.block)).unwrap();
        assert!(transition(LIMIT).is_err());
        db.put(row(a.block), &saved).unwrap();
        db.put(row(h(999)), &saved).unwrap();
        assert!(transition(LIMIT).is_err());
        db.delete(row(h(999))).unwrap();
        let abandoned = transition(LIMIT).unwrap();
        let size = abandoned.size_in_bytes() as u64;
        drop(abandoned);
        assert!(transition(size - 1).is_err());
        assert_eq!(snapshot(&db), old_snapshot);
        db.write(transition(size).unwrap()).unwrap();
        if std::env::var_os(SWITCH_WRITER).is_some() {
            std::process::exit(74);
        }
        eprintln!("successor switch keep=1 retired=2 added=2 inputs=2 work={} batch_bytes={size}", work.0[2]);
    }
    {
        let db = reconnect();
        let journal = Journal::new(db.clone());
        assert!(read(&journal, &old).is_err());
        let next = read(&journal, &new).unwrap();
        let retained = TransactionOutpoint::new(merge.id(), 0);
        assert!(interrupted.join("CURRENT").is_file());
        let recovered = ConnBuilder::default().with_files_limit(10).with_db_path(interrupted.to_path_buf()).build().unwrap();
        assert_eq!(read(&Journal::new(recovered.clone()), &new).unwrap(), next);
        assert_eq!(snapshot(&recovered), snapshot(&db));
        eprintln!("successor writer_exit=74 restart_matches_clean=true");
        assert_eq!(next, expected(&right, 94, 95, 803, 9_000_000, 40_900_000));
        assert_eq!(next[&retained].block_daa_score, 94);
        assert_eq!(next[&TransactionOutpoint::new(right.id(), 1)].amount, 40_900_000);
        assert!(!next.contains_key(&change));
        assert!(!next.contains_key(&TransactionOutpoint::new(left.id(), 0)));
        assert_eq!(next.values().map(|v| v.amount).sum::<u64>(), 98_300_000);
        db.write(replace(&journal, &new, 1, &old[1..], LIMIT).unwrap()).unwrap();
        assert_eq!(snapshot(&db), old_snapshot);
        db.write(replace(&journal, &old, 1, &[], LIMIT).unwrap()).unwrap();
        assert_eq!(snapshot(&db), prefix_snapshot);
        db.write(replace(&journal, &prefix, 0, &[], LIMIT).unwrap()).unwrap();
        eprintln!("successor switch restart=true score=91->94 total=98300000 rollback=exact");
    }
}
