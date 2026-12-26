//! Synthetic selected views, real payer policy, pricing, ML-DSA transaction
//! signatures, immutable reservation and change-chain checks. No admission RPC.
use super::super::cycle::legacy_binding;
use super::*;
use crate::palw_tb1_holder::successor_exchange::{
    fast_cycle::Pending,
    funding::{action_id, action_journal},
};
use kaspa_consensus_core::{
    api::ConsensusApi,
    palw_state_v2::{PalwChainStateV2, PalwStateV2Error},
    palw_tb1::fast_cycle_release::{ReconstructedCycleSeedV1, certificate_payload},
    tx::{Transaction, UtxoEntry},
};
use kaspa_pq_validator_core::palw_carrier::prepare_holder_carrier;

const CAP: u64 = 1_000_000;

struct Ledger {
    tip: Hash64,
    epoch: u64,
    daa: u64,
    coins: Vec<(TransactionOutpoint, UtxoEntry)>,
    locked: Vec<TransactionOutpoint>,
}

impl ConsensusApi for Ledger {
    fn get_sink(&self) -> Hash64 {
        self.tip
    }
    fn get_virtual_daa_score(&self) -> u64 {
        self.daa
    }
    fn is_consensus_in_transitional_ibd_state(&self) -> bool {
        false
    }
    fn pruning_import_status(
        &self,
    ) -> Result<
        (kaspa_consensus_core::pruning::PruningImportSessionStateV1, bool),
        kaspa_consensus_core::errors::pruning::PruningImportError,
    > {
        let mut state = kaspa_consensus_core::pruning::PruningImportSessionStateV1::default();
        state.epoch = self.epoch;
        Ok((state, true))
    }
    fn get_virtual_utxo_entry(&self, point: TransactionOutpoint) -> Option<UtxoEntry> {
        self.coins.iter().find_map(|(p, e)| (*p == point).then(|| e.clone()))
    }
    fn palw_locked_bond_outpoints_checked_v3(&self) -> Result<Vec<TransactionOutpoint>, PalwStateV2Error> {
        Ok(self.locked.clone())
    }
    fn palw_tb1_read_schedule_state(
        &self,
        tip: Hash64,
        block: Hash64,
        read: &mut dyn FnMut(&PalwChainStateV2) -> io::Result<()>,
    ) -> io::Result<()> {
        assert_eq!((tip, block), (self.tip, self.tip));
        read(&PalwChainStateV2::genesis())
    }
}

fn certificate(sequence: u64, name: &str, root: u64) -> Pending {
    let h = Hash64::from_u64_word;
    let (lease, round) = (h(100), h(1_000 + sequence));
    let payload = certificate_payload(
        round,
        h(2_000 + sequence),
        h(3_000 + sequence),
        ReconstructedCycleSeedV1 { release_root: h(root), seed: [11; 32] },
    );
    Pending {
        lease,
        sequence,
        round,
        action: digest(&borsh::to_vec(&(lease, sequence, round, name)).unwrap()),
        name: name.into(),
        payload,
    }
}

fn setup(path: &Path) -> (Config, ml_dsa_87::MLDSA87KeyPair, AutonomousOperationPolicyV1, Ledger) {
    let (config, key, mut terms) = fixture();
    terms.maximum_fee_per_action_sompi = CAP;
    terms.maximum_total_fees_sompi = 3 * CAP;
    terms.maximum_reserved_input_sompi = 30_000_000;
    terms.maximum_signed_bytes = 100_000;
    terms.maximum_retry_bytes = 500_000;
    terms.confirmed_change =
        Some(ConfirmedChangeAuthorityV1 { maximum_depth: 2, maximum_outputs: 2, maximum_total_sompi: 20_000_000 });
    save(path, &key, &terms);
    let entry =
        UtxoEntry::new(10_000_000, kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&terms.payer.as_bytes()), 1, false);
    let ledger = Ledger { tip: Hash64::from_u64_word(88), epoch: 0, daa: 10, coins: vec![(point(1), entry)], locked: vec![] };
    (config, key, terms, ledger)
}

#[test]
fn certificate_reopens_unchanged_payment_after_change_is_reaccepted() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let (config, key, terms, mut view) = setup(path);
    let open = || Policy::open(path, terms.genesis, terms.fee_plan, &key.verification_key).unwrap().unwrap();
    let h = Hash64::from_u64_word;
    let worker = h(99);
    let fund = |p: &mut Policy, v: &Ledger, row: &Pending, ready: bool| -> io::Result<Option<Transaction>> {
        p.fund_cycle_packet(path, v, &config, v.tip, v.epoch, worker, row, &key, CAP, &|_| false, || {
            if ready { Ok(()) } else { Err(io::ErrorKind::WouldBlock.into()) }
        })
    };
    let parent = fund(&mut open(), &view, &certificate(101, "certificate-012", 12), true).unwrap().unwrap();
    let change = TransactionOutpoint::new(parent.id(), 0);
    let output = &parent.outputs[0];
    view.coins = vec![(change, UtxoEntry::new(output.value, output.script_public_key.clone(), 11, false))];
    view.tip = h(89);
    view.daa = 12;
    let row = certificate(102, "certificate-4", 13);
    let action = action_id(terms.genesis, worker, &format!("resident-{}", row.action)).unwrap();
    // The observation was stale at the signature barrier, after reservation.
    assert_eq!(fund(&mut open(), &view, &row, false).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    let intent = path.join(format!("funded-action-{action}.intent"));
    let signed = path.join(format!("funded-action-{action}.signed"));
    assert!(!intent.exists() && !signed.exists());
    let budget = |p: &Policy| (p.reservations.clone(), p.reserved_fees, p.reserved_input, p.signed_bytes);
    let original = budget(&open());
    assert_eq!(original.0.len(), 2);
    assert_eq!(original.0[&action].sources, vec![change]);
    view.tip = h(90);
    view.epoch += 1;
    view.daa = 14;
    view.coins[0].1.block_daa_score = 13;
    let first = fund(&mut open(), &view, &row, true).unwrap().unwrap();
    let encoded = borsh::to_vec(&first).unwrap();
    let history = || (std::fs::read(&intent).unwrap(), std::fs::read(&signed).unwrap());
    let bytes = history();
    assert_eq!(first.inputs[0].previous_outpoint, change);
    assert_eq!(original.0[&action].fee_sompi, output.value - first.outputs[0].value);
    assert_eq!(budget(&open()), original);
    view.tip = h(91);
    view.epoch += 1;
    view.daa = 16;
    view.coins[0].1.block_daa_score = 15;
    let second = fund(&mut open(), &view, &row, true).unwrap().unwrap();
    assert_eq!(borsh::to_vec(&second).unwrap(), encoded);
    action_journal::require_original(path, action, original.0[&action].binding, &second).unwrap();
    assert_eq!(fund(&mut open(), &view, &row, false).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    assert!(fund(&mut open(), &view, &certificate(102, "certificate-4", 99), true).is_err());
    view.daa = 9;
    assert!(fund(&mut open(), &view, &row, true).is_err());
    view.daa = 16;
    view.locked.push(change);
    assert!(fund(&mut open(), &view, &row, true).unwrap().is_none());
    view.locked.clear();
    // A selected reappearance of the parent input contradicts the change.
    view.coins.push((point(1), UtxoEntry::new(10_000_000, output.script_public_key.clone(), 1, false)));
    assert_eq!(fund(&mut open(), &view, &row, true).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    view.coins.pop();
    let stale = open().fund_cycle_packet(path, &view, &config, view.tip, view.epoch - 1, worker, &row, &key, CAP, &|_| false, || {
        panic!("stale import generation reached signing")
    });
    assert_eq!(stale.unwrap_err().kind(), io::ErrorKind::WouldBlock);
    view.coins[0].1.script_public_key = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&[11; 64]);
    assert!(fund(&mut open(), &view, &row, true).unwrap().is_none());
    view.coins[0].1.script_public_key = output.script_public_key.clone();
    view.coins[0].1.amount -= 1;
    assert!(fund(&mut open(), &view, &row, true).is_err());
    view.coins[0] = (point(2), UtxoEntry::new(output.value, output.script_public_key.clone(), 15, false));
    assert!(fund(&mut open(), &view, &row, true).unwrap().is_none());
    assert_eq!(history(), bytes);
    assert_eq!(budget(&open()), original);
}

#[test]
fn legacy_payment_height_cannot_be_reinterpreted_as_a_new_reservation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let (config, key, terms, mut view) = setup(path);
    let open = || Policy::open(path, terms.genesis, terms.fee_plan, &key.verification_key).unwrap().unwrap();
    let worker = Hash64::from_u64_word(99);
    let row = certificate(102, "certificate-123", 14);
    let action = action_id(terms.genesis, worker, &format!("resident-{}", row.action)).unwrap();
    let (point, entry) = view.coins[0].clone();
    let prepared = prepare_holder_carrier(&config, &key.verification_key, point, &entry, row.payload.clone(), CAP).unwrap();
    let mut p = open();
    for (coinbase, class) in [(true, SourceClass::SpendableNative), (false, SourceClass::EarnedServiceIncome)] {
        let mut coin = entry.clone();
        coin.is_coinbase = coinbase;
        let binding =
            p.cycle_binding(action, &config, worker, &row, point, &coin, class, CAP, prepared.unsigned_transaction()).unwrap();
        assert_eq!(binding, legacy_binding(&config, worker, &row, point, &coin, CAP, prepared.unsigned_transaction()).unwrap());
    }
    let binding = legacy_binding(&config, worker, &row, point, &entry, CAP, prepared.unsigned_transaction()).unwrap();
    let record =
        reservation(action, &binding, &[(point, entry)], SourceClass::SpendableNative, &prepared, view.tip, view.epoch, view.daa)
            .unwrap();
    p.reserve(path, &config, record.clone()).unwrap();
    let first =
        action_journal::sign_reserved(path, action, &binding, &format!("resident-funded-{action}.borsh"), &prepared, &key, || Ok(()))
            .unwrap();
    drop(p);
    let retry =
        |v: &Ledger| open().fund_cycle_packet(path, v, &config, v.tip, v.epoch, worker, &row, &key, CAP, &|_| false, || Ok(()));
    assert_eq!(borsh::to_vec(&retry(&view).unwrap().unwrap()).unwrap(), borsh::to_vec(&first).unwrap());
    view.coins[0].1.block_daa_score += 1;
    view.tip = Hash64::from_u64_word(92);
    assert!(retry(&view).unwrap_err().to_string().contains("reservation changed"));
    assert_eq!(open().reservations[&action], record);
}
