use super::{Effect, State, h};
use crate::model::stores::{
    isolated_recovery_v2::{Journal, Origin},
    utxo_set::{UtxoSetStore, UtxoSetStoreReader},
};
use kaspa_consensus_core::{tx::Transaction, utxo::utxo_collection::UtxoCollection};
use kaspa_database::prelude::{ConnBuilder, StoreResultExt};

pub(super) fn check_vote_lifecycle(tx: &Transaction, state: &State, effect: &Effect, replay: impl Fn() -> Effect) {
    const LIMIT: u64 = 500_000;
    let origin = Origin { parent: h(1), accepting: h(16), carrier: h(15), ordinal: 0 };
    let (input, original) = effect.input();
    let (output, change) = effect.change().expect("the fee transaction pays change");
    assert_ne!(input, output);

    let mut expected_state = state.clone();
    let mut expected_funds = UtxoCollection::from([(*input, original.clone())]);
    effect.apply(&mut expected_state, &mut expected_funds).unwrap();
    assert_ne!(&expected_state, state);
    assert_eq!(expected_state.nonce(), state.nonce() + 1);
    assert!(expected_state.freeze().is_none());
    assert!(expected_state.successor().is_none());
    assert_eq!(expected_funds[output].amount, tx.outputs[0].value);
    assert_eq!(original.amount.checked_sub(change.amount), Some(effect.fee));

    let original_state = |journal: &mut Journal| {
        assert_eq!(journal.read().unwrap(), None);
        assert_eq!(journal.funds().get(input).unwrap().as_ref(), original);
        assert!(journal.funds().get(output).optional().unwrap().is_none());
    };
    let accepted_state = |journal: &mut Journal| {
        let (accepted, persisted) = journal.read().unwrap().expect("committed vote");
        assert_eq!(accepted, origin.accepting);
        assert_eq!(persisted.nonce(), state.nonce() + 1);
        // Full state equality covers the pending seat and its carrier, signed
        // transaction and signature references, as well as the fee nonce.
        assert_eq!(persisted, expected_state);
        assert!(journal.funds().get(input).optional().unwrap().is_none());
        let persisted_change = journal.funds().get(output).unwrap();
        assert_eq!(persisted_change.as_ref(), change);
        assert_eq!(original.amount.checked_sub(persisted_change.amount), Some(effect.fee));
    };

    let dir = kaspa_database::utils::get_kaspa_tempdir();
    let open = || ConnBuilder::default().with_files_limit(10).with_db_path(dir.path().to_owned()).build().unwrap();
    let mut wrong_tx = tx.clone();
    wrong_tx.inputs[0].signature_script[0] ^= 1;
    assert_eq!(wrong_tx.id(), tx.id());
    {
        let db = open();
        let mut journal = Journal::new(db.clone());
        journal.funds().write_many(&[(*input, original.clone())]).unwrap();
        original_state(&mut journal);
        assert!(journal.attach(Origin { parent: h(17), ..origin }, tx, state, effect, LIMIT).is_err());
        assert!(journal.attach(Origin { carrier: h(17), ..origin }, tx, state, effect, LIMIT).is_err());
        assert!(journal.attach(origin, &wrong_tx, state, effect, LIMIT).is_err());
        assert!(journal.attach(origin, tx, state, effect, 1).is_err());

        let abandoned = journal.attach(origin, tx, state, effect, LIMIT).unwrap();
        original_state(&mut journal);
        drop(abandoned);
    }
    {
        let db = open();
        let mut journal = Journal::new(db.clone());
        original_state(&mut journal);
        let batch = journal.attach(origin, tx, state, effect, LIMIT).unwrap();
        original_state(&mut journal);
        db.write(batch).unwrap();
        accepted_state(&mut journal);
        assert!(journal.attach(origin, tx, state, effect, LIMIT).is_err());
    }
    {
        let db = open();
        let mut journal = Journal::new(db.clone());
        accepted_state(&mut journal);
        assert!(journal.detach(Origin { accepting: h(17), ..origin }, tx, effect, LIMIT).is_err());
        assert!(journal.detach(origin, &wrong_tx, effect, LIMIT).is_err());
        assert!(journal.detach(origin, tx, effect, 1).is_err());
        let mut wrong_fee = Effect::restore(&borsh::to_vec(effect).unwrap()).unwrap();
        wrong_fee.fee -= 1;
        assert!(journal.detach(origin, tx, &wrong_fee, LIMIT).is_err());

        let confirmed = replay();
        assert!(journal.detach(Origin { ordinal: 1, ..origin }, tx, &confirmed, LIMIT).is_err());
        let batch = journal.detach(origin, tx, &confirmed, LIMIT).unwrap();
        accepted_state(&mut journal);
        db.write(batch).unwrap();
        original_state(&mut journal);
        assert!(journal.detach(origin, tx, effect, LIMIT).is_err());
    }
    {
        let db = open();
        let mut journal = Journal::new(db.clone());
        original_state(&mut journal);
        let batch = journal.attach(origin, tx, state, &replay(), LIMIT).unwrap();
        original_state(&mut journal);
        db.write(batch).unwrap();
        accepted_state(&mut journal);
    }
    let mut journal = Journal::new(open());
    accepted_state(&mut journal);
}
