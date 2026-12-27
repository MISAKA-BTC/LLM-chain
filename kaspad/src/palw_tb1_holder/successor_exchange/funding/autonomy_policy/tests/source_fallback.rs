//! A temporarily missing selected coin may block a reservation, not an
//! unrelated fresh Job using another explicitly funded source.
use super::*;
use kaspa_consensus_core::{api::ConsensusApi, palw_state_v2::PalwStateV2Error, tx::UtxoEntry};
use std::sync::atomic::{AtomicU64, Ordering};

const FIRST: u64 = 5101;
const SECOND: u64 = 5102;
const THIRD: u64 = 5103;

struct Coins {
    generation: AtomicU64,
    advance: bool,
    selected_error: io::ErrorKind,
    coin: UtxoEntry,
}

impl Coins {
    fn new(payer: Hash64) -> Self {
        Self {
            generation: AtomicU64::new(1),
            advance: false,
            selected_error: io::ErrorKind::WouldBlock,
            coin: UtxoEntry::new(
                10_000_000, kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&payer.as_bytes()), 1, false,
            ),
        }
    }
}

impl ConsensusApi for Coins {
    fn get_sink(&self) -> Hash64 {
        Hash64::from_u64_word(81)
    }

    fn get_virtual_daa_score(&self) -> u64 {
        10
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
        Ok((Default::default(), true))
    }

    fn palw_producer_read_generation_v1(&self) -> Option<u64> {
        Some(self.generation.load(Ordering::SeqCst))
    }

    fn get_checked_virtual_utxo_entry_v1(&self, input: TransactionOutpoint) -> io::Result<Option<UtxoEntry>> {
        if input == point(5108) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if input == point(5109) {
            self.generation.fetch_add(1, Ordering::SeqCst);
            return Ok(None);
        }
        if input == point(5104) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok((input != point(5105)).then(|| self.coin.clone()))
    }

    fn get_checked_selected_utxo_entry_v1(&self, input: TransactionOutpoint) -> io::Result<Option<UtxoEntry>> {
        if input == point(FIRST) {
            if self.advance {
                self.generation.fetch_add(1, Ordering::SeqCst);
            }
            return Err(self.selected_error.into());
        }
        self.get_checked_virtual_utxo_entry_v1(input)
    }

    fn palw_locked_bond_outpoints_checked_v3(&self) -> Result<Vec<TransactionOutpoint>, PalwStateV2Error> {
        Ok(Vec::new())
    }
}

#[test]
fn selected_job_can_skip_a_pending_source_but_not_a_reserved_or_group_input() {
    let root = tempfile::tempdir().unwrap();
    let (config, key, mut terms) = fixture();
    terms.authorized_sources = vec![point(FIRST), point(SECOND), point(THIRD)];
    terms.maximum_fee_per_action_sompi = 1_000_000;
    terms.maximum_total_fees_sompi = 3_000_000;
    terms.maximum_reserved_input_sompi = 30_000_000;
    terms.maximum_signed_bytes = 100_000;
    terms.maximum_retry_bytes = 500_000;
    save(root.path(), &key, &terms);
    let open = || Policy::open(root.path(), terms.genesis, terms.fee_plan, &key.verification_key).unwrap().unwrap();
    let mut coins = Coins::new(terms.payer);
    let mut policy = open();
    let pending = HashSet::from([point(SECOND)]);
    let choose = |policy: &mut Policy, coins: &Coins, action, busy| {
        let mut cost = PacketCost::selected_job(b"FOW1FN01", 1_000_000);
        if busy {
            cost.pending_sources = Some(&pending);
            cost.pending_input = coins.coin.amount;
        }
        policy.select_ordinary(root.path(), coins, &config, coins.get_sink(), 0, action, cost, &|_| false)
            .map(|choice| choice.map(|row| row.0))
    };
    let action = record(1).action;
    coins.advance = true;
    assert_eq!(choose(&mut policy, &coins, action, false).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    coins.advance = false;
    coins.selected_error = io::ErrorKind::InvalidData;
    assert_eq!(choose(&mut policy, &coins, action, false).unwrap_err().kind(), io::ErrorKind::InvalidData);
    coins.selected_error = io::ErrorKind::WouldBlock;
    assert_eq!(choose(&mut policy, &coins, action, false).unwrap(), Some(point(SECOND)));
    assert_eq!(choose(&mut policy, &coins, action, true).unwrap(), Some(point(THIRD)));
    assert!(policy.reservations.is_empty());

    let mut pinned = record(1);
    pinned.sources = vec![point(FIRST)];
    pinned.input_sompi = coins.coin.amount;
    pinned.selected_tip = coins.get_sink();
    pinned.import_epoch = 0;
    policy.reserve(root.path(), &config, pinned).unwrap();
    drop(policy);
    let mut resumed = open();
    assert_eq!(choose(&mut resumed, &coins, action, false).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    assert_eq!(choose(&mut resumed, &coins, record(4).action, false).unwrap(), Some(point(SECOND)));
    assert_eq!(resumed.reservations.len(), 1);
    assert_eq!(resumed.reserved_input, coins.coin.amount);
}

#[test]
fn second_income_read_yields_only_with_an_unbound_stable_view() {
    let coins = Coins::new(Hash64::from_u64_word(5110));
    let fresh = source_view::SourceView::open(&coins, coins.get_sink(), 0, true, true).unwrap();
    let retry = source_view::SourceView::open(&coins, coins.get_sink(), 0, false, true).unwrap();
    let mut yielded = Vec::new();
    let never = || -> io::Result<()> { panic!("live, bound, stale and corrupt sources must keep their exact records") };
    for unavailable in [point(5104), point(5105)] {
        assert!(fresh.income_entry(unavailable, || {
            yielded.push(unavailable);
            Ok(())
        }).unwrap().is_none());
        assert_eq!(retry.income_entry(unavailable, never).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    }
    assert_eq!(yielded, [point(5104), point(5105)]);
    assert_eq!(fresh.income_entry(point(FIRST), never).unwrap(), Some(coins.coin.clone()));
    assert_eq!(fresh.income_entry(point(5108), never).unwrap_err().kind(), io::ErrorKind::InvalidData);
    assert_eq!(fresh.income_entry(point(5109), never).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    assert_eq!(fresh.income_entry(point(FIRST), never).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    assert_eq!(fresh.income_entry(point(5104), never).unwrap_err().kind(), io::ErrorKind::WouldBlock);
}

#[test]
fn saving_an_income_miss_cannot_hide_errors_or_mix_funding_views() {
    let coins = Coins::new(Hash64::from_u64_word(5112));
    let view = source_view::SourceView::open(&coins, coins.get_sink(), 0, true, true).unwrap();
    for kind in [io::ErrorKind::WouldBlock, io::ErrorKind::InvalidData] {
        let result = view.income_entry(point(5105), || Err(kind.into()));
        assert_eq!(result.unwrap_err().kind(), kind);
    }
    let changed = view.income_entry(point(5104), || {
        coins.generation.fetch_add(1, Ordering::SeqCst);
        Ok(())
    });
    assert_eq!(changed.unwrap_err().kind(), io::ErrorKind::WouldBlock);
}

#[test]
fn pending_job_input_yields_only_the_candidate_under_a_stable_publication() {
    let mut coins = Coins::new(Hash64::from_u64_word(5111));
    let probe = |coins: &Coins, points| probe_job_inputs(coins, coins.get_sink(), 0, points);
    let ready = [SECOND, THIRD, 5106, 5107].map(point);
    for index in 0..4 {
        let mut blocked = ready;
        for pending in [FIRST, 5104] {
            blocked[index] = point(pending);
            assert!(!probe(&coins, blocked).unwrap());
            assert!(probe(&coins, ready).unwrap());
            // Signing still observes the original transient error.
            let error = super::super::super::job_preflight::selected_inputs(&coins, blocked).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        }
    }
    let pending = [FIRST, SECOND, THIRD, 5106].map(point);
    coins.advance = true;
    assert_eq!(probe(&coins, pending).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    coins.advance = false;
    coins.selected_error = io::ErrorKind::InvalidData;
    assert_eq!(probe(&coins, pending).unwrap_err().kind(), io::ErrorKind::InvalidData);
}

#[test]
fn restored_debit_holds_only_overlapping_unsigned_job_inputs() {
    let root = tempfile::tempdir().unwrap();
    let (config, key, terms) = fixture();
    save(root.path(), &key, &terms);
    let open = || Policy::open(root.path(), terms.genesis, terms.fee_plan, &key.verification_key).unwrap().unwrap();
    let mut policy = open();
    let independent = [2, 3, 4, 5].map(point);
    let mut shared = independent;
    shared[0] = point(1);
    assert!(policy.job_inputs_unreserved(shared));
    policy.reserve(root.path(), &config, record(1)).unwrap();
    drop(policy);
    let mut resumed = open();
    for index in 0..4 {
        let mut inputs = independent;
        inputs[index] = point(1);
        assert!(!resumed.job_inputs_unreserved(inputs));
        assert!(resumed.job_inputs_unreserved(independent));
    }
    // Reopening the original carrier remains idempotent.
    resumed.reserve(root.path(), &config, record(1)).unwrap();
    assert_eq!(resumed.reservations.len(), 1);
    assert_eq!(resumed.reserved_input, record(1).input_sompi);
    assert_eq!(resumed.reserved_fees, record(1).fee_sompi);
}
