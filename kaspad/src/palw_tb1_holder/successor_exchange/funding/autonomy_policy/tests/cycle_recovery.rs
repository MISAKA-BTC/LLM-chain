//! Synthetic selected views, real payer policy, pricing, ML-DSA transaction
//! signatures, immutable reservation and change-chain checks. No admission RPC.
use super::super::cycle::ResidentPacket;
use super::*;
use crate::palw_tb1_holder::successor_exchange::{
    fast_cycle::Pending,
    funding::{CandidateGuard, action_id, action_journal},
};
use kaspa_consensus_core::{
    api::ConsensusApi,
    palw_state_v2::{PalwChainStateV2, PalwStateV2Error},
    palw_tb1::fast_cycle_release::{ReconstructedCycleSeedV1, certificate_payload},
    tx::{Transaction, UtxoEntry},
};
use kaspa_pq_validator_core::palw_carrier::prepare_holder_carrier;

fn legacy_binding(
    config: &Config,
    worker: Hash64,
    packet: &Pending,
    point: TransactionOutpoint,
    entry: &UtxoEntry,
    cap: u64,
    unsigned: &Transaction,
) -> io::Result<Vec<u8>> {
    borsh::to_vec(&(
        b"MISAKA/resident-funded-packet/v1".as_slice(),
        config.params.genesis.hash,
        config.params.consensus_params_id(),
        config.params.consensus_schedule_id(),
        worker,
        packet.action,
        packet,
        point,
        entry,
        cap,
        unsigned,
    ))
}

const CAP: u64 = 1_000_000;

struct Ledger {
    tip: Hash64,
    epoch: u64,
    generation: u64,
    selected: bool,
    virtual_only: Option<TransactionOutpoint>,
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
    fn palw_producer_read_generation_v1(&self) -> Option<u64> { Some(self.generation) }
    fn get_checked_virtual_utxo_entry_v1(&self, point: TransactionOutpoint) -> io::Result<Option<UtxoEntry>> {
        Ok(self.get_virtual_utxo_entry(point))
    }
    fn get_checked_selected_utxo_entry_v1(&self, point: TransactionOutpoint) -> io::Result<Option<UtxoEntry>> {
        if self.selected && self.virtual_only != Some(point) { self.get_checked_virtual_utxo_entry_v1(point) } else { Ok(None) }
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
    let ledger = Ledger {
        tip: Hash64::from_u64_word(88),
        epoch: 0,
        generation: 1,
        selected: true,
        virtual_only: None,
        daa: 10,
        coins: vec![(point(1), entry)],
        locked: vec![],
    };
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
        p.fund_resident(
            path,
            v,
            &config,
            v.tip,
            v.epoch,
            worker,
            ResidentPacket::Cycle(row),
            CandidateGuard(None),
            None,
            &key,
            CAP,
            &|_| false,
            || {
                if ready { Ok(()) } else { Err(io::ErrorKind::WouldBlock.into()) }
            },
        )
    };
    let parent = fund(&mut open(), &view, &certificate(101, "certificate-012", 12), true).unwrap().unwrap();
    let change = TransactionOutpoint::new(parent.id(), 0);
    let output = &parent.outputs[0];
    view.coins = vec![(change, UtxoEntry::new(output.value, output.script_public_key.clone(), 11, false))];
    view.tip = h(89);
    view.daa = 12;
    // A next-Job quote from this payment must still be backed by the
    // same selected UTXO at the duty and carrier signature boundaries.
    let job = h(42);
    let quote = open()
        .quote_job_carrier(path, &view, &config, view.tip, view.epoch, job, vec![0; 20_000], &key, CAP, &|_| false)
        .unwrap()
        .unwrap();
    let verify = |v: &Ledger| quote.checked(v, job, &|_| false).map(|row| row.0);
    assert_eq!(verify(&view).unwrap(), change);
    view.selected = false;
    assert_eq!(verify(&view).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    view.selected = true;
    view.epoch += 1;
    assert_eq!(verify(&view).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    view.epoch -= 1;
    view.generation += 1;
    assert_eq!(verify(&view).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    assert!(!open().has_reservation(job));
    struct Torn<'a>(&'a Ledger, std::sync::atomic::AtomicU64, bool);
    impl ConsensusApi for Torn<'_> {
        fn palw_producer_read_generation_v1(&self) -> Option<u64> {
            Some(self.1.fetch_add(u64::from(!self.2), std::sync::atomic::Ordering::SeqCst))
        }
        fn is_consensus_in_transitional_ibd_state(&self) -> bool { false }
        fn get_checked_virtual_utxo_entry_v1(&self, point: TransactionOutpoint) -> io::Result<Option<UtxoEntry>> {
            if self.2 && point == self.0.coins[0].0 { return Err(io::ErrorKind::InvalidData.into()); }
            self.0.get_checked_virtual_utxo_entry_v1(point)
        }
    }
    struct VirtualOnly<'a>(&'a Ledger);
    impl ConsensusApi for VirtualOnly<'_> {
        fn palw_producer_read_generation_v1(&self) -> Option<u64> { Some(1) }
        fn is_consensus_in_transitional_ibd_state(&self) -> bool { false }
        fn get_checked_virtual_utxo_entry_v1(&self, point: TransactionOutpoint) -> io::Result<Option<UtxoEntry>> {
            self.0.get_checked_virtual_utxo_entry_v1(point)
        }
        fn get_checked_selected_utxo_entry_v1(&self, _: TransactionOutpoint) -> io::Result<Option<UtxoEntry>> { Ok(None) }
    }
    assert!(open().selected_payments(&VirtualOnly(&view)).unwrap().is_empty());
    assert_eq!(open().selected_payments(&Torn(&view, Default::default(), false)).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    assert_eq!(open().selected_payments(&Torn(&view, Default::default(), true)).unwrap_err().kind(), io::ErrorKind::InvalidData);
    let row = certificate(102, "certificate-4", 13);
    let action = action_id(terms.genesis, worker, &format!("resident-{}", row.action)).unwrap();
    // A known stale observation does not pin the source. A race between
    // reservation and signing must retain it across a restart.
    assert_eq!(fund(&mut open(), &view, &row, false).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    assert!(!open().has_reservation(action));
    let checked = std::cell::Cell::new(false);
    let raced = open().fund_resident(
        path, &view, &config, view.tip, view.epoch, worker, ResidentPacket::Cycle(&row),
        CandidateGuard(None), None, &key, CAP, &|_| false,
        || if checked.replace(true) { Err(io::ErrorKind::WouldBlock.into()) } else { Ok(()) },
    );
    assert_eq!(raced.unwrap_err().kind(), io::ErrorKind::WouldBlock);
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
    let recovered = open();
    assert!(recovered.spends_change(&first));
    recovered.check_change_send(path, &first, view.daa).unwrap();
    assert!(recovered.check_change_send(path, &first, terms.drain_until_daa + 1).is_err());
    let mut altered = first.clone();
    altered.inputs[0].signature_script[0] ^= 1;
    assert_eq!(altered.id(), first.id());
    assert!(recovered.check_change_send(path, &altered, view.daa).is_err());
    std::fs::write(&intent, [0u8; 64]).unwrap();
    assert!(Policy::open(path, terms.genesis, terms.fee_plan, &key.verification_key).is_err());
    std::fs::write(&intent, &bytes.0).unwrap();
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
    let stale = open().fund_resident(
        path,
        &view,
        &config,
        view.tip,
        view.epoch - 1,
        worker,
        ResidentPacket::Cycle(&row),
        CandidateGuard(None),
        None,
        &key,
        CAP,
        &|_| false,
        || panic!("stale import generation reached signing"),
    );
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
        let binding = p
            .cycle_binding(
                action,
                &config,
                worker,
                ResidentPacket::Cycle(&row),
                point,
                &coin,
                class,
                CAP,
                prepared.unsigned_transaction(),
            )
            .unwrap();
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
    let retry = |v: &Ledger| {
        open().fund_resident(
            path,
            v,
            &config,
            v.tip,
            v.epoch,
            worker,
            ResidentPacket::Cycle(&row),
            CandidateGuard(None),
            None,
            &key,
            CAP,
            &|_| false,
            || Ok(()),
        )
    };
    assert_eq!(borsh::to_vec(&retry(&view).unwrap().unwrap()).unwrap(), borsh::to_vec(&first).unwrap());
    view.coins[0].1.block_daa_score += 1;
    view.tip = Hash64::from_u64_word(92);
    assert!(retry(&view).unwrap_err().to_string().contains("reservation changed"));
    assert_eq!(open().reservations[&action], record);
}

#[test]
fn job_quote_rechecks_the_exact_available_source_and_does_not_reserve_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let (config, key, terms, mut view) = setup(path);
    let open = || Policy::open(path, terms.genesis, terms.fee_plan, &key.verification_key).unwrap().unwrap();
    let action = Hash64::from_u64_word(42);
    let mut policy = open();
    let quote = |policy: &mut Policy, ledger: &Ledger, spent: bool| {
        policy.quote_job_carrier(path, ledger, &config, ledger.tip, ledger.epoch, action, vec![0; 20_000], &key, CAP, &|_| spent)
            .unwrap()
    };
    assert!(quote(&mut policy, &view, true).is_none());
    view.locked.push(point(1));
    assert!(quote(&mut policy, &view, false).is_none());
    view.locked.clear();
    view.virtual_only = Some(point(1));
    assert!(quote(&mut policy, &view, false).is_none());
    view.coins.push((point(2), view.coins[0].1.clone()));
    let fallback = quote(&mut policy, &view, false).unwrap();
    assert_eq!(fallback.checked(&view, action, &|_| false).unwrap().0, point(2));
    view.virtual_only = None;
    let carrier = quote(&mut policy, &view, false).unwrap();
    assert_eq!(carrier.checked(&view, action, &|_| false).unwrap().0, point(1));
    assert!(carrier.checked(&view, Hash64::default(), &|_| false).is_err());
    assert!(carrier.checked(&view, action, &|_| true).is_err());
    view.virtual_only = Some(point(1));
    assert_eq!(carrier.checked(&view, action, &|_| false).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    view.virtual_only = None;
    view.generation += 1;
    assert_eq!(carrier.checked(&view, action, &|_| false).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    let carrier = quote(&mut policy, &view, false).unwrap();
    assert_eq!(carrier.checked(&view, action, &|_| false).unwrap().0, point(1));
    view.coins[0].1.amount -= 1;
    assert!(carrier.checked(&view, action, &|_| false).is_err());
    assert!(policy.reservations.is_empty() && open().reservations.is_empty());
    assert_eq!((policy.reserved_input, policy.reserved_fees, policy.signed_bytes), (0, 0, 0));
    policy.signed_bytes = terms.maximum_signed_bytes;
    assert!(quote(&mut policy, &view, false).is_none());
    policy.signed_bytes = 0;
    policy.reserved_fees = terms.maximum_total_fees_sompi;
    assert!(quote(&mut policy, &view, false).is_none());
    policy.reserved_fees = 0;
    view.daa = terms.expires_daa;
    assert!(quote(&mut policy, &view, false).is_none());
}
