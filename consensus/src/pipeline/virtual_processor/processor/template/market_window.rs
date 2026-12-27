//! The selector runs this pass before acquiring virtual_read. Every source
//! record belongs to the existing atomic acceptance batch. Losing branches
//! are excluded by SecurityParent, never by adjusting individual balances.
use super::*;
use kaspa_consensus_core::palw_state_v2::{
    PalwDeltaEntryV2,
    exec_carrier::throughput::SuffixReader,
    moe3_order::provisional::MarketCapacityV1,
    moe3_order::provisional::{MarketCheckpointV1, MarketLimitsV1, MarketWindowV1, accounting_root, is_order},
};
use std::time::Instant;

pub(super) fn unmarked_escrow_spend(
    profile: &kaspa_consensus_core::palw_tx_profile::TxProfile,
    tx: &Transaction,
    entries: &[UtxoEntry],
) -> bool {
    if let Some(lock) = profile.external_lock {
        let escrow = lock.escrow_script();
        return entries.iter().any(|entry| entry.block_daa_score >= lock.activation_daa && entry.script_public_key == escrow);
    }
    if let Some(payout) = profile.external_payout
        && !tx.payload.starts_with(kaspa_consensus_core::market_external_v2::PAY_TAG)
    {
        let escrow = payout.escrow_script();
        return entries.iter().any(|entry| entry.script_public_key == escrow);
    }
    false
}

struct Observation {
    publication: (u64, Hash64, Hash64),
    carriers: Option<SuffixReader>,
    suffix_blocks: u64,
    latest_root: Option<Hash64>,
}

struct Replay {
    start: Instant,
    exec_deadline: Option<Instant>,
    millis: u64,
    io: u64,
    ops: u64,
    ram: u64,
}

impl Replay {
    // A real-time selector has an absolute local cutoff. Starting replay
    // later must never buy a fresh round, even for an empty suffix.
    fn check_at(&self, now: Instant) -> Option<()> {
        (self.exec_deadline.is_none_or(|end| now < end)
            && now.checked_duration_since(self.start)?.as_millis() < u128::from(self.millis))
            .then_some(())
    }

    // Gate each new store read, including reads that have no transaction
    // charge. An in-flight read may finish late. Recheck before publishing.
    fn read<T>(&self, fetch: impl FnOnce() -> Option<T>) -> Option<T> {
        self.check_at(Instant::now())?;
        let value = fetch()?;
        self.check_at(Instant::now())?;
        Some(value)
    }

    fn consume(&mut self, bytes: u64, ops: u64) -> Option<()> {
        self.check_at(Instant::now())?;
        (self.io, self.ops) = (self.io.checked_sub(bytes)?, self.ops.checked_sub(ops)?);
        Some(())
    }
}

impl VirtualStateProcessor {
    /// A relay never treats a local receipt as spend authority. Read the
    /// checked publication once per batch and release all guards before
    /// doing the two ALL checks. Consensus reopens the actual parent later.
    fn admit_external_locks_v1<T: AsRef<Transaction>>(
        &self, state: &Arc<VirtualState>, txs: &[MutableTransaction<T>], results: &mut [TxResult<()>],
    ) {
        use kaspa_consensus_core::{market_external_v1::LOCK_TAG, palw_state_v2::external_lock::AcceptedLock};
        let Some(policy) = self.native_redemption_params_v33.market_lock_policy_at(state.daa_score) else { return };
        let escrow = policy.escrow_script();
        let relevant = |tx: &MutableTransaction<T>| {
            tx.tx.as_ref().payload.starts_with(LOCK_TAG)
                || tx.tx.as_ref().outputs.iter().any(|output| output.script_public_key == escrow)
                || tx.entries.iter().flatten().any(|e| e.block_daa_score >= policy.activation_daa && e.script_public_key == escrow)
        };
        if !txs.iter().zip(results.iter()).any(|(tx, r)| r.is_ok() && relevant(tx)) {
            return;
        }
        let publication = (|| {
            let heads @ (_, tip, prefix) = self.checked_lock_publication_v1(None, &mut || Ok(())).ok()?;
            if self.gc2_template_security_parent(state).ok()? != tip {
                return None;
            }
            let bound = self.headers_store.get_daa_score(prefix).ok()?;
            let selected = self.palw_historical_state_checked_v1(tip).ok()?;
            Some((heads, bound, selected))
        })();
        let refusal = || {
            kaspa_consensus_core::errors::tx::TxRuleError::LocalNativeCapacityUnavailable(
                kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<Self>(
                    "market lock relay",
                    "unprotected source, reserved script, invalid or conflicting request",
                ),
            )
        };
        let mut batch = Vec::new();
        for (tx, result) in txs.iter().zip(results.iter_mut()) {
            if result.is_err() || !relevant(tx) {
                continue;
            }
            let accepted = publication.as_ref().and_then(|(_, bound, selected)| {
                if !tx.is_verifiable() || tx.entries.iter().flatten().any(|e| e.block_daa_score >= *bound) {
                    return None;
                }
                let lock = AcceptedLock::open(policy, &tx.as_verifiable()).ok()?;
                lock.admits(selected.state(), &[], &batch).ok()?.then_some(lock)
            });
            if let Some(lock) = accepted {
                batch.push(lock);
            } else {
                *result = Err(refusal());
            }
        }
        let unchanged = publication.is_some_and(|(heads, _, selected)| {
            self.check_palw_historical_state_v1(&selected).is_ok()
                && self.checked_lock_publication_v1(Some(heads), &mut || Ok(())).is_ok()
                && self.virtual_stores.read().state.get().is_ok_and(|latest| Arc::ptr_eq(&latest, state))
        });
        if !unchanged {
            for (tx, result) in txs.iter().zip(results) {
                if result.is_ok() && relevant(tx) {
                    *result = Err(refusal());
                }
            }
        }
    }

    fn admit_external_payouts_v2<T: AsRef<Transaction>>(
        &self, state: &Arc<VirtualState>, txs: &[MutableTransaction<T>], results: &mut [TxResult<()>],
    ) {
        // Keep the reserved script closed between EXEC_TX and the Minimal
        // boundary. A missing active payout policy cannot bypass the check.
        let params = &self.native_redemption_params_v33;
        let Some(policy) = params.palw_tx_profile_at(state.daa_score).and_then(|tx| tx.external_payout) else { return };
        let relevant = |tx: &MutableTransaction<T>| Self::market_payout_candidate_v2(tx, policy);
        if !txs.iter().zip(results.iter()).any(|(tx, r)| r.is_ok() && relevant(tx)) {
            return;
        }
        let publication = (|| {
            if params.market_external_payout_policy(state.daa_score) != Some(policy) {
                return None;
            }
            let heads = self.checked_lock_publication_v1(None, &mut || Ok(())).ok()?;
            if self.gc2_template_security_parent(state).ok()? != heads.1 {
                return None;
            }
            Some((heads, self.palw_historical_state_checked_v1(heads.1).ok()?))
        })();
        let refusal = || {
            kaspa_consensus_core::errors::tx::TxRuleError::LocalNativeCapacityUnavailable(
                kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<Self>(
                    "market payout relay",
                    "unprotected input, conflict, invalid payout or unavailable history",
                ),
            )
        };
        let mut batch = Vec::new();
        for (tx, result) in txs.iter().zip(results.iter_mut()) {
            if result.is_err() || !relevant(tx) {
                continue;
            }
            let event = publication.as_ref().and_then(|(heads, selected)| {
                if !tx.is_verifiable() {
                    return None;
                }
                self.open_market_payout_v2(policy, &tx.as_verifiable(), selected.state(), heads.2, &[], &batch).ok()?
            });
            if let Some(event) = event {
                batch.push(event);
            } else {
                *result = Err(refusal());
            }
        }
        if !publication.is_some_and(|(heads, selected)| {
            self.check_palw_historical_state_v1(&selected).is_ok()
                && self.checked_lock_publication_v1(Some(heads), &mut || Ok(())).is_ok()
                && self.virtual_stores.read().state.get().is_ok_and(|latest| Arc::ptr_eq(&latest, state))
        }) {
            for (tx, result) in txs.iter().zip(results) {
                if result.is_ok() && relevant(tx) {
                    *result = Err(refusal());
                }
            }
        }
    }

    /// Capture just the external requests under the selector's original UTXO
    /// guard. Borrow transactions so their signatures and payloads stay intact.
    pub(super) fn external_template_inputs<'a>(
        &self,
        state: &VirtualState,
        txs: &'a [Transaction],
        view: &impl UtxoView,
    ) -> Vec<MutableTransaction<&'a Transaction>> {
        use kaspa_consensus_core::{market_external_v1, market_external_v2};
        let Some(policy) = self.native_redemption_params_v33.palw_tx_profile_at(state.daa_score) else { return Vec::new() };
        if policy.external_lock.is_none() && policy.external_payout.is_none() {
            return Vec::new();
        }
        let lock = policy.external_lock.map(|p| p.escrow_script());
        txs.iter()
            .filter(|tx| {
                tx.payload.starts_with(market_external_v1::LOCK_TAG)
                    || lock.as_ref().is_some_and(|script| tx.outputs.iter().any(|out| &out.script_public_key == script))
                    || policy.external_payout.is_some() && (tx.payload.starts_with(market_external_v2::LOCK_TAG)
                        || tx.payload.starts_with(market_external_v2::PAY_TAG))
            })
            .map(|tx| {
                let mut row = MutableTransaction::new(tx);
                for (entry, input) in row.entries.iter_mut().zip(&tx.inputs) {
                    *entry = view.get(&input.previous_outpoint);
                }
                row
            })
            .collect()
    }

    /// Recheck batched conflicts, escrow authority, protected ancestry and the
    /// publication stop after dropping virtual_read. Deferral is local only.
    pub(super) fn deferred_external_requests(
        &self,
        state: &Arc<VirtualState>,
        txs: &[MutableTransaction<&Transaction>],
    ) -> std::collections::HashSet<Hash64> {
        if txs.is_empty() { return Default::default(); }
        let mut results: Vec<_> = txs.iter().map(|_| Ok(())).collect();
        self.admit_external_locks_v1(state, txs, &mut results);
        self.admit_external_payouts_v2(state, txs, &mut results);
        txs.iter().zip(results).filter_map(|(tx, result)| result.is_err().then(|| tx.id())).collect()
    }

    /// Run once per authenticated batch, outside the virtual UTXO lock.
    /// Preserve the original relay order even after parallel script checks.
    pub(in crate::pipeline::virtual_processor::processor) fn admit_market_mempool_v1(
        &self,
        state: &Arc<VirtualState>,
        txs: &[MutableTransaction],
        results: &mut [TxResult<()>],
    ) {
        self.admit_external_locks_v1(state, txs, results);
        self.admit_external_payouts_v2(state, txs, results);
        if self.native_redemption_params_v33.palw_tx_profile_at(state.daa_score).is_none()
            || !txs.iter().zip(results.iter()).any(|(tx, result)| result.is_ok() && is_order(&tx.tx))
        {
            return;
        }
        let mut window = self.market_template_window_v1(state).flatten();
        let guard = self.virtual_stores.read();
        let unchanged = guard.state.get().is_ok_and(|current| Arc::ptr_eq(state, &current));
        for (tx, result) in txs.iter().zip(results) {
            if result.is_ok()
                && is_order(&tx.tx)
                && !(unchanged && window.as_mut().is_some_and(|w| {
                    w.reserve_template_order_at(&tx.tx, self.genesis.hash, state.daa_score, self.native_redemption_params_v33.palw_market_book_at(state.daa_score))
                }))
            {
                *result = Err(kaspa_consensus_core::errors::tx::TxRuleError::LocalNativeCapacityUnavailable(
                    kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<Self>(
                        "MOE3 provisional relay",
                        "order outside the active listing or selected suffix changed, unavailable or at capacity",
                    ),
                ));
            }
        }
    }

    /// None = existing profile. Some(None) defers only new market orders.
    /// A partial read, stale publication, timeout or exhausted budget cannot
    /// evict signed orders or reject an otherwise valid control block.
    pub(super) fn market_template_window_v1(&self, state: &VirtualState) -> Option<Option<MarketWindowV1>> {
        self.market_template_window_until_v1(state, None)
    }

    pub(super) fn market_template_window_until_v1(
        &self, state: &VirtualState, exec_deadline: Option<Instant>,
    ) -> Option<Option<MarketWindowV1>> {
        let profile = self.native_redemption_params_v33.palw_tx_profile_at(state.daa_score)?;
        let window = self.read_market_window_v1(state, profile.id(), profile.market, None, exec_deadline);
        if window.is_none() {
            debug!("MOE3 provisional admission deferred: market history or capacity unavailable");
        }
        Some(window)
    }

    /// The RPC brackets this pass with checked_order_publication_v1. Verify
    /// those exact heads inside the pass as well, including the empty suffix.
    pub(crate) fn selected_market_capacity_v1(
        &self, publication: (u64, Hash64, Hash64),
    ) -> std::io::Result<MarketCapacityV1> {
        use std::io::ErrorKind;
        let (generation, state) = self.lkg_virtual_state.load_versioned();
        if generation != publication.0 { return Err(ErrorKind::WouldBlock.into()); }
        let params = &self.native_redemption_params_v33;
        let profile = params.palw_tx_profile_at(state.daa_score).ok_or(ErrorKind::Unsupported)?;
        params.palw_market_book_at(state.daa_score).and_then(|p|p.listing).ok_or(ErrorKind::Unsupported)?;
        let mut sample = Observation { publication, carriers: Some(SuffixReader::default()), suffix_blocks: 0, latest_root: None };
        let window = self.read_market_window_v1(&state, profile.id(), profile.market, Some(&mut sample), None)
            .ok_or(ErrorKind::WouldBlock)?;
        let carriers = sample.carriers.and_then(|reader|reader.finish(publication.2));
        window.accepted_capacity(sample.suffix_blocks, sample.latest_root.ok_or(ErrorKind::WouldBlock)?, carriers)
            .ok_or_else(||ErrorKind::InvalidData.into())
    }

    fn read_market_window_v1(
        &self, state: &VirtualState, profile: Hash64, limits: MarketLimitsV1, mut observation: Option<&mut Observation>,
        exec_deadline: Option<Instant>,
    ) -> Option<MarketWindowV1> {
        if !limits.valid() {
            return None;
        }
        let mut replay = Replay {
            start: Instant::now(),
            exec_deadline,
            millis: limits.max_replay_millis,
            io: limits.max_io_bytes,
            ops: limits.max_replay_ops,
            ram: limits.max_ram_bytes.checked_sub(size_of::<MarketWindowV1>() as u64)?,
        };
        let gc2 = self.native_redemption_params_v33.isolated_gc2_profile_at(state.daa_score)?;
        let view = replay.read(|| self.palw_historical_view_checked_v1().ok())?;
        let generation = self.lkg_virtual_state.load_versioned().0;
        let (mut cursor, prefix, heads) = replay.read(|| self.gc2_checked_market_publication_v1(gc2).ok())?;
        if observation.as_ref().is_some_and(|s| s.publication != (generation, cursor, prefix))
            || cursor != replay.read(|| self.gc2_template_security_parent(state).ok())? {
            return None;
        }
        let checkpoint = {
            let owner = replay.read(|| self.palw_historical_state_checked_v1(prefix).ok())?;
            let header = replay.read(|| self.headers_store.get_header(prefix).ok())?;
            let utxo_root = replay.read(|| self.utxo_multisets_store.get(prefix).ok())?.finalize();
            if header.hash != prefix
                || header.utxo_commitment != utxo_root
                || kaspa_consensus_core::hashing::header::hash(&header) != prefix
            {
                return None;
            }
            let evm_root = if heads.is_some_and(|h| h.safe == prefix) {
                replay.read(|| self.evm_header_store.get(prefix).ok())?.commitment_root()
            } else {
                Hash64::default()
            };
            if evm_root != header.evm_commitment_root {
                return None;
            }
            let checkpoint = MarketCheckpointV1 {
                profile,
                block: prefix,
                state_root: owner.inner_root(),
                utxo_root,
                evm_root,
                accounting: accounting_root(owner.state())?,
            };
            replay.read(|| self.check_palw_historical_state_v1(&owner).ok())?;
            checkpoint
        };
        // Use the same GC2 ledger tip as the suffix, not the protected prefix
        // or an independently sampled DAG sink. Capture once before the virtual
        // lock and recheck the publication generation after replay.
        let selected = if self.native_redemption_params_v33.palw_market_book_at(state.daa_score).is_some_and(|p| p.listing.is_some())
        {
            let (tip, owner) = replay.read(|| self.palw_v2_reader_state(self.palw_state_params_v2.as_ref()?).ok()?)?;
            if tip != cursor || owner.last_point()?.block != cursor {
                return None;
            }
            if let Some(sample) = observation.as_deref_mut() {
                sample.latest_root = Some(owner.state_root());
            }
            Some(owner)
        } else {
            None
        };
        let mut window = MarketWindowV1::with_selected_tip(limits, checkpoint, selected)?;
        replay.consume(0, 1)?;
        // Include empty blocks in the retained suffix. Reserve one slot for this template.
        // A diagnostic may read the final legal block. No template receives
        // that extra slot and an over-limit replay never publishes partial data.
        let mut slots = limits.max_blocks.checked_sub(u64::from(observation.is_none()))?;
        while cursor != prefix {
            slots = slots.checked_sub(1)?;
            let (parent, algo) = replay.read(|| self.gc2_parent_and_algo_checked_v1(cursor).ok())?;
            if parent == cursor {
                return None;
            }
            let mut has_order = false;
            let before = replay.io;
            replay.check_at(Instant::now())?;
            self.acceptance_data_store
                .with_accepted_archive_v2(cursor, replay.io.min(replay.ram), |accepted| {
                    let extent = accepted.byte_len_v2();
                    replay.consume(extent, 1)?;
                    let available = replay.ram.checked_sub(extent)? / 2;
                    let mut complete = true;
                    accepted
                        .visit_origins_v2(|_, (source, entry)| {
                            let result = (|| {
                                replay.consume(0, 1)?;
                                let (body, bytes) = self
                                    .block_transactions_store
                                    .archive_transaction_with_limits_v2(
                                        source,
                                        entry.index_within_block,
                                        replay.io.min(available),
                                        available,
                                    )
                                    .ok()?
                                    .ok()?;
                                replay.consume(bytes, 0)?;
                                let tx = &body.transaction;
                                if tx.id() != entry.transaction_id || !tx.id_is_current() {
                                    return None;
                                }
                                has_order |= is_order(tx);
                                window.record_accepted(tx, self.genesis.hash).then_some(())
                            })();
                            complete = result.is_some();
                            !complete
                        })
                        .ok()?;
                    complete.then_some(())
                })
                .ok()??;
            if has_order && !window.retain_disk(before - replay.io) {
                return None;
            }
            replay.check_at(Instant::now())?;
            let (delta, bytes, _) = self
                .palw_state_v2_store
                .try_read()?
                .delta_of_retained_bounded_v2(cursor, replay.io.min(replay.ram / 2), replay.ram / 2)
                .ok()?;
            replay.consume(bytes, delta.entries.len() as u64)?;
            let mut points = delta.entries.iter().filter_map(|entry| match entry {
                PalwDeltaEntryV2::LastPoint { old, new } => Some((*old, *new)),
                _ => None,
            });
            let (old, new) = points.next()?;
            if delta.point.block != cursor
                || old?.block != parent
                || new != Some(delta.point)
                || points.next().is_some()
                || !window.record_delta(&delta, bytes, has_order)
            {
                return None;
            }
            if let Some(sample) = observation.as_deref_mut() {
                sample.suffix_blocks = sample.suffix_blocks.checked_add(1)?;
                if let Some(reader) = sample.carriers.as_mut() {
                    replay.consume(0, delta.entries.len() as u64)?;
                    if reader.prepend(cursor, parent, algo, &delta.entries).is_none() {
                        // Pre-activation / incomplete carrier history does not
                        // imply a zero rate. Capacity is independently observed.
                        sample.carriers = None;
                    }
                }
            }
            cursor = parent;
        }
        replay.read(|| self.check_palw_historical_view_v1(&view).ok())?;
        if self.lkg_virtual_state.load_versioned().0 != generation {
            return None;
        }
        replay.check_at(Instant::now())?;
        Some(window)
    }
}

#[cfg(test)]
mod tests {
    use super::Replay;
    use std::time::{Duration, Instant};

    fn replay(start: Instant, exec_deadline: Option<Instant>) -> Replay {
        Replay { start, exec_deadline, millis: 100, io: 32, ops: 2, ram: 64 }
    }

    #[test]
    fn late_replay_uses_the_original_cutoff_even_between_milliseconds() {
        let start = Instant::now();
        let end = start + Duration::from_micros(751);
        let budget = replay(start, Some(end));
        assert_eq!(budget.check_at(end - Duration::from_micros(1)), Some(()));
        assert_eq!(budget.check_at(end), None);
        assert_eq!(budget.check_at(end + Duration::from_micros(1)), None);
        assert_eq!(replay(start, None).check_at(end), Some(()));
    }

    #[test]
    fn replay_duration_still_binds_ordinary_and_realtime_reads() {
        let start = Instant::now();
        let cut = start + Duration::from_millis(100);
        for deadline in [None, Some(cut + Duration::from_secs(1))] {
            let budget = replay(start, deadline);
            assert_eq!(budget.check_at(cut - Duration::from_micros(1)), Some(()));
            assert_eq!(budget.check_at(cut), None);
        }
    }

    #[test]
    fn a_body_must_fit_both_remaining_budgets_before_it_can_be_charged() {
        let mut budget = replay(Instant::now(), None);
        budget.millis = u64::MAX;
        assert_eq!(budget.consume(12, 1), Some(()));
        assert_eq!(budget.consume(20, 2), None);
        assert_eq!(budget.consume(21, 1), None);
        assert_eq!((budget.io, budget.ops), (20, 1));
        assert_eq!(budget.consume(20, 1), Some(()));
        assert_eq!((budget.io, budget.ops), (0, 0));
        assert_eq!(budget.consume(0, 1), None);
    }

    #[test]
    fn expired_replay_never_opens_a_new_archive_or_charges_a_body() {
        let start = Instant::now();
        let mut budget = replay(start, Some(start));
        assert_eq!(budget.read::<()>(|| panic!("archive accessed after cutoff")), None);
        assert_eq!(budget.consume(32, 1), None);
        assert_eq!((budget.io, budget.ops), (32, 2));
    }
}
