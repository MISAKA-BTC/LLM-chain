//! The selector runs this pass before acquiring virtual_read. Every source
//! record belongs to the existing atomic acceptance batch. Losing branches
//! are excluded by SecurityParent, never by adjusting individual balances.
use super::*;
use kaspa_consensus_core::palw_state_v2::{
    PalwDeltaEntryV2,
    moe3_order::provisional::{MarketCheckpointV1, MarketLimitsV1, MarketWindowV1, accounting_root, is_order},
};
use std::time::Instant;

struct Replay {
    start: Instant,
    millis: u64,
    io: u64,
    ops: u64,
    ram: u64,
}

impl Replay {
    fn consume(&mut self, bytes: u64, ops: u64) -> Option<()> {
        self.io = self.io.checked_sub(bytes)?;
        self.ops = self.ops.checked_sub(ops)?;
        (self.start.elapsed().as_millis() < u128::from(self.millis)).then_some(())
    }
}

impl VirtualStateProcessor {
    /// A relay never treats a local receipt as spend authority. Read the
    /// checked publication once per batch and release all guards before
    /// doing the two ALL checks. Consensus reopens the actual parent later.
    fn admit_external_locks_v1(&self, state: &Arc<VirtualState>, txs: &[MutableTransaction], results: &mut [TxResult<()>]) {
        use kaspa_consensus_core::{market_external_v1::LOCK_TAG, palw_state_v2::external_lock::AcceptedLock};
        let Some(policy) = self.native_redemption_params_v33.market_lock_policy_at(state.daa_score) else { return };
        let escrow = policy.escrow_script();
        let relevant = |tx: &MutableTransaction| {
            tx.tx.payload.starts_with(LOCK_TAG)
                || tx.tx.outputs.iter().any(|output| output.script_public_key == escrow)
                || tx.entries.iter().flatten().any(|e| e.block_daa_score >= policy.activation_daa && e.script_public_key == escrow)
        };
        if !txs.iter().zip(results.iter()).any(|(tx, r)| r.is_ok() && relevant(tx)) {
            return;
        }
        let publication = (|| {
            let (generation, tip, prefix) = self.checked_lock_publication_v1(None, &mut || Ok(())).ok()?;
            if self.gc2_template_security_parent(state).ok()? != tip {
                return None;
            }
            let bound = self.headers_store.get_daa_score(prefix).ok()?;
            let selected = self.palw_historical_state_checked_v1(tip).ok()?;
            Some((generation, bound, selected))
        })();
        let refusal = || {
            kaspa_consensus_core::errors::tx::TxRuleError::LocalNativeCapacityUnavailable(
                kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<Self>(
                    "isolated market lock relay",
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
        let unchanged = publication.is_some_and(|(generation, _, selected)| {
            self.check_palw_historical_state_v1(&selected).is_ok()
                && self.lkg_virtual_state.load_versioned().0 == generation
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

    fn admit_external_payouts_v2(&self, state: &Arc<VirtualState>, txs: &[MutableTransaction], results: &mut [TxResult<()>]) {
        let Some(policy) = self.native_redemption_params_v33.market_external_payout_policy(state.daa_score) else { return };
        let relevant = |tx: &MutableTransaction| Self::market_payout_candidate_v2(tx, policy);
        if !txs.iter().zip(results.iter()).any(|(tx, r)| r.is_ok() && relevant(tx)) {
            return;
        }
        let publication = (|| {
            let heads = self.checked_lock_publication_v1(None, &mut || Ok(())).ok()?;
            if self.gc2_template_security_parent(state).ok()? != heads.1 {
                return None;
            }
            Some((heads, self.palw_historical_state_checked_v1(heads.1).ok()?))
        })();
        let refusal = || {
            kaspa_consensus_core::errors::tx::TxRuleError::LocalNativeCapacityUnavailable(
                kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<Self>(
                    "isolated market payout relay",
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
                && !(unchanged && window.as_mut().is_some_and(|w| w.reserve_template_order(&tx.tx, self.genesis.hash)))
            {
                *result = Err(kaspa_consensus_core::errors::tx::TxRuleError::LocalNativeCapacityUnavailable(
                    kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<Self>(
                        "MOE3 provisional relay",
                        "selected suffix changed, unavailable or at capacity",
                    ),
                ));
            }
        }
    }

    /// None = existing profile. Some(None) defers only new market orders.
    /// A partial read, stale publication, timeout or exhausted budget cannot
    /// evict signed orders or reject an otherwise valid control block.
    pub(super) fn market_template_window_v1(&self, state: &VirtualState) -> Option<Option<MarketWindowV1>> {
        let profile = self.native_redemption_params_v33.palw_tx_profile_at(state.daa_score)?;
        let window = self.read_market_window_v1(state, profile.id(), profile.market);
        if window.is_none() {
            debug!("MOE3 provisional admission deferred: market history or capacity unavailable");
        }
        Some(window)
    }

    fn read_market_window_v1(&self, state: &VirtualState, profile: Hash64, limits: MarketLimitsV1) -> Option<MarketWindowV1> {
        if !limits.valid() {
            return None;
        }
        let mut replay = Replay {
            start: Instant::now(),
            millis: limits.max_replay_millis,
            io: limits.max_io_bytes,
            ops: limits.max_replay_ops,
            ram: limits.max_ram_bytes.checked_sub(size_of::<MarketWindowV1>() as u64)?,
        };
        let gc2 = self.native_redemption_params_v33.isolated_gc2_profile_at(state.daa_score)?;
        let view = self.palw_historical_view_checked_v1().ok()?;
        let generation = self.lkg_virtual_state.load_versioned().0;
        let (mut cursor, prefix, heads) = self.gc2_checked_market_publication_v1(gc2).ok()?;
        if cursor != self.gc2_template_security_parent(state).ok()? {
            return None;
        }
        let checkpoint = {
            let owner = self.palw_historical_state_checked_v1(prefix).ok()?;
            let header = self.headers_store.get_header(prefix).ok()?;
            let utxo_root = self.utxo_multisets_store.get(prefix).ok()?.finalize();
            if header.hash != prefix
                || header.utxo_commitment != utxo_root
                || kaspa_consensus_core::hashing::header::hash(&header) != prefix
            {
                return None;
            }
            let evm_root = if heads.is_some_and(|h| h.safe == prefix) {
                self.evm_header_store.get(prefix).ok()?.commitment_root()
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
            self.check_palw_historical_state_v1(&owner).ok()?;
            checkpoint
        };
        let mut window = MarketWindowV1::new(limits, checkpoint)?;
        replay.consume(0, 1)?;
        // Include empty blocks in the retained suffix. Reserve one slot for this template.
        let mut slots = limits.max_blocks.checked_sub(1)?;
        while cursor != prefix {
            slots = slots.checked_sub(1)?;
            let parent = self.gc2_security_parent_inner_checked_v1(cursor).ok()?;
            if parent == cursor {
                return None;
            }
            let mut has_order = false;
            let before = replay.io;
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
            cursor = parent;
        }
        self.check_palw_historical_view_v1(&view).ok()?;
        (self.lkg_virtual_state.load_versioned().0 == generation).then_some(window)
    }
}
