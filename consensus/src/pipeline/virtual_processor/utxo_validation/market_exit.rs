//! Settlement is computed from the selected parent, never from the local
//! gossip index, virtual head or a relayer's irreversible side effects.
use super::*;
use kaspa_consensus_core::{
    market_external_v1::{LOCK_TAG, LockPolicy},
    palw_state_v2::external_lock::AcceptedLock,
};
use kaspa_consensus_core::{palw_gc2::profile::Gc2Profile, palw_state_v2::moe3_order::Order};
use kaspa_math::Uint512;

use kaspa_consensus_core::{
    palw_native_resource_v1::{NativeDemandLeaseV1, reserve_native_requests_v1},
    palw_state_v2::moe3_order::{AcceptedOrder, batch, provisional},
};

/// A single authenticated interpretation of this validated source body.
/// The exit filter and refund reservation consume only its deposit. Only
/// rows surviving both filters and the round budget reach the ledger.
/// Never key by txid alone or carry an authorization across source bodies.
type Verified = (u32, TransactionId, AcceptedOrder);
pub(super) struct BodyOrders {
    rows: Vec<Verified>,
    _lease: Option<NativeDemandLeaseV1>,
}

impl BodyOrders {
    pub(super) fn inspect(
        txs: &[(ValidatedTransaction<'_>, u32)],
        genesis: BlockHash,
        current: bool,
        active: bool,
        book: Option<batch::Profile>,
    ) -> Result<Self, NativeCoverageV1> {
        let candidates = txs.iter().filter(|(tx, _)| (current || active) && provisional::is_order(tx.tx));
        let count = candidates.clone().count();
        let bytes = count.checked_mul(std::mem::size_of::<Verified>())
            .ok_or_else(|| NativeCoverageV1::overflow::<Verified>("market source orders"))?;
        let lease = if count == 0 { None } else { reserve_native_requests_v1(bytes as u64)? };
        let mut rows = Vec::new();
        rows.try_reserve_exact(count).map_err(|_| NativeCoverageV1::unsupported::<Verified>("market source orders", "allocation"))?;
        for (tx, index) in candidates {
            if let Some(order) = Order::accepted_for_market(tx, genesis, current, book) {
                rows.push((*index, tx.tx.id(), order));
            }
        }
        // Source offsets remain stable even if an earlier deposit is filtered.
        rows.sort_unstable_by_key(|row| row.0);
        if rows.windows(2).any(|w| w[0].0 == w[1].0) {
            return Err(NativeCoverageV1::unsupported::<Verified>("market source orders", "duplicate transaction offset"));
        }
        Ok(Self { rows, _lease: lease })
    }

    pub(super) fn get(&self, index: u32, tx: &Transaction) -> Option<AcceptedOrder> {
        let i = self.rows.binary_search_by_key(&index, |row| row.0).ok()?;
        let (_, id, order) = self.rows[i];
        (id == tx.id()).then_some(order)
    }
}

pub(super) fn touches_lock(tx: &ValidatedTransaction<'_>, policy: LockPolicy) -> bool {
    let escrow = policy.escrow_script();
    tx.tx.payload.starts_with(LOCK_TAG)
        || tx.tx.outputs.iter().any(|o| o.script_public_key == escrow)
        || tx.entries.iter().any(|e| e.block_daa_score >= policy.activation_daa && e.script_public_key == escrow)
}

pub(super) struct ExitGate {
    /// None holds all new coinbases when no protected prefix can be opened
    /// within the configured resource window.
    pending: Option<BlockHashSet>,
    protected_before: Option<u64>,
    confirmed: Option<BlockHash>,
    _lease: Option<NativeDemandLeaseV1>,
}

impl ExitGate {
    pub(super) fn holds_coinbase(&self, source: TransactionId, current_coinbase: TransactionId) -> bool {
        source == current_coinbase || self.pending.as_ref().is_none_or(|ids| ids.contains(&source))
    }

    pub(super) fn validated_bound(&self, processor: &VirtualStateProcessor) -> Result<Option<u64>, NativeCoverageV1> {
        let Some(confirmed) = self.confirmed else { return Ok(None) };
        processor.check_market_commitments_v2(confirmed)
            .map_err(|e| NativeCoverageV1::unsupported::<Self>("MDC protected prefix", &e.to_string()))?;
        Ok(self.protected_before)
    }

    /// Resolve only after validated_bound authenticated the selected prefix.
    pub(super) fn confirmed_position(&self, processor: &VirtualStateProcessor) -> Result<Option<(BlockHash, u64)>, NativeCoverageV1> {
        let Some(block) = self.confirmed else { return Ok(None) };
        let blue = processor.headers_store.get_blue_score(block)
            .map_err(|_| NativeCoverageV1::unsupported::<Self>("listing prefix", "missing confirmed header"))?;
        Ok(Some((block, blue)))
    }

    fn held() -> Self {
        Self { pending: None, protected_before: None, confirmed: None, _lease: None }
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
                        return Ok(Some((
                            pending,
                            (at, processor.headers_store.get_daa_score(at).map_err(crate::consensus::reader_store_io_error)?),
                        )));
                    }
                    if let Some(weight) = weights.get(&at) {
                        // A confirmed anchor's own weight never confirms itself.
                        if depth >= manifest.confirmation_depth && work >= profile.confirmation_work() {
                            return Ok(Some((
                                pending,
                                (at, processor.headers_store.get_daa_score(at).map_err(crate::consensus::reader_store_io_error)?),
                            )));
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
        let (pending, protected_before) = pending.unzip();
        let (confirmed, protected_before) = protected_before.unzip();
        Ok(Self { pending, confirmed, protected_before, _lease: lease })
    }

    pub(super) fn filter(
        &self,
        processor: &VirtualStateProcessor,
        txs: &mut SmallVec<[(ValidatedTransaction<'_>, u32); 2]>,
        multiset: &mut MuHash,
        score: u64,
        current_market: bool,
        orders: &BodyOrders,
        current_coinbase: TransactionId,
        state: Option<&PalwChainStateV2>,
        prior: &[AcceptedLock],
        staged: &mut Vec<AcceptedLock>,
        prior_payouts: &[AcceptedPayout],
        staged_payouts: &mut Vec<AcceptedPayout>,
    ) -> Result<(), NativeCoverageV1> {
        let mut unavailable = None;
        let payout_policy = processor.native_redemption_params_v33.palw_tx_profile_at(score).and_then(|tx| tx.external_payout);
        let before = txs.len();
        let policy = processor.native_redemption_params_v33.market_lock_policy_at(score);
        txs.retain(|(tx, index)| {
            let mut held = 0u128;
            for (input, entry) in tx.tx.inputs.iter().zip(&tx.entries) {
                if !entry.is_coinbase || processor.native_redemption_params_v33.palw_tx_profile_at(entry.block_daa_score).is_none() {
                    continue;
                }
                let source = input.previous_outpoint.transaction_id;
                if self.holds_coinbase(source, current_coinbase) {
                    held += u128::from(entry.amount);
                }
            }
            if let Some(p) = payout_policy.filter(|p| touches_payout(tx, *p)) {
                let Some((state, confirmed)) = state.zip(self.confirmed) else { return false };
                if held > 0
                    || unavailable.is_some()
                    || processor.native_redemption_params_v33.market_external_payout_policy(score) != Some(p)
                {
                    return false;
                }
                match processor.open_market_payout_v2(p, tx, state, confirmed, prior_payouts, staged_payouts) {
                    Ok(Some(event)) => {
                        staged_payouts.push(event);
                        return true;
                    }
                    Ok(None) => return false,
                    Err(why) => {
                        unavailable = Some(NativeCoverageV1::unsupported::<Self>("market payout history", &why.to_string()));
                        return false;
                    }
                }
            }
            if let Some(policy) = policy.filter(|p| touches_lock(tx, *p)) {
                // The watermark is obtained only from a work/depth-protected
                // selected ancestor. Exclude equal-DAA spends conservatively.
                let Some((state, bound)) = state.zip(self.protected_before) else { return false };
                if held > 0
                    || tx
                        .entries
                        .iter()
                        .any(|entry| entry.block_daa_score >= bound || entry.script_public_key == policy.escrow_script())
                {
                    return false;
                }
                let lock = match admission(AcceptedLock::open(policy, tx)) {
                    Ok(Some(lock)) => lock,
                    Ok(None) => return false,
                    Err(why) => {
                        unavailable = Some(NativeCoverageV1::unsupported::<Self>("market lock verification", &why.to_string()));
                        return false;
                    }
                };
                match lock.admits(state, prior, staged) {
                    Ok(true) => {}
                    Ok(false) => return false,
                    Err(why) => {
                        unavailable = Some(NativeCoverageV1::unsupported::<Self>("market lock state", &why.to_string()));
                        return false;
                    }
                }
                staged.push(lock);
                return true;
            }
            // Even when a buy also has change, all held cash must enter the
            // authenticated sink. Refunds return through the same payout gate.
            held == 0
                || current_market
                    && orders.get(*index, tx.tx)
                        .and_then(|order| order.buy_deposit())
                        .is_some_and(|(_, gross, _)| u128::from(gross) >= held)
        });
        if let Some(why) = unavailable {
            return Err(why);
        }
        if txs.len() != before {
            let scheme = multiset.scheme();
            *multiset = multiset.empty_like();
            for (tx, _) in txs.iter() {
                multiset.combine(&MuHash::from_transaction_with_scheme(tx, score, scheme));
            }
        }
        Ok(())
    }
}

use kaspa_consensus_core::{
    market_external_v2::{self, Payout, PayoutPolicy},
    palw_state_v2::external_payout::AcceptedPayout,
};

fn touches_payout_raw<'a>(raw: &Transaction, mut entries: impl Iterator<Item = &'a UtxoEntry>, policy: PayoutPolicy) -> bool {
    let script = policy.escrow_script();
    raw.payload.starts_with(market_external_v2::LOCK_TAG)
        || raw.payload.starts_with(market_external_v2::PAY_TAG)
        || raw.payload.starts_with(LOCK_TAG)
        || entries.any(|entry| entry.script_public_key == script)
}

pub(super) fn touches_payout(tx: &ValidatedTransaction<'_>, policy: PayoutPolicy) -> bool {
    touches_payout_raw(tx.tx, tx.entries.iter(), policy)
}

// Only a malformed or unauthorized signed event is a negative decision.
// Local capacity or an unavailable state must retry the complete fold.
fn admission<T>(result: std::io::Result<T>) -> std::io::Result<Option<T>> {
    use std::io::ErrorKind::{InvalidData, InvalidInput, PermissionDenied};
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if matches!(error.kind(), InvalidInput | InvalidData | PermissionDenied) => Ok(None),
        Err(error) => Err(error),
    }
}

impl VirtualStateProcessor {
    // A virtual acceptance may already have spent a selected pending lock.
    // Reopen the original protected prefix and both authenticated inputs.
    pub(in crate::pipeline::virtual_processor) fn check_virtual_market_payout_v2(
        &self, p: PayoutPolicy, tx: &ValidatedTransaction<'_>, state: &PalwChainStateV2, daa: u64,
    ) -> std::io::Result<()> {
        use std::io::{Error, ErrorKind};
        let parent = state.last_point().ok_or(ErrorKind::InvalidData)?.block;
        let params = &self.native_redemption_params_v33;
        let rules = params.palw_tx_profile_at(daa).ok_or(ErrorKind::InvalidData)?;
        if params.market_external_payout_policy(daa) != Some(p) { return Err(ErrorKind::InvalidData.into()); }
        let gate = ExitGate::prepare(self, parent, Some(state), params.isolated_gc2_profile_at(daa), rules.market.max_blocks)
            .map_err(|why| Error::new(ErrorKind::WouldBlock, why.to_string()))?;
        let confirmed = gate.confirmed.ok_or(ErrorKind::InvalidData)?;
        if self.open_market_payout_v2(p, tx, state, confirmed, &[], &[])?.is_none() {
            return Err(ErrorKind::InvalidData.into());
        }
        Ok(())
    }

    pub(crate) fn market_payout_candidate_v2<T: AsRef<Transaction>>(tx: &MutableTransaction<T>, p: PayoutPolicy) -> bool {
        touches_payout_raw(tx.tx.as_ref(), tx.entries.iter().flatten(), p)
    }

    /// The composed view has already checked current ownership and absence
    /// of earlier spends. Walk back to the named protected state, excluding
    /// *all* changes of either outpoint, including on equal-DAA steps.
    pub(crate) fn open_market_payout_v2(
        &self,
        p: PayoutPolicy,
        tx: &impl VerifiableTransaction,
        latest: &PalwChainStateV2,
        confirmed: BlockHash,
        prior: &[AcceptedPayout],
        batch: &[AcceptedPayout],
    ) -> std::io::Result<Option<AcceptedPayout>> {
        self.open_market_payout_checked_v2(p, tx, latest, confirmed, prior, batch, || Ok(()))
    }

    // Only real-time template selection supplies a local stop. Normal
    // validation remains independent of the producer's wall clock.
    pub(crate) fn open_market_payout_checked_v2(
        &self,
        p: PayoutPolicy,
        tx: &impl VerifiableTransaction,
        latest: &PalwChainStateV2,
        confirmed: BlockHash,
        prior: &[AcceptedPayout],
        batch: &[AcceptedPayout],
        check: impl Fn() -> std::io::Result<()>,
    ) -> std::io::Result<Option<AcceptedPayout>> {
        use crate::consensus::reader_store_io_error;
        use std::io::ErrorKind::InvalidData;
        check()?;
        let raw = tx.tx();
        if raw.inputs.len() != 2 {
            return Ok(None);
        }
        let Some(point) = latest.last_point() else { return Ok(None) };
        let params = &self.native_redemption_params_v33;
        let Some(profile) = params.isolated_gc2_profile_at(point.daa_score) else { return Ok(None) };
        let Some(tx_profile) = params.palw_tx_profile_at(point.daa_score) else { return Ok(None) };
        if tx_profile.external_payout != Some(p)
            || params.market_external_payout_policy(point.daa_score) != Some(p)
            || latest.gc2_consensus_fault_receipt(profile.id())?.is_some()
        {
            return Ok(None);
        }
        if params.uses_genesis_contract() {
            latest.check_gc2_protocol_profile(Some(profile))?;
            if latest.gc2_public_court()? != params.palw_public_court {
                return Err(InvalidData.into());
            }
        }
        check()?;
        let target = if raw.payload.starts_with(market_external_v2::PAY_TAG) {
            let Ok(pay) = Payout::parse(&raw.payload) else { return Ok(None) };
            let Some(row) = latest.external_payout_lock(pay.request)? else { return Ok(None) };
            check()?;
            if p.inspect_payout(tx, &row).is_err() {
                return Ok(None);
            }
            pay.prefix.block
        } else {
            if p.inspect(tx).is_err() {
                return Ok(None);
            }
            confirmed
        };
        check()?;
        self.gc2_checked_history_read_v1(|| {
            let points = [raw.inputs[0].previous_outpoint, raw.inputs[1].previous_outpoint];
            let mut at = point.block;
            let mut protected = false;
            let limits = tx_profile.market;
            let mut io = limits.max_io_bytes;
            let limit = limits.max_blocks.min(u64::from(profile.manifest().history.max_parent_reads)).min(limits.max_replay_ops);
            for _ in 0..limit {
                check()?;
                protected |= at == confirmed;
                if at == target {
                    if !protected {
                        return Ok(None);
                    }
                    self.check_market_commitments_v2(target)?;
                    check()?;
                    let historical = self.palw_historical_state_checked_v1(target)?;
                    let state = historical.state();
                    let opening = state.last_point().ok_or(InvalidData)?;
                    if opening.block != target
                        || params.market_external_payout_policy(opening.daa_score) != Some(p)
                        || params.isolated_gc2_profile_at(opening.daa_score) != Some(profile)
                        || state.gc2_consensus_fault_receipt(profile.id())?.is_some()
                        || (0..2).any(|i| tx.utxo(i).is_none_or(|e| e.block_daa_score >= opening.daa_score))
                    {
                        return Ok(None);
                    }
                    if params.uses_genesis_contract() {
                        state.check_gc2_protocol_profile(Some(profile))?;
                        if state.gc2_public_court()? != params.palw_public_court {
                            return Err(InvalidData.into());
                        }
                    }
                    check()?;
                    let Some(event) = admission(AcceptedPayout::open(p, tx, latest, state))? else { return Ok(None) };
                    check()?;
                    self.check_palw_historical_state_v1(&historical)?;
                    check()?;
                    return Ok(event.admits(latest, prior, batch)?.then_some(event));
                }
                if at == profile.manifest().bootstrap.block {
                    return Ok(None);
                }
                let (changed, bytes) = self
                    .utxo_diffs_store
                    .with_utxo_archive_v2(at, io, |view, n| (view.touches_any_v2(&points), n))
                    .map_err(reader_store_io_error)?;
                if changed.map_err(reader_store_io_error)? {
                    return Ok(None);
                }
                io = io.checked_sub(bytes).ok_or(InvalidData)?;
                check()?;
                at = self.gc2_security_parent_checked_v1(at)?;
            }
            Ok(None)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        Hash64, market_external_v2::Request,
        subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
        tx::{TransactionInput, TransactionOutpoint, TransactionOutput},
    };

    #[test]
    fn borrowed_template_lock_preserves_both_inputs_but_never_grants_unsigned_authority() {
        let h = Hash64::from_u64_word;
        let policy = PayoutPolicy {
            network: h(1), genesis: h(2), tx_profile: h(3), activation_daa: 10, service: h(4), asset: h(5),
            destination: h(6), escrow: h(7), owner: h(8), max_amount: 100, max_lock_fee: 3, max_payout_fee: 4,
            max_pending: 1, max_rows: 1, max_bytes: 4096,
        };
        let source = TransactionOutpoint::new(h(9), 0);
        let request = Request {
            network: policy.network, genesis: policy.genesis, owner: policy.owner, asset: policy.asset, amount: 100,
            destination: policy.destination, nonce: 1, source: Request::source_id(&source), policy: policy.id(),
        };
        let owner = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&policy.owner.as_bytes());
        let tx = Transaction::new(
            0,
            vec![TransactionInput::new(source, vec![], 0, 1), TransactionInput::new(TransactionOutpoint::new(h(10), 1), vec![], 0, 1)],
            vec![TransactionOutput::new(100, policy.escrow_script())],
            0,
            SUBNETWORK_ID_PALW_LIFECYCLE,
            0,
            request.payload().unwrap(),
        );
        let mut row = MutableTransaction::with_entries(&tx, vec![
            UtxoEntry::new(100, owner.clone(), 11, false), UtxoEntry::new(3, owner, 11, false),
        ]);
        assert!(VirtualStateProcessor::market_payout_candidate_v2(&row, policy));
        assert_eq!(policy.inspect(&row.as_verifiable()).unwrap(), request);
        assert!(policy.open(&row.as_verifiable()).is_err());
        row.entries[1] = None;
        assert!(VirtualStateProcessor::market_payout_candidate_v2(&row, policy));
        assert!(!row.is_verifiable());
    }
}

#[test]
fn external_restore_local_pressure_is_not_a_negative_authorization() {
    use std::io::ErrorKind;
    for kind in [ErrorKind::WouldBlock, ErrorKind::OutOfMemory, ErrorKind::Interrupted] {
        assert_eq!(admission::<()>(Err(kind.into())).unwrap_err().kind(), kind);
    }
    assert!(admission::<()>(Err(ErrorKind::PermissionDenied.into())).unwrap().is_none());
    assert_eq!(admission(Ok(17)).unwrap(), Some(17));
}
