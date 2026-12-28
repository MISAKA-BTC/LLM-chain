//! The selector runs this pass before acquiring virtual_read. Every source
//! record belongs to the existing atomic acceptance batch. Losing branches
//! are excluded by SecurityParent, never by adjusting individual balances.
use super::*;
use kaspa_consensus_core::palw_state_v2::{
    PalwBlockContextV2, PalwDeltaEntryV2,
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

// Walk from the captured latest point towards the protected checkpoint.
// Equal heights are not branch identities. A broken envelope cannot free
// provisional capacity, including on an otherwise empty block.
fn previous_market_point(
    expected: PalwBlockContextV2, point: PalwBlockContextV2, parent: PalwBlockContextV2,
) -> Option<PalwBlockContextV2> {
    (expected == point && point.block != parent.block && point.blue_score > parent.blue_score
        && point.daa_score >= parent.daa_score).then_some(parent)
}

struct Observation {
    publication: (u64, Hash64, Hash64),
    carriers: Option<SuffixReader>,
    suffix_blocks: u64,
    latest_root: Option<Hash64>,
}

struct Replay<'a> {
    current: &'a dyn Fn() -> bool,
    start: Instant,
    exec_deadline: Option<Instant>,
    millis: u64,
    io: u64,
    ops: u64,
    ram: u64,
}

impl Replay<'_> {
    // A real-time selector has an absolute local cutoff. Starting replay
    // later must never buy a fresh round, even for an empty suffix.
    fn check_at(&self, now: Instant) -> Option<()> {
        (self.exec_deadline.is_none_or(|end| now < end)
            && now.checked_duration_since(self.start)?.as_millis() < u128::from(self.millis)
            && (self.current)())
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

    // T13 charges the forward and reverse journal walks independently and
    // reserves the book's full accepted processing envelope. A compressed
    // history or a cache hit must not discount probes or signature checks.
    fn consume_delta(&mut self, bytes: u64, rows: u64, t13_ops: Option<u64>) -> Option<()> {
        let ops = match t13_ops {
            Some(book) => rows.checked_mul(2)?.checked_add(book)?,
            None => rows,
        };
        self.consume(bytes, ops)
    }

    fn consume(&mut self, bytes: u64, ops: u64) -> Option<()> {
        self.check_at(Instant::now())?;
        (self.io, self.ops) = (self.io.checked_sub(bytes)?, self.ops.checked_sub(ops)?);
        Some(())
    }
}

// One absolute cutoff for input capture and both external checks. A
// declined request is local to its row. Expiry invalidates the whole
// provisional batch, even if the last operation completed successfully.
#[derive(Clone, Copy)]
struct ExternalCut(Option<Instant>);

impl ExternalCut {
    fn live(self) -> bool {
        self.0.is_none_or(|end| Instant::now() < end)
    }

    fn check(self) -> std::io::Result<()> {
        if self.live() { Ok(()) } else { Err(std::io::ErrorKind::TimedOut.into()) }
    }

    fn check_publication(self, expected: u64, generation: impl FnOnce() -> u64) -> std::io::Result<()> {
        self.check()?;
        if generation() != expected {
            return Err(std::io::ErrorKind::WouldBlock.into());
        }
        Ok(())
    }
}

fn capture_external<'a>(
    txs: &'a [Transaction],
    view: &impl UtxoView,
    relevant: impl Fn(&Transaction) -> bool,
    live: impl Fn() -> bool,
) -> Option<Vec<MutableTransaction<&'a Transaction>>> {
    let mut inputs = Vec::new();
    for tx in txs {
        live().then_some(())?;
        if !relevant(tx) {
            continue;
        }
        let mut row = MutableTransaction::new(tx);
        for (entry, input) in row.entries.iter_mut().zip(&tx.inputs) {
            live().then_some(())?;
            *entry = view.get(&input.previous_outpoint);
        }
        inputs.push(row);
    }
    live().then_some(inputs)
}

// Never walk the archive for a row the selected state already excludes.
// A payout consumes its reserved source and does not need a free lock slot.
// Passing these negative checks still requires the complete original opening.
fn with_payout_history<T>(
    tx: &Transaction,
    reserved: impl Fn(&kaspa_consensus_core::tx::TransactionOutpoint) -> std::io::Result<bool>,
    lock_available: impl FnOnce() -> std::io::Result<bool>,
    open: impl FnOnce() -> std::io::Result<Option<T>>,
) -> std::io::Result<Option<T>> {
    use kaspa_consensus_core::market_external_v2::{LOCK_TAG, PAY_TAG};
    let [source, fee] = tx.inputs.as_slice() else { return Ok(None) };
    if reserved(&fee.previous_outpoint)? {
        return Ok(None);
    }
    if !tx.payload.starts_with(PAY_TAG)
        && (!tx.payload.starts_with(LOCK_TAG) || reserved(&source.previous_outpoint)? || !lock_available()?)
    {
        return Ok(None);
    }
    open()
}

impl VirtualStateProcessor {
    /// A relay never treats a local receipt as spend authority. Read the
    /// checked publication once per batch and release all guards before
    /// doing the two ALL checks. Consensus reopens the actual parent later.
    fn admit_external_locks_v1<T: AsRef<Transaction>>(
        &self, state: &Arc<VirtualState>, txs: &[MutableTransaction<T>], results: &mut [TxResult<()>], cut: ExternalCut,
    ) {
        use kaspa_consensus_core::{market_external_v1::LOCK_TAG, palw_state_v2::external_lock::AcceptedLock};
        let Some(policy) = self.native_redemption_params_v33.market_lock_policy_at(state.daa_score) else { return };
        let escrow = policy.escrow_script();
        let relevant = |tx: &MutableTransaction<T>| {
            tx.tx.as_ref().payload.starts_with(LOCK_TAG)
                || tx.tx.as_ref().outputs.iter().any(|output| output.script_public_key == escrow)
                || tx.entries.iter().flatten().any(|e| e.block_daa_score >= policy.activation_daa && e.script_public_key == escrow)
        };
        if !txs.iter().zip(results.iter()).take_while(|_| cut.live()).any(|(tx, r)| r.is_ok() && relevant(tx)) {
            return;
        }
        let publication = (|| {
            cut.check().ok()?;
            let heads @ (_, tip, prefix) = self.checked_lock_publication_v1(None, &mut || cut.check()).ok()?;
            if !cut.live() || self.gc2_template_security_parent(state).ok()? != tip {
                return None;
            }
            cut.check().ok()?;
            let bound = self.headers_store.get_daa_score(prefix).ok()?;
            cut.check().ok()?;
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
            if !cut.live() { return; }
            if result.is_err() || !relevant(tx) {
                continue;
            }
            let accepted = publication.as_ref().and_then(|(heads, bound, selected)| {
                if !tx.is_verifiable() || tx.entries.iter().flatten().any(|e| e.block_daa_score >= *bound) {
                    return None;
                }
                let current = || cut.check_publication(heads.0, || self.lkg_virtual_state.load_versioned().0);
                current().ok()?;
                let lock = AcceptedLock::open(policy, &tx.as_verifiable()).ok()?;
                current().ok()?;
                lock.admits(selected.state(), &[], &batch).ok()?.then_some(lock)
            });
            if let Some(lock) = accepted {
                batch.push(lock);
            } else {
                *result = Err(refusal());
            }
        }
        let unchanged = publication.is_some_and(|(heads, _, selected)| {
            cut.check_publication(heads.0, || self.lkg_virtual_state.load_versioned().0).is_ok()
                && cut.live() && self.check_palw_historical_state_v1(&selected).is_ok()
                && cut.live() && self.checked_lock_publication_v1(Some(heads), &mut || cut.check()).is_ok()
                && cut.live() && self.virtual_stores.read().state.get().is_ok_and(|latest| Arc::ptr_eq(&latest, state))
        });
        if !unchanged {
            for (tx, result) in txs.iter().zip(results) {
                if !cut.live() { return; }
                if result.is_ok() && relevant(tx) {
                    *result = Err(refusal());
                }
            }
        }
    }

    fn admit_external_payouts_v2<T: AsRef<Transaction>>(
        &self, state: &Arc<VirtualState>, txs: &[MutableTransaction<T>], results: &mut [TxResult<()>], cut: ExternalCut,
    ) {
        // Keep the reserved script closed between EXEC_TX and the Minimal
        // boundary. A missing active payout policy cannot bypass the check.
        let params = &self.native_redemption_params_v33;
        let Some(policy) = params.palw_tx_profile_at(state.daa_score).and_then(|tx| tx.external_payout) else { return };
        let relevant = |tx: &MutableTransaction<T>| Self::market_payout_candidate_v2(tx, policy);
        if !txs.iter().zip(results.iter()).take_while(|_| cut.live()).any(|(tx, r)| r.is_ok() && relevant(tx)) {
            return;
        }
        let publication = (|| {
            cut.check().ok()?;
            if params.market_external_payout_policy(state.daa_score) != Some(policy) {
                return None;
            }
            let heads = self.checked_lock_publication_v1(None, &mut || cut.check()).ok()?;
            if !cut.live() || self.gc2_template_security_parent(state).ok()? != heads.1 {
                return None;
            }
            cut.check().ok()?;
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
            if !cut.live() { return; }
            if result.is_err() || !relevant(tx) {
                continue;
            }
            let event = publication.as_ref().and_then(|(heads, selected)| {
                if !tx.is_verifiable() {
                    return None;
                }
                let current = || cut.check_publication(heads.0, || self.lkg_virtual_state.load_versioned().0);
                current().ok()?;
                let latest = selected.state();
                let verified_inputs = tx.as_verifiable();
                with_payout_history(
                    tx.tx.as_ref(),
                    |point| latest.external_payout_reserved(point),
                    || latest.external_payout_available(&policy, &policy.inspect(&verified_inputs)?),
                    || self.open_market_payout_checked_v2(policy, &verified_inputs, latest, heads.2, &[], &batch, current),
                ).ok()?
            });
            if let Some(event) = event {
                batch.push(event);
            } else {
                *result = Err(refusal());
            }
        }
        if !publication.is_some_and(|(heads, selected)| {
            cut.check_publication(heads.0, || self.lkg_virtual_state.load_versioned().0).is_ok()
                && cut.live() && self.check_palw_historical_state_v1(&selected).is_ok()
                && cut.live() && self.checked_lock_publication_v1(Some(heads), &mut || cut.check()).is_ok()
                && cut.live() && self.virtual_stores.read().state.get().is_ok_and(|latest| Arc::ptr_eq(&latest, state))
        }) {
            for (tx, result) in txs.iter().zip(results) {
                if !cut.live() { return; }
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
        exec_deadline: Option<Instant>,
    ) -> Option<Vec<MutableTransaction<&'a Transaction>>> {
        use kaspa_consensus_core::{market_external_v1, market_external_v2};
        let cut = ExternalCut(exec_deadline);
        cut.live().then_some(())?;
        let Some(policy) = self.native_redemption_params_v33.palw_tx_profile_at(state.daa_score) else { return Some(Vec::new()) };
        if policy.external_lock.is_none() && policy.external_payout.is_none() {
            return Some(Vec::new());
        }
        let lock = policy.external_lock.map(|p| p.escrow_script());
        capture_external(txs, view, |tx| {
            tx.payload.starts_with(market_external_v1::LOCK_TAG)
                || lock.as_ref().is_some_and(|script| tx.outputs.iter().any(|out| &out.script_public_key == script))
                || policy.external_payout.is_some() && (tx.payload.starts_with(market_external_v2::LOCK_TAG)
                    || tx.payload.starts_with(market_external_v2::PAY_TAG))
        }, || cut.live())
    }

    /// Only expiry returns None. Invalid or waiting requests remain in
    /// the per-row deferral set, without invalidating independent orders.
    pub(super) fn deferred_external_requests(
        &self,
        state: &Arc<VirtualState>,
        txs: &[MutableTransaction<&Transaction>],
        exec_deadline: Option<Instant>,
    ) -> Option<std::collections::HashSet<Hash64>> {
        let cut = ExternalCut(exec_deadline);
        cut.live().then_some(())?;
        if txs.is_empty() { return Some(Default::default()); }
        let mut results: Vec<_> = txs.iter().map(|_| Ok(())).collect();
        self.admit_external_locks_v1(state, txs, &mut results, cut);
        cut.live().then_some(())?;
        self.admit_external_payouts_v2(state, txs, &mut results, cut);
        cut.live().then_some(())?;
        let deferred = txs.iter().zip(results).filter_map(|(tx, result)| result.is_err().then(|| tx.id())).collect();
        cut.live().then_some(deferred)
    }

    /// Run once per authenticated batch, outside the virtual UTXO lock.
    /// Preserve the original relay order even after parallel script checks.
    pub(in crate::pipeline::virtual_processor::processor) fn admit_market_mempool_v1(
        &self,
        state: &Arc<VirtualState>,
        txs: &[MutableTransaction],
        results: &mut [TxResult<()>],
    ) {
        self.admit_external_locks_v1(state, txs, results, ExternalCut(None));
        self.admit_external_payouts_v2(state, txs, results, ExternalCut(None));
        if !txs.iter().zip(results.iter()).any(|(tx, result)| result.is_ok() && is_order(&tx.tx)) {
            return;
        }
        let generation = self.lkg_virtual_state.load_versioned().0;
        let Some(mut window) = self.market_template_window_v1(state) else { return };
        let guard = self.virtual_stores.read();
        let unchanged = guard.state.get().is_ok_and(|current| Arc::ptr_eq(state, &current))
            && self.lkg_virtual_state.load_versioned().0 == generation;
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
        let params = &self.native_redemption_params_v33;
        let Some(profile) = params.palw_tx_profile_at(state.daa_score) else {
            // A detached Court or calendar at/after H must not silently
            // reactivate unmetered ingress. Before H keep the former policy.
            return params.palw_tx_profile
                .is_some_and(|tx| tx.t13_market_1.is_some() && tx.activation_daa <= state.daa_score)
                .then_some(None);
        };
        let window = self.read_market_window_v1(state, profile, None, exec_deadline);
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
        let window = self.read_market_window_v1(&state, profile, Some(&mut sample), None)
            .ok_or(ErrorKind::WouldBlock)?;
        let carriers = sample.carriers.and_then(|reader|reader.finish(publication.2));
        window.accepted_capacity(sample.suffix_blocks, sample.latest_root.ok_or(ErrorKind::WouldBlock)?, carriers)
            .ok_or_else(||ErrorKind::InvalidData.into())
    }

    fn read_market_window_v1(
        &self, state: &VirtualState, tx: kaspa_consensus_core::palw_tx_profile::TxProfile,
        mut observation: Option<&mut Observation>, exec_deadline: Option<Instant>,
    ) -> Option<MarketWindowV1> {
        let limits = tx.market;
        if !limits.valid() {
            return None;
        }
        // Even a return to the same selected parent is a new publication.
        // Check before the first view read and throughout archives and deltas.
        let generation = self.lkg_virtual_state.load_versioned().0;
        let current = || self.lkg_virtual_state.load_versioned().0 == generation;
        let mut replay = Replay {
            current: &current,
            start: Instant::now(),
            exec_deadline,
            millis: limits.max_replay_millis,
            io: limits.max_io_bytes,
            ops: limits.max_replay_ops,
            ram: limits.max_ram_bytes.checked_sub(size_of::<MarketWindowV1>() as u64)?,
        };
        // Require explicit selection. Equal limits in another release do not
        // opt in. Reserve simultaneous processing RAM before opening stores.
        let params = &self.native_redemption_params_v33;
        let t13 = if tx.t13_market_1.is_some() {
            if limits != MarketLimitsV1::T13_MARKET_1 || !params.t13_market_1_at(state.daa_score) {
                return None;
            }
            let book = params.palw_market_book_at(state.daa_score)?;
            let peak = book.t13_market_budget(u64::from(book.max_orders))?;
            replay.ram = replay.ram.checked_sub(peak.workspace_bytes)?;
            Some((book, peak.replay_ops()?))
        } else {
            None
        };
        let gc2 = params.isolated_gc2_profile_at(state.daa_score)?;
        let view = replay.read(|| self.palw_historical_view_checked_v1().ok())?;
        let (mut cursor, prefix, heads) = replay.read(|| self.gc2_checked_market_publication_v1(gc2).ok())?;
        if observation.as_ref().is_some_and(|s| s.publication != (generation, cursor, prefix))
            || cursor != replay.read(|| self.gc2_template_security_parent(state).ok())? {
            return None;
        }
        let (checkpoint, settled_point) = {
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
                profile: tx.id(),
                block: prefix,
                state_root: owner.inner_root(),
                utxo_root,
                evm_root,
                accounting: accounting_root(owner.state())?,
            };
            replay.read(|| self.check_palw_historical_state_v1(&owner).ok())?;
            (checkpoint, owner.state().last_point().copied())
        };
        // Use the same GC2 ledger tip as the suffix, not the protected prefix
        // or an independently sampled DAG sink. Capture once before the virtual
        // lock and recheck the publication generation after replay.
        let selected = if self.native_redemption_params_v33.palw_market_book_at(state.daa_score).is_some_and(|p| p.listing.is_some())
        {
            let (tip, owner) = replay.read(|| self.palw_v2_reader_state(self.palw_state_params_v2.as_ref()?).ok()?)?;
            if tip != cursor || owner.last_point()?.block != cursor || !owner.market_window_contract_matches_v1(params) {
                return None;
            }
            if let Some(sample) = observation.as_deref_mut() {
                sample.latest_root = Some(owner.state_root());
            }
            Some(owner)
        } else {
            None
        };
        let mut expected = if t13.is_some() {
            Some(*selected.as_ref()?.last_point()?)
        } else {
            None
        };
        let mut window = MarketWindowV1::with_selected_tip(limits, checkpoint, selected)?;
        replay.consume(0, 1)?;
        // Include empty blocks in the retained suffix. Reserve one slot for this template.
        // A diagnostic may read the final legal block. No template receives
        // that extra slot and an over-limit replay never publishes partial data.
        let mut slots = limits.suffix_allowance(observation.is_none())?;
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
                                let accounted = if t13.is_some() {
                                    window.record_t13_accepted(tx, self.genesis.hash)
                                } else {
                                    window.record_accepted(tx, self.genesis.hash)
                                };
                                accounted.then_some(())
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
            let work = t13.map(|(book, ops)| if delta.point.daa_score >= book.activation_daa { ops } else { 0 });
            replay.consume_delta(bytes, delta.entries.len() as u64, work)?;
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
            if let Some(point) = expected {
                expected = Some(previous_market_point(point, delta.point, old?)?);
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
        if expected.is_some() && expected != settled_point {
            return None;
        }
        // A query reports accepted usage only. A proposed next block must
        // additionally fit live settlement obligations before the first order.
        if observation.is_none()
            && let Some((book, _)) = t13
        {
            window.reserve_t13_template(book)?;
        }
        replay.read(|| self.check_palw_historical_view_v1(&view).ok())?;
        replay.check_at(Instant::now())?;
        Some(window)
    }
}

#[cfg(test)]
mod tests {
    use super::Replay;
    use std::time::{Duration, Instant};

    fn replay(start: Instant, exec_deadline: Option<Instant>) -> Replay<'static> {
        Replay { current: &|| true, start, exec_deadline, millis: 100, io: 32, ops: 2, ram: 64 }
    }

    #[test]
    fn provisional_suffix_requires_the_exact_next_point_across_equal_daa_siblings() {
        use super::{PalwBlockContextV2, previous_market_point};
        let h = kaspa_consensus_core::Hash64::from_u64_word;
        let parent = PalwBlockContextV2 { block: h(10), daa_score: 10, blue_score: 30, subsidy: 9 };
        let tip = PalwBlockContextV2 { block: h(11), blue_score: 31, ..parent };
        assert_eq!(previous_market_point(tip, tip, parent), Some(parent));
        for other in [
            PalwBlockContextV2 { block: h(12), ..tip },
            PalwBlockContextV2 { subsidy: 8, ..tip },
            PalwBlockContextV2 { blue_score: 32, ..tip },
            PalwBlockContextV2 { daa_score: 11, ..tip },
        ] {
            assert_eq!(previous_market_point(tip, other, parent), None);
        }
        assert_eq!(previous_market_point(tip, tip, tip), None);
        assert_eq!(previous_market_point(tip, tip, PalwBlockContextV2 { daa_score: 11, ..parent }), None);
        assert_eq!(previous_market_point(tip, tip, PalwBlockContextV2 { blue_score: 31, ..parent }), None);
    }

    #[test]
    fn publication_switch_during_a_suffix_read_discards_it_and_stops_the_next_archive() {
        let generation = std::cell::Cell::new(3);
        let current = || generation.get() == 3;
        let mut budget = Replay { current: &current, millis: u64::MAX, ..replay(Instant::now(), None) };
        assert_eq!(budget.read(|| Some(1)), Some(1));
        assert_eq!(budget.read(|| {
            generation.set(5); // re-published the same parent
            Some(2)
        }), None);
        assert_eq!(budget.read::<()>(|| panic!("stale archive read")), None);
        assert_eq!(budget.consume(3, 1), None);
        assert_eq!((budget.io, budget.ops), (32, 2));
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
    fn t13_replay_both_directions_and_book_share_one_atomic_budget() {
        let mut budget = Replay { millis: u64::MAX, ops: 32, ..replay(Instant::now(), None) };
        assert_eq!(budget.consume_delta(8, 4, Some(10)), Some(()));
        assert_eq!((budget.io, budget.ops), (24, 14));
        assert_eq!(budget.consume_delta(1, 4, Some(7)), None);
        assert_eq!(budget.consume_delta(1, u64::MAX, Some(0)), None);
        assert_eq!(budget.consume_delta(1, 1, Some(u64::MAX)), None);
        assert_eq!((budget.io, budget.ops), (24, 14));
        assert_eq!(budget.consume_delta(24, 4, Some(6)), Some(()));
        assert_eq!((budget.io, budget.ops), (0, 0));
        let mut legacy = Replay { millis: u64::MAX, ..replay(Instant::now(), None) };
        assert_eq!(legacy.consume_delta(32, 2, None), Some(()));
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

#[cfg(test)]
mod external_deadline_tests {
    use super::{ExternalCut, Hash64, Transaction, UtxoEntry, UtxoView, capture_external, with_payout_history};
    use kaspa_consensus_core::{
        subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
        tx::{TransactionInput, TransactionOutpoint},
    };
    use std::{cell::Cell, time::Instant};

    #[derive(Default)]
    struct View(Cell<usize>);

    impl UtxoView for View {
        fn get(&self, _: &TransactionOutpoint) -> Option<UtxoEntry> {
            self.0.set(self.0.get() + 1);
            None
        }
    }

    fn tx(n: u8) -> Transaction {
        let inputs = (0..2)
            .map(|index| TransactionInput::new(TransactionOutpoint::new(Hash64::from_u64_word(n.into()), index), vec![], 0, 1))
            .collect();
        Transaction::new(0, inputs, vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, vec![n])
    }

    #[test]
    fn full_lock_queue_does_not_spend_history_turns_or_block_existing_payouts() {
        use kaspa_consensus_core::market_external_v2::{LOCK_TAG, PAY_TAG};
        let mut row = tx(1);
        row.payload = LOCK_TAG.to_vec();
        let scans = Cell::new(0);
        let open = || {
            scans.set(scans.get() + 1);
            Ok(Some(7))
        };
        assert_eq!(with_payout_history(&row, |_| Ok(false), || Ok(false), open).unwrap(), None);
        assert_eq!(with_payout_history(&row, |p| Ok(p.index == 0), || panic!("reserved source"), open).unwrap(), None);
        assert_eq!(scans.get(), 0);
        row.payload = PAY_TAG.to_vec();
        assert_eq!(with_payout_history(&row, |p| Ok(p.index == 0), || panic!("not a new lock"), open).unwrap(), Some(7));
        assert_eq!(scans.get(), 1);
    }

    #[test]
    fn reserved_fee_blocks_both_operations_and_early_screen_cannot_authorize_either() {
        use kaspa_consensus_core::market_external_v2::{LOCK_TAG, PAY_TAG};
        for tag in [LOCK_TAG, PAY_TAG] {
            let mut row = tx(1);
            row.payload = tag.to_vec();
            let blocked = with_payout_history::<()>(&row, |p| Ok(p.index == 1), || panic!("reserved fee"), || panic!("archive"));
            assert_eq!(blocked.unwrap(), None);
            let checked = with_payout_history::<()>(&row, |_| Ok(false), || Ok(true), || Err(std::io::ErrorKind::WouldBlock.into()));
            assert_eq!(checked.unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
            assert_eq!(with_payout_history::<()>(&row, |_| Ok(false), || Ok(true), || Ok(None)).unwrap(), None);
        }
    }

    #[test]
    fn external_recheck_distinguishes_expiry_and_republished_view() {
        let expired = ExternalCut(Some(Instant::now()));
        let result = expired.check_publication(8, || panic!("read after expiry"));
        assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::TimedOut);
        let ordinary = ExternalCut(None);
        ordinary.check_publication(8, || 8).unwrap();
        assert_eq!(ordinary.check_publication(8, || 10).unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
    }

    #[test]
    fn expired_capture_stops_before_next_input_and_drops_even_a_late_final_read() {
        let txs = [tx(1), tx(2)];
        for limit in 0..=4 {
            let view = View::default();
            assert!(capture_external(&txs, &view, |_| true, || view.0.get() < limit).is_none());
            assert_eq!(view.0.get(), limit);
        }
        let cut = ExternalCut(Some(Instant::now()));
        assert_eq!(cut.check().unwrap_err().kind(), std::io::ErrorKind::TimedOut);
        assert!(capture_external(&txs, &View::default(), |_| panic!("expired request examined"), || cut.live()).is_none());
    }

    #[test]
    fn ordinary_capture_preserves_order_and_missing_inputs_without_scanning_unrelated_rows() {
        let txs = [tx(1), tx(2), tx(3)];
        let view = View::default();
        let cut = ExternalCut(None);
        let rows = capture_external(&txs, &view, |tx| tx.payload != [2], || cut.live()).unwrap();
        assert_eq!(rows.len(), 2);
        assert!(std::ptr::eq(rows[0].tx, &txs[0]));
        assert!(std::ptr::eq(rows[1].tx, &txs[2]));
        assert_eq!(view.0.get(), 4);
        assert!(rows.iter().all(|row| row.entries.iter().all(Option::is_none)));
    }
}
