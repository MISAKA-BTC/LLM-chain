//! Settlement is computed from the selected parent, never from the local
//! gossip index, virtual head or a relayer's irreversible side effects.
use super::*;
use kaspa_consensus_core::{palw_gc2::profile::Gc2Profile, palw_state_v2::moe3_order::Order};
use kaspa_math::Uint512;

pub(super) struct ExitGate {
    /// None holds all new coinbases when no protected prefix can be opened
    /// within the configured resource window.
    pending: Option<BlockHashSet>,
    _lease: Option<NativeDemandLeaseV1>,
}

impl ExitGate {
    fn held() -> Self {
        Self { pending: None, _lease: None }
    }

    pub(super) fn prepare(
        processor: &VirtualStateProcessor,
        parent: BlockHash,
        state: Option<&PalwChainStateV2>,
        profile: Option<Gc2Profile>,
        max_blocks: u64,
    ) -> Result<Self, NativeCoverageV1> {
        let Some((profile, state)) = profile.zip(state) else { return Ok(Self::held()) };
        let manifest = profile.manifest();
        let limit = max_blocks.min(u64::from(manifest.history.max_parent_reads));
        let budget = limit
            .checked_add(u64::from(manifest.history.max_parent_reads))
            .and_then(|n| n.checked_mul(512))
            .ok_or_else(|| NativeCoverageV1::overflow::<Self>("market confirmation window"))?;
        let lease = reserve_native_pending_requests_v1(budget)?;
        let unavailable = |why: std::io::Error| NativeCoverageV1::unsupported::<Self>("market confirmation", &why.to_string());
        let Some(weights) = state.market_selected_weights_v1(profile).map_err(unavailable)? else { return Ok(Self::held()) };
        let pending = processor
            .gc2_checked_history_read_v1(|| {
                let mut pending = BlockHashSet::default();
                let mut at = parent;
                let mut depth = 0;
                let mut work = Uint512::ZERO;
                for _ in 0..limit {
                    if at == manifest.bootstrap.block {
                        return Ok(Some(pending));
                    }
                    if let Some(weight) = weights.get(&at) {
                        // A confirmed anchor's own weight never confirms itself.
                        if depth >= manifest.confirmation_depth && work >= profile.confirmation_work() {
                            return Ok(Some(pending));
                        }
                        let (next, overflow) = work.overflowing_add(*weight);
                        if overflow {
                            return Ok(None);
                        }
                        work = next;
                        depth += 1;
                    }
                    // The acceptance of this block creates its parent's coinbase.
                    // Track IDs, not DAA ranges, including across equal clocks.
                    let previous = processor.gc2_security_parent_checked_v1(at)?;
                    let txs = processor.block_transactions_store.get(previous).map_err(crate::consensus::reader_store_io_error)?;
                    let coinbase = txs.first().ok_or(std::io::ErrorKind::InvalidData)?;
                    pending.insert(coinbase.id());
                    at = previous;
                }
                Ok(None)
            })
            .map_err(unavailable)?;
        if let Some(owner) = &lease {
            owner.materialized_v1();
        }
        Ok(Self { pending, _lease: lease })
    }

    pub(super) fn filter(
        &self,
        processor: &VirtualStateProcessor,
        txs: &mut SmallVec<[(ValidatedTransaction<'_>, u32); 2]>,
        multiset: &mut MuHash,
        score: u64,
        current_market: bool,
        current_coinbase: TransactionId,
    ) {
        let before = txs.len();
        txs.retain(|(tx, _)| {
            let mut held = 0u128;
            for (input, entry) in tx.tx.inputs.iter().zip(&tx.entries) {
                if !entry.is_coinbase || processor.native_redemption_params_v33.palw_tx_profile_at(entry.block_daa_score).is_none() {
                    continue;
                }
                let source = input.previous_outpoint.transaction_id;
                if source == current_coinbase || self.pending.as_ref().is_none_or(|ids| ids.contains(&source)) {
                    held += u128::from(entry.amount);
                }
            }
            // Even when a buy also has change, all held cash must enter the
            // authenticated sink. Refunds return through the same payout gate.
            held == 0
                || current_market
                    && Order::accepted_at(tx, processor.genesis.hash, true)
                        .and_then(|order| order.buy_deposit())
                        .is_some_and(|(_, gross, _)| u128::from(gross) >= held)
        });
        if txs.len() != before {
            let scheme = multiset.scheme();
            *multiset = multiset.empty_like();
            for (tx, _) in txs.iter() {
                multiset.combine(&MuHash::from_transaction_with_scheme(tx, score, scheme));
            }
        }
    }
}
