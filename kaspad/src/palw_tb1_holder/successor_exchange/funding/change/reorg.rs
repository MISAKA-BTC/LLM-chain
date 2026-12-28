use super::super::tests::{fixture, save};
use super::*;
use crate::palw_tb1_holder::successor_exchange::funding::action_journal;
use kaspa_consensus_core::palw_state_v2::{PalwChainStateV2, PalwStateV2Error};

use std::sync::atomic::{AtomicU64, Ordering};

struct Branch {
    outputs: Vec<(TransactionOutpoint, UtxoEntry)>,
    unavailable_parent: Option<TransactionOutpoint>,
    first_selected: bool,
    move_at: Option<TransactionOutpoint>,
    generation: AtomicU64,
    state_reads: AtomicU64,
}

impl ConsensusApi for Branch {
    fn get_sink(&self) -> Hash64 {
        Hash64::from_u64_word(88)
    }
    fn get_virtual_daa_score(&self) -> u64 {
        12
    }
    fn is_consensus_in_transitional_ibd_state(&self) -> bool {
        false
    }
    fn palw_producer_read_generation_v1(&self) -> Option<u64> {
        Some(self.generation.load(Ordering::SeqCst))
    }
    fn pruning_import_status(
        &self,
    ) -> Result<
        (kaspa_consensus_core::pruning::PruningImportSessionStateV1, bool),
        kaspa_consensus_core::errors::pruning::PruningImportError,
    > {
        Ok((Default::default(), true))
    }
    fn get_checked_virtual_utxo_entry_v1(&self, point: TransactionOutpoint) -> io::Result<Option<UtxoEntry>> {
        if Some(point) == self.unavailable_parent {
            return Err(io::ErrorKind::Other.into());
        }
        Ok(self.outputs.iter().find_map(|(p, e)| (*p == point).then(|| e.clone())))
    }
    fn get_checked_selected_utxo_entry_v1(&self, point: TransactionOutpoint) -> io::Result<Option<UtxoEntry>> {
        if Some(point) == self.move_at {
            self.generation.fetch_add(1, Ordering::SeqCst);
        }
        if !self.first_selected && point == self.outputs[0].0 {
            return Ok(None);
        }
        self.get_checked_virtual_utxo_entry_v1(point)
    }
    fn palw_locked_bond_outpoints_checked_v3(&self) -> Result<Vec<TransactionOutpoint>, PalwStateV2Error> {
        Ok(Vec::new())
    }
    fn palw_tb1_read_schedule_state(
        &self,
        tip: Hash64,
        block: Hash64,
        read: &mut dyn FnMut(&PalwChainStateV2) -> io::Result<()>,
    ) -> io::Result<()> {
        assert_eq!((tip, block), (self.get_sink(), self.get_sink()));
        self.state_reads.fetch_add(1, Ordering::SeqCst);
        read(&PalwChainStateV2::genesis())
    }
}

fn restored_pair(root: &Path) -> (Config, Policy, Branch) {
    let (config, key, mut terms) = fixture();
    terms.authorized_sources.truncate(2);
    terms.maximum_fee_per_action_sompi = 1_000_000;
    terms.maximum_total_fees_sompi = 3_000_000;
    terms.maximum_reserved_input_sompi = 30_000_000;
    terms.maximum_signed_bytes = 100_000;
    terms.maximum_retry_bytes = 500_000;
    terms.confirmed_change =
        Some(ConfirmedChangeAuthorityV1 { maximum_depth: 2, maximum_outputs: 2, maximum_total_sompi: 20_000_000 });
    save(root, &key, &terms);
    let open = || Policy::open(root, terms.genesis, terms.fee_plan, &key.verification_key).unwrap().unwrap();
    let mut initial = open();
    let script = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&terms.payer.as_bytes());
    for (i, &input) in terms.authorized_sources.iter().enumerate() {
        let entry = UtxoEntry::new(10_000_000, script.clone(), 1, false);
        let prepared = kaspa_pq_validator_core::palw_carrier::prepare_holder_carrier(
            &config,
            &key.verification_key,
            input,
            &entry,
            b"change-fixture".to_vec(),
            1_000_000,
        )
        .unwrap();
        let action = Hash64::from_u64_word(77 + i as u64);
        let binding = [i as u8];
        let row = reservation(
            action,
            &binding,
            &[(input, entry)],
            SourceClass::SpendableNative,
            &prepared,
            Hash64::from_u64_word(88),
            0,
            10,
        )
        .unwrap();
        initial.reserve(root, &config, row).unwrap();
        let tx = action_journal::sign_once(root, action, &binding, &format!("change-{i}.borsh"), false, &prepared, &key, || Ok(()))
            .unwrap();
        initial.note_signed_change(root, action, &tx).unwrap();
    }
    drop(initial);
    let policy = open();
    let outputs: Vec<_> = policy
        .change
        .candidates
        .values()
        .map(|candidate| (candidate.point, UtxoEntry::new(candidate.amount, script.clone(), 11, false)))
        .collect();
    let branch = Branch {
        unavailable_parent: None,
        outputs,
        first_selected: true,
        move_at: None,
        generation: AtomicU64::new(1),
        state_reads: AtomicU64::new(0),
    };
    (config, policy, branch)
}

#[test]
fn restored_virtual_only_change_does_not_require_its_parent_or_block_an_independent_payment() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (config, mut policy, mut branch) = restored_pair(root);
    let first = branch.outputs[0].0;
    let second = branch.outputs[1].0;
    branch.unavailable_parent = Some(policy.source_root(first).unwrap());
    branch.first_selected = false;
    let choose = |policy: &mut Policy, view: &Branch| {
        policy
            .select_ordinary(
                root,
                view,
                &config,
                view.get_sink(),
                0,
                Hash64::from_u64_word(79),
                PacketCost::single(b"FOW1FN01", 1_000_000),
                &|_| false,
            )
            .map(|result| result.map(|row| row.0))
    };
    assert_eq!(choose(&mut policy, &branch).unwrap(), Some(second));
    assert_eq!(policy.reservations.len(), 2);
    // Once selected, the first payment must undergo the full parent check.
    branch.first_selected = true;
    assert_eq!(choose(&mut policy, &branch).unwrap_err().kind(), io::ErrorKind::Other);
    // Immutable journal corruption is fatal even for virtual-only change.
    branch.first_selected = false;
    policy.change.candidates.get_mut(&(first.transaction_id, first.index)).unwrap().depth += 1;
    assert_eq!(choose(&mut policy, &branch).unwrap_err().kind(), io::ErrorKind::InvalidData);
}

#[test]
fn receipt_inventory_requires_an_exact_prefix_even_for_sparse_large_limits() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let slots = |limit| receipt_slots(root, "autonomous-change-A-", limit);
    std::fs::write(root.join("autonomous-change-observed-A"), b"history").unwrap();
    std::fs::write(root.join("autonomous-change-B-9"), b"unrelated").unwrap();
    assert_eq!(slots(131072).unwrap(), 0);
    std::fs::write(root.join("autonomous-change-A-1"), b"one").unwrap();
    assert_eq!(slots(131072).unwrap_err().kind(), io::ErrorKind::InvalidData);
    std::fs::write(root.join("autonomous-change-A-0"), b"zero").unwrap();
    assert_eq!(slots(131072).unwrap(), 2);
    assert_eq!(slots(2).unwrap(), 2);
    assert_eq!(slots(1).unwrap_err().kind(), io::ErrorKind::InvalidData);
    std::fs::write(root.join("autonomous-change-A-01"), b"alias").unwrap();
    assert_eq!(slots(131072).unwrap_err().kind(), io::ErrorKind::InvalidData);
}

#[test]
fn a_batch_shares_one_root_but_rechecks_each_change_and_stops_on_publication_change() {
    let dir = tempfile::tempdir().unwrap();
    let (config, policy, mut branch) = restored_pair(dir.path());
    let check = |view: &Branch| policy.authorize_change_sources(dir.path(), view, &config, view.get_sink(), 0, &view.outputs);
    check(&branch).unwrap();
    assert_eq!(branch.state_reads.load(Ordering::SeqCst), 1);
    let second = branch.outputs[1].0;
    branch.unavailable_parent = Some(policy.source_root(second).unwrap());
    // The first observation and shared state root cannot replace the
    // second input's own unspent and ancestry checks on another call.
    assert_eq!(check(&branch).unwrap_err().kind(), io::ErrorKind::Other);
    assert_eq!(branch.state_reads.load(Ordering::SeqCst), 2);
    branch.move_at = Some(second);
    assert_eq!(check(&branch).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    assert_eq!(branch.state_reads.load(Ordering::SeqCst), 3);
    branch.move_at = None;
    branch.unavailable_parent = None;
    check(&branch).unwrap();
    assert_eq!(branch.state_reads.load(Ordering::SeqCst), 4);
    assert_eq!(policy.reservations.len(), 2);
}

#[test]
fn change_reuse_rejects_a_damaged_or_swapped_first_observation_without_rewriting_it() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (config, policy, branch) = restored_pair(root);
    let check = || policy.authorize_change_sources(root, &branch, &config, branch.get_sink(), 0, &branch.outputs);
    check().unwrap();
    let path = |index: usize| {
        let point = branch.outputs[index].0;
        let id = digest(&borsh::to_vec(&(b"MISAKA/change-observation/v1".as_slice(), policy.id, point)).unwrap());
        root.join(format!("autonomous-change-observed-{id}"))
    };
    let first = std::fs::read(path(0)).unwrap();
    for bad in [vec![1], std::fs::read(path(1)).unwrap()] {
        std::fs::write(path(0), &bad).unwrap();
        assert_eq!(check().unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert_eq!(std::fs::read(path(0)).unwrap(), bad);
    }
    std::fs::write(path(0), &first).unwrap();
    check().unwrap();
    assert_eq!(std::fs::read(path(0)).unwrap(), first);
}

#[test]
fn restart_cannot_reconstitute_change_from_a_lone_intent() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (_, mut policy, _) = restored_pair(root);
    let action = policy.change.candidates.first_key_value().unwrap().1.parent_action;
    let signed = root.join(format!("funded-action-{action}.signed"));
    assert!(root.join(format!("funded-action-{action}.intent")).exists());
    std::fs::remove_file(&signed).unwrap();
    assert!(policy.validate_changes(root).unwrap_err().to_string().contains("SigningStateUncertain"));
    // Simulate the same failure before the change receipt was durable.
    policy.change.candidates.retain(|_, c| c.parent_action != action);
    assert!(policy.reconcile_changes(root).unwrap_err().to_string().contains("SigningStateUncertain"));
    assert!(!signed.exists());
}

#[test]
fn missing_debit_and_seal_cannot_turn_signed_change_into_a_fresh_input() {
    use kaspa_consensus_core::{subnets::SUBNETWORK_ID_PALW_LIFECYCLE, tx::TransactionInput};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (_, policy, branch) = restored_pair(root);
    let action = Hash64::from_u64_word(900);
    let path = root.join(format!("funded-action-{action}.signed"));
    let install = |point| {
        let input = TransactionInput::new(point, vec![1], 0, 1);
        let carrier = Transaction::new(0, vec![input], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, vec![2]);
        let wire = borsh::to_vec(&carrier).unwrap();
        let signed = [blake2b_simd::blake2b(&wire).as_bytes(), wire.as_slice()].concat();
        std::fs::write(&path, signed).unwrap();
    };
    std::fs::write(root.join(format!("funded-action-{action}.intent")), [7; 64]).unwrap();
    install(TransactionOutpoint::new(Hash64::from_u64_word(901), 0));
    policy.validate_changes(root).unwrap();
    install(branch.outputs[0].0);
    let before = std::fs::read(&path).unwrap();
    assert!(policy.validate_changes(root).unwrap_err().to_string().contains("SigningStateUncertain"));
    assert_eq!(std::fs::read(path).unwrap(), before);
    assert!(!policy.has_reservation(action));
}
