//! Reconcile the last paid coinbase at the same publication as the virtual
//! UTXO table. Earlier payments can already be spent. The selected tip's
//! coinbase, however, is first accepted *by virtual*, at virtual's DAA.
use super::VirtualStateProcessor;
use crate::pipeline::virtual_processor::utxo_validation::moe3_debits::{self, Debit};
use smallvec::SmallVec;
use crate::{
    consensus::reader_store_io_error,
    model::stores::{
        block_transactions::BlockTransactionsStoreReader,
        headers::HeaderStoreReader,
        utxo_set::{DbUtxoSetStore, UtxoSetStoreReader},
        virtual_state::VirtualState,
    },
};
use kaspa_consensus_core::{
    BlockHash,
    block::Block,
    mldsa87_primitives::{p2pkh_mldsa87_payload, p2pkh_mldsa87_spk},
    palw_native_resource_v1::{NativeDecodeErrorV1, reserve_native_requests_v1},
    palw_state_v2::{PALW_V2_MAX_PAYOUTS_PER_BLOCK, PalwChainStateV2, PalwDeltaEntryV2, PalwPayoutV2},
    tx::{Transaction, TransactionOutpoint, TransactionOutput, UtxoEntry},
};
use kaspa_database::prelude::{CachePolicy, StoreResultExt};
use std::io;

fn invalid(why: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

fn unavailable(why: impl ToString) -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, why.to_string())
}

// Check both a newly accepted award and the effects of an older market
// retry/expiry. A spent intermediate output cancels out of both sides of
// the diff. Only the final remainder, if any, can survive in the table.
fn check_debits(
    genesis: BlockHash, coinbase: &Transaction, view: &VirtualState, debits: &[Debit],
    mut installed: impl FnMut(&TransactionOutpoint, Option<&UtxoEntry>) -> io::Result<bool>,
) -> io::Result<()> {
    let diff = &view.utxo_diff;
    let mut births = SmallVec::<[u64; 4]>::new();
    for (i, d) in debits.iter().enumerate() {
        let input = d.input;
        let prior = &debits[..i];
        if prior.iter().any(|old| old.input == input) || diff.add.contains_key(&input) || !installed(&input, None)? {
            return Err(invalid("MOE3 debit reused an input or left it spendable"));
        }
        let entry = if input.transaction_id == coinbase.id() {
            let out = coinbase.outputs.get(input.index as usize).ok_or_else(|| invalid("MOE3 payout index absent"))?;
            UtxoEntry::new(out.value, out.script_public_key.clone(), view.daa_score, true)
        } else if let Some((j, old)) = prior.iter().enumerate().find(|(_, old)| old.change.is_some_and(|(p, _)| p == input)) {
            if old.reference != d.reference || old.source_daa != d.source_daa || old.change != Some((input, d.input_sompi))
                || diff.remove.contains_key(&input)
            {
                return Err(invalid("MOE3 debit changed its same-acceptance funding source"));
            }
            let script = kaspa_consensus_core::palw_state_v2::moe3_award::source_script(genesis, d.reference, true);
            UtxoEntry::new(d.input_sompi, script, births[j], true)
        } else {
            diff.remove.get(&input).ok_or_else(|| invalid("MOE3 prior funding lacks its original debit"))?.clone()
        };
        if !d.matches(genesis, &entry) || entry.block_daa_score > view.daa_score {
            return Err(invalid("MOE3 debit differs from selected funding"));
        }
        births.push(entry.block_daa_score);
        if let Some((point, amount)) = d.change {
            if point.transaction_id == coinbase.id() || diff.remove.contains_key(&point)
                || prior.iter().any(|old| old.change.is_some_and(|(p, _)| p == point))
            {
                return Err(invalid("MOE3 remainder reuses an existing output"));
            }
            if !debits[i + 1..].iter().any(|future| future.input == point) {
                let expected = UtxoEntry { amount, ..entry };
                if diff.add.get(&point) != Some(&expected) || !installed(&point, Some(&expected))? {
                    return Err(invalid("MOE3 final funding remainder differs from its debit"));
                }
            }
        }
    }
    Ok(())
}

fn check_acceptance(
    coinbase: &Transaction, view: &VirtualState, genesis: BlockHash, debits: &[Debit],
    mut installed: impl FnMut(&TransactionOutpoint, Option<&UtxoEntry>) -> io::Result<bool>,
) -> io::Result<()> {
    let id = coinbase.id();
    if !coinbase.is_coinbase() || !coinbase.inputs.is_empty() || !coinbase.id_is_current()
        || view.accepted_tx_ids.first() != Some(&id) || view.accepted_tx_ids.iter().skip(1).any(|other| *other == id)
    {
        return Err(invalid("selected payout coinbase was not accepted exactly once at the start of virtual"));
    }
    let diff = &view.utxo_diff;
    // This is the sink-to-virtual diff, never the accumulated reorg diff.
    // Replacing a detached acceptance at another DAA is legitimate.
    if diff.remove.keys().any(|p| p.transaction_id == id)
        || diff.add.keys().any(|p| p.transaction_id == id && p.index as usize >= coinbase.outputs.len())
    {
        return Err(invalid("virtual payout coinbase has a pre-existing or extra output"));
    }
    check_debits(genesis, coinbase, view, debits, &mut installed)?;
    for (index, output) in coinbase.outputs.iter().enumerate() {
        let point = TransactionOutpoint::new(id, u32::try_from(index).map_err(|_| invalid("coinbase index overflow"))?);
        if debits.iter().any(|debit| debit.input == point) { continue; }
        let entry = diff.add.get(&point).ok_or_else(|| invalid("virtual payout coinbase output missing from acceptance diff"))?;
        if !entry.is_coinbase || entry.block_daa_score != view.daa_score || entry.amount != output.value
            || entry.script_public_key != output.script_public_key || !installed(&point, Some(entry))?
        {
            return Err(invalid("selected coinbase, virtual acceptance and payout UTXO do not agree"));
        }
    }
    Ok(())
}

// One bounded scan of the accepting child's net UTXO change. Queue
// rank distinguishes identical payments, including a shared payout
// that legitimately discharges several service obligations.
pub(super) struct PayoutAdditions {
    first: TransactionOutpoint,
    count: usize,
    pending: [Option<PalwPayoutV2>; PALW_V2_MAX_PAYOUTS_PER_BLOCK + 1],
}

impl PayoutAdditions {
    fn single(first: TransactionOutpoint, row: PalwPayoutV2) -> Self {
        let mut pending = [None; PALW_V2_MAX_PAYOUTS_PER_BLOCK + 1];
        pending[0] = Some(row);
        Self { first, count: 1, pending }
    }

    /// Called only after court_payout_end_v3 verified the entire ordered
    /// drain. If both endings match, require the union of both runs but
    /// leave the receipt's index unknown. Never assign the bonus to a key.
    pub(super) fn drain(coinbase: &Transaction, count: usize, end: Option<u32>) -> io::Result<Self> {
        if !(1..=PALW_V2_MAX_PAYOUTS_PER_BLOCK).contains(&count) {
            return Err(invalid("native payout count outside the selected block limit"));
        }
        let stop = end.map_or(coinbase.outputs.len(), |n| n as usize);
        let count = count + usize::from(end.is_none());
        let start = stop.checked_sub(count).ok_or_else(|| invalid("native payout range underflow"))?;
        let outputs = coinbase.outputs.get(start..stop).ok_or_else(|| invalid("missing native payout suffix"))?;
        let first = TransactionOutpoint::new(coinbase.id(), u32::try_from(start).map_err(|_| invalid("payout index overflow"))?);
        let mut pending = [None; PALW_V2_MAX_PAYOUTS_PER_BLOCK + 1];
        for (slot, output) in pending.iter_mut().zip(outputs) {
            let payload = p2pkh_mldsa87_payload(&output.script_public_key).ok_or_else(|| invalid("invalid payout script"))?;
            *slot = Some(PalwPayoutV2 { payload, amount: output.value });
        }
        Ok(Self { first, count, pending })
    }

    pub(super) fn transaction(&self) -> BlockHash {
        self.first.transaction_id
    }

    pub(super) fn observe(
        &mut self, daa: u64, removed: bool, point: TransactionOutpoint, coin: &UtxoEntry,
    ) -> Result<(), kaspa_database::prelude::StoreError> {
        use kaspa_database::prelude::StoreError;
        if point.transaction_id != self.transaction() {
            return Ok(());
        }
        let mismatch = || StoreError::DataInconsistency("native payment disagrees with original UTXO change".into());
        if removed {
            return Err(mismatch());
        }
        let Some(offset) = point.index.checked_sub(self.first.index).map(|n| n as usize).filter(|i| *i < self.count) else {
            return Ok(());
        };
        let row = self.pending[offset].ok_or_else(mismatch)?;
        if !coin.is_coinbase || coin.block_daa_score != daa || coin.amount != row.amount
            || p2pkh_mldsa87_payload(&coin.script_public_key) != Some(row.payload)
        {
            return Err(mismatch());
        }
        self.pending[offset] = None;
        Ok(())
    }

    pub(super) fn finish(self) -> io::Result<()> {
        if self.pending.iter().any(Option::is_some) {
            return Err(invalid("accepted payout missing from original UTXO additions"));
        }
        Ok(())
    }
}

// Only the consumed rows matter. A key can be credited again by the very
// same transition. Preserve multiplicity even for identical recipients.
fn matches_drain(entries: &[PalwDeltaEntryV2], outputs: &[TransactionOutput]) -> bool {
    let mut paid = outputs.iter().rev();
    let mut next = None;
    let mut count = 0;
    for entry in entries.iter().rev() {
        let PalwDeltaEntryV2::Payout { key, old: Some(row), new: None } = entry else { continue };
        count += 1;
        if count > PALW_V2_MAX_PAYOUTS_PER_BLOCK || next.is_some_and(|k| key >= k) {
            return false;
        }
        next = Some(key);
        let Some(out) = paid.next() else { return false };
        if out.value != row.amount || out.script_public_key != p2pkh_mldsa87_spk(&row.payload.as_bytes()) {
            return false;
        }
    }
    true
}

fn payout_end(len: usize, full: bool, before_bonus: bool) -> io::Result<Option<u32>> {
    let end = match (full,before_bonus) {
        (true,true) => return Ok(None),
        (true,false) => len,
        (false,true) => len.checked_sub(1).ok_or_else(||invalid("empty payout suffix"))?,
        (false,false) => return Err(invalid("missing native payout suffix")),
    };
    Ok(Some(u32::try_from(end).map_err(|_|invalid("native payout suffix overflow"))?))
}

// Under the historical paying block's split, only a positive inclusion
// bounty to its actual miner may follow the parent queue. When its script
// cannot be checked, no outpoint may be inferred by dropping the tail.
fn court_run_end(
    entries: &[PalwDeltaEntryV2],
    outputs: &[TransactionOutput],
    inclusion_bps: u16,
    pays_miner: impl FnOnce(&TransactionOutput) -> io::Result<bool>,
) -> io::Result<Option<u32>> {
    let full = matches_drain(entries, outputs);
    let before_bonus = if let Some((last, rest)) = outputs.split_last() {
        inclusion_bps != 0 && last.value != 0 && matches_drain(entries, rest) && pays_miner(last)?
    } else {
        false
    };
    payout_end(outputs.len(), full, before_bonus)
}

impl VirtualStateProcessor {
    /// At the award tip the issued UTXO may already be consumed by the
    /// virtual service debit. Open the source against the body first, then
    /// follow the debit chain to the physically installed cash.
    fn check_award_output(&self, state: &PalwChainStateV2, block: &Block, coinbase: &Transaction) -> io::Result<()> {
        use kaspa_consensus_core::{
            palw_model_market_v1::moe2::award_reference::Moe2AwardSource, palw_state_v2::moe3_award::TAG,
            subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
        };
        let params = &self.native_redemption_params_v33;
        if !params.palw_current_protocol_active_at(block.header.daa_score)
            || !self.palw_common_admission_active_at(block.header.daa_score)
            || !block.transactions.iter().any(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && tx.payload.as_slice() == TAG)
        {
            return Ok(());
        }
        let reference = Moe2AwardSource::from_transactions(block.transactions.iter()).map_err(|e| invalid(e.reason()))?.reference;
        let receipt = state.moe3_award_receipt(reference.claim).ok_or_else(|| invalid("missing selected MOE3 award"))?;
        let funding = state.moe3_issued_funding(reference.claim).ok_or_else(|| invalid("missing selected MOE3 funding"))?;
        let burn = params.moe3_market_burn_active(funding.source_daa);
        receipt.check_conservation().map_err(invalid)?;
        if receipt.block != block.hash() || receipt.reservation != reference.reservation || funding.attempt != reference.attempt
            || funding.expiry_close_slot != burn.then_some((reference.close, reference.slot))
            || !state.moe3_award_owns_consumption(reference, receipt.work)?
        {
            return Err(invalid("MOE3 award differs from its selected payment or original ticket"));
        }
        let issued = state.minimal_review_reward_quote(reference.claim, receipt.coinbase)?
            .map_or(receipt.coinbase, |quote| quote.issued_sompi);
        let script = state.moe3_source_script(self.genesis.hash, reference, burn);
        if moe3_debits::award_output(coinbase, &script, issued).map_err(invalid)? != (funding.outpoint, funding.output_value) {
            return Err(invalid("MOE3 issued funding differs from the actual selected coinbase"));
        }
        Ok(())
    }

    pub(in crate::pipeline::virtual_processor) fn check_selected_payouts_v1(
        &self, sink: BlockHash, state: Option<&PalwChainStateV2>, table: &DbUtxoSetStore, view: &VirtualState,
    ) -> io::Result<()> {
        if sink == self.genesis.hash || self.palw_state_params_v2.is_none() {
            return Ok(());
        }
        let header = self.headers_store.get_header(sink).map_err(reader_store_io_error)?;
        let body = self.block_transactions_store.get(sink).map_err(reader_store_io_error)?;
        let block = Block::from_arcs(header, body);
        kaspa_consensus_core::palw_tb1::verify_accepted_body(&block, sink).map_err(|error| match error {
            NativeDecodeErrorV1::Decode(()) => invalid("payout coinbase body differs from selected header"),
            NativeDecodeErrorV1::Resource(why) => io::Error::new(io::ErrorKind::WouldBlock, why),
        })?;
        let coinbase = block.transactions.first().ok_or_else(|| invalid("selected payout coinbase missing"))?;
        // Batch writers can populate the hot cache before the durable write.
        // This reader shares the locked table's DB and prefix only.
        let installed = table.clone_with_new_cache(CachePolicy::Empty);
        let imported;
        let selected: &PalwChainStateV2 = if let Some(state) = state { state } else {
            let params = self.palw_state_params_v2.as_ref().ok_or_else(|| unavailable("native state inactive"))?;
            let store = self.palw_state_v2_store.try_read().ok_or_else(|| unavailable("payout state is changing"))?;
            let (point, owner) = store.load_tip_cached(params).map_err(reader_store_io_error)?
                .ok_or_else(|| unavailable("import lacks the matching payment state"))?;
            if point != sink { return Err(invalid("import payout point differs from selected sink")); }
            imported = owner;
            &*imported
        };
        if selected.last_point().map(|p| (p.block, p.daa_score)) != Some((sink, block.header.daa_score)) {
            return Err(invalid("restored payment state differs from the selected header"));
        }
        self.check_external_settlement_v1(selected, &installed, Some(view))?;
        self.check_award_output(selected, &block, coinbase)?;
        let service = selected.moe3_due_service_debit().map_err(invalid)?;
        if service.is_some_and(|d| d.outpoint.transaction_id != coinbase.id()) {
            return Err(invalid("MOE3 service debit is not from the selected award coinbase"));
        }
        let reserves = selected.moe3_due_reserve_debits().map_err(invalid)?;
        let burn = selected.moe3_due_market_burn(view.daa_score).map_err(invalid)?;
        let debits = moe3_debits::ordered(service, &reserves, burn, view.daa_score).map_err(invalid)?
            .collect::<SmallVec<[Debit; 4]>>();
        if debits.iter().any(|row| !self.native_redemption_params_v33.moe3_market_burn_active(row.source_daa)) {
            return Err(invalid("MOE3 debit predates its original issuance boundary"));
        }
        check_acceptance(coinbase, view, self.genesis.hash, &debits, |point, expected| {
            Ok(UtxoSetStoreReader::get(&installed, point).optional().map_err(reader_store_io_error)?.as_deref() == expected)
        })?;

        // A pruning checkpoint imports state, not a synthetic payment journal.
        // Its coinbase acceptance above is still mandatory. For retained tips
        // also open the ordered drain against the actual, authenticated body.
        let Some(state) = state else { return Ok(()) };
        self.check_payout_drain_v1(state, &block, coinbase)
    }

    /// Queue, body and exact acceptance are checked by the caller on
    /// one publication. Reopen the original UTXO addition, never the
    /// current unspent set or the virtual child's provisional DAA.
    pub(crate) fn check_market_credit_v1(
        &self,
        tip: BlockHash,
        payment: BlockHash,
        credit: kaspa_consensus_core::palw_autonomous_income::credit::PaymentAcceptance,
        point: TransactionOutpoint,
        row: kaspa_consensus_core::palw_state_v2::PalwPayoutV2,
    ) -> io::Result<()> {
        use kaspa_database::prelude::StoreError;
        self.gc2_checked_history_read_v1(|| {
            let params = &self.native_redemption_params_v33;
            let limits = params.palw_tx_profile_at(credit.utxo_daa).ok_or(io::ErrorKind::Unsupported)?.market;
            let profile = params.isolated_gc2_profile_at(credit.utxo_daa).ok_or(io::ErrorKind::Unsupported)?;
            if !limits.valid() || row.amount == 0 {
                return Err(invalid("invalid market credit or replay limits"));
            }
            let link = self.gc2_accepted_link_inner_checked_v1(credit.block)?;
            if link.parent() != payment || link.profile() != profile.id()
                || !self.gc2_is_chain_ancestor_inner_checked_v1(credit.block, tip)?
            {
                return Err(invalid("market credit is not on the paying branch"));
            }
            let outputs = PayoutAdditions::single(point, row);
            let maximum = limits.max_io_bytes.min(limits.max_ram_bytes / 2);
            let start = std::time::Instant::now();
            let expired = || start.elapsed() > std::time::Duration::from_millis(limits.max_replay_millis);
            let mut remaining = limits.max_replay_ops;
            self.reopen_debits_v3(
                link, credit.utxo_daa, Some(maximum), outputs,
                |seen, removed, at, coin| {
                    if remaining == 0 || expired() {
                        return Err(StoreError::LocalResourceUnavailable("market UTXO replay budget exhausted".into()));
                    }
                    remaining -= 1;
                    seen.observe(credit.utxo_daa, removed, at, &coin)
                },
                |seen| {
                    if expired() {
                        return Err(unavailable("market UTXO replay timed out"));
                    }
                    seen.finish()
                },
            )
        })
    }

    /// The served point has no synthetic virtual child. Check the award,
    /// issuance and payout *instructions* against that point's own body.
    /// A payment already spent later cannot be checked against today's UTXOs.
    pub(in crate::pipeline::virtual_processor) fn check_served_payouts_v1(
        &self, point: BlockHash, state: &PalwChainStateV2,
    ) -> io::Result<()> {
        if point == self.genesis.hash {
            return Ok(());
        }
        self.check_payout_body_v1(point, state, None).map(|_| ())
    }

    pub(in crate::pipeline::virtual_processor) fn check_payout_body_v1(
        &self, point: BlockHash, state: &PalwChainStateV2,
        reviewed: Option<&[PalwDeltaEntryV2]>,
    ) -> io::Result<BlockHash> {
        let block = self.restored_body_v1(point)?;
        if state.last_point().map(|p| (p.block, p.daa_score, p.blue_score))
            != Some((point, block.header.daa_score, block.header.blue_score))
        {
            return Err(invalid("served payout does not match the selected point"));
        }
        let coinbase = block.transactions.first().ok_or_else(|| invalid("served payout coinbase missing"))?;
        self.check_award_output(state, &block, coinbase)?;
        if state.moe3_due_service_debit().map_err(invalid)?.is_some_and(|d| d.outpoint.transaction_id != coinbase.id()) {
            return Err(invalid("served service debit differs from its award coinbase"));
        }
        if let Some(entries) = reviewed {
            if !coinbase.is_coinbase() || !coinbase.id_is_current() {
                return Err(invalid("independent paid history lacks an authenticated coinbase"));
            }
            self.check_retained_drain_v1(state, entries, &block, coinbase)?;
        } else {
            self.check_payout_drain_v1(state, &block, coinbase)?;
        }
        Ok(coinbase.id())
    }

    fn check_payout_drain_v1(&self, state: &PalwChainStateV2, block: &Block, coinbase: &Transaction) -> io::Result<()> {
        let sink = block.hash();
        let store = self.palw_state_v2_store.try_read().ok_or_else(|| unavailable("payout journal is changing"))?;
        let Some((root, delta)) = store.delta_of_retained_v1(sink).optional().map_err(reader_store_io_error)? else {
            return if store.pruning_snapshot_key().map_err(reader_store_io_error)? == Some((sink, state.state_root())) {
                Ok(())
            } else {
                Err(unavailable("selected payout journal and matching pruning snapshot are absent"))
            };
        };
        drop(store);
        if root != state.state_root() || state.last_point() != Some(&delta.point) || delta.point.block != sink {
            return Err(invalid("payout journal belongs to another selected native state"));
        }
        self.check_retained_drain_v1(state, &delta.entries, block, coinbase)
    }

    // Keep the same authenticated child on both sides. The award's
    // progress key is absent from the coinbase itself. The journal joins
    // the physical output in queue order to this child's income receipt.
    fn check_retained_drain_v1(
        &self, state: &PalwChainStateV2, entries: &[PalwDeltaEntryV2], block: &Block, coinbase: &Transaction,
    ) -> io::Result<()> {
        self.check_ordered_outputs_v1(entries, block, coinbase)?;
        if let Some(params) = self.palw_state_params_v2.as_ref() {
            state.check_restored_reporter_drain_v1(params, entries).map_err(super::bmr1_restore::state_error)?;
        }
        Ok(())
    }

    /// Return the exclusive end of the native payout run only when
    /// unambiguous. The possible bonus is never a second payment.
    pub(super) fn court_payout_end_v3(&self, entries: &[PalwDeltaEntryV2], block: &Block, coinbase: &Transaction) -> io::Result<Option<u32>> {
        let _script = reserve_native_requests_v1(2 * 69).map_err(|e| io::Error::new(io::ErrorKind::WouldBlock, e))?;
        let bps = self.fee_split_at(block.header.daa_score).map_or(0, |split| split.subsidy_worker_inclusion_bps);
        court_run_end(entries, &coinbase.outputs, bps, |last| self.payout_to_miner(coinbase, last))
    }

    fn payout_to_miner(&self, coinbase: &Transaction, last: &TransactionOutput) -> io::Result<bool> {
        let _payload = self.coinbase_manager.reserve_coinbase_payload_decode_v2(&coinbase.payload)
            .map_err(|error| match error {
                NativeDecodeErrorV1::Resource(why) => io::Error::new(io::ErrorKind::WouldBlock, why),
                NativeDecodeErrorV1::Decode(_) => invalid("payout coinbase payload malformed"),
            })?;
        let data = self.coinbase_manager.deserialize_coinbase_payload(&coinbase.payload)
            .map_err(|_| invalid("payout coinbase miner missing"))?;
        Ok(last.script_public_key == data.miner_data.script_public_key)
    }

    pub(super) fn check_ordered_outputs_v1(&self, entries: &[PalwDeltaEntryV2], block: &Block, coinbase: &Transaction) -> io::Result<()> {
        if !entries.iter().any(|e| matches!(e, PalwDeltaEntryV2::Payout { old: Some(_), new: None, .. })) {
            return Ok(());
        }
        let _script = reserve_native_requests_v1(2 * 69).map_err(|e| io::Error::new(io::ErrorKind::WouldBlock, e))?;
        if matches_drain(entries, &coinbase.outputs) {
            return Ok(());
        }
        // The only output after the ordered native run can be the includer's
        // bounty, paid to this miner. Full pricing is checked at acceptance.
        if self.fee_split_at(block.header.daa_score).is_some_and(|s| s.subsidy_worker_inclusion_bps != 0)
            && let Some((last, rest)) = coinbase.outputs.split_last()
            && last.value > 0
        {
            if self.payout_to_miner(coinbase, last)? && matches_drain(entries, rest) {
                return Ok(());
            }
        }
        Err(invalid("selected payout queue drain differs from the accepted coinbase"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        constants::TX_VERSION, subnets::SUBNETWORK_ID_COINBASE, tx::ValidatedTransaction,
    };

    fn output(owner: u64, value: u64) -> TransactionOutput {
        TransactionOutput::new(value, p2pkh_mldsa87_spk(&BlockHash::from_u64_word(owner).as_bytes()))
    }

    fn paid() -> Transaction {
        Transaction::new(TX_VERSION, vec![], vec![output(7, 23), output(7, 23)], 0, SUBNETWORK_ID_COINBASE, 0, vec![1])
    }

    fn accept(tx: &Transaction, daa_score: u64) -> VirtualState {
        let mut view = VirtualState { daa_score, accepted_tx_ids: vec![tx.id()], ..Default::default() };
        view.utxo_diff.add_transaction(&ValidatedTransaction::new_coinbase(tx), daa_score).unwrap();
        view
    }

    #[test]
    fn two_matching_coinbase_suffixes_do_not_identify_a_unique_court_outpoint() {
        let row = PalwPayoutV2 { payload: BlockHash::from_u64_word(7), amount: 23 };
        let entries = [PalwDeltaEntryV2::Payout { key: BlockHash::from_u64_word(1), old: Some(row), new: None }];
        let mut outputs = paid().outputs;
        let end = |v: &[TransactionOutput]| payout_end(v.len(),matches_drain(&entries,v),matches_drain(&entries,&v[..v.len()-1]));
        assert_eq!(end(&outputs).unwrap(),None);
        outputs[1].value += 1;
        assert_eq!(end(&outputs).unwrap(),Some(1));
        outputs.reverse();
        assert_eq!(end(&outputs).unwrap(),Some(2));
        outputs[1].value += 1;
        assert!(end(&outputs).is_err());
    }

    #[test]
    fn court_coinbase_suffix_needs_a_possible_inclusion_bounty_to_its_miner() {
        let row = PalwPayoutV2 { payload: BlockHash::from_u64_word(7), amount: 23 };
        let entries = [PalwDeltaEntryV2::Payout { key: BlockHash::from_u64_word(1), old: Some(row), new: None }];
        let mut outputs = paid().outputs;
        let miner = |last: &TransactionOutput| Ok(last.script_public_key == output(8, 1).script_public_key);
        // A duplicate ordinary worker output cannot move the queue run
        // when no bounty exists or the miner uses another address.
        assert_eq!(court_run_end(&entries, &outputs, 0, |_| panic!("no pool")).unwrap(), Some(2));
        assert_eq!(court_run_end(&entries, &outputs, 800, miner).unwrap(), Some(2));
        assert_eq!(court_run_end(&entries, &outputs, 800, |_| Ok(true)).unwrap(), None);
        let missing = court_run_end(&entries, &outputs, 800, |_| Err(unavailable("miner missing"))).unwrap_err();
        assert_eq!(missing.kind(), io::ErrorKind::WouldBlock);
        outputs[1] = output(8, 4);
        assert_eq!(court_run_end(&entries, &outputs, 800, miner).unwrap(), Some(1));
        assert!(court_run_end(&entries, &outputs, 0, miner).is_err());
        assert!(court_run_end(&entries, &outputs, 800, |_| Ok(false)).is_err());
    }

    #[test]
    fn payout_restore_uses_ordered_drain_not_later_credit_or_one_identical_output() {
        let row = PalwPayoutV2 { payload: BlockHash::from_u64_word(7), amount: 23 };
        let key = BlockHash::from_u64_word(1);
        let mut entries = vec![
            PalwDeltaEntryV2::Payout { key, old: Some(row), new: None },
            PalwDeltaEntryV2::Payout { key: BlockHash::from_u64_word(2), old: Some(row), new: None },
            PalwDeltaEntryV2::Payout { key, old: None, new: Some(PalwPayoutV2 { amount: 97, ..row }) },
        ];
        let tx = paid();
        assert!(matches_drain(&entries, &tx.outputs));
        assert!(!matches_drain(&entries, &tx.outputs[1..]));
        assert!(!matches_drain(&entries, &[output(7, 23), output(7, 97)]));
        assert!(!matches_drain(&entries, &[output(8, 23), output(7, 23)]));
        entries.swap(0, 1);
        assert!(!matches_drain(&entries, &tx.outputs));
    }

    #[test]
    fn selected_reporter_parts_need_their_own_coinbase_ranks_and_accepted_utxos() {
        let part = |id, amount| PalwDeltaEntryV2::Payout {
            key: BlockHash::from_u64_word(id),
            old: Some(PalwPayoutV2 { payload: BlockHash::from_u64_word(21), amount }),
            new: None,
        };
        let entries = [part(1, 15), part(2, 25)];
        let pay = |outputs| Transaction::new(TX_VERSION, vec![], outputs, 0, SUBNETWORK_ID_COINBASE, 0, vec![1]);
        let tx = pay(vec![output(7, 5), output(21, 15), output(21, 25)]);
        let selected = accept(&tx, 31);
        let check = |tx: &Transaction, view: &VirtualState| -> io::Result<()> {
            court_run_end(&entries, &tx.outputs, 0, |_| panic!("no bounty"))?;
            check_acceptance(tx, view, BlockHash::default(), &[], |point, coin| Ok(view.utxo_diff.add.get(point) == coin))
        };
        check(&tx, &selected).unwrap();
        for other in [
            pay(vec![output(7, 5), output(21, 40)]),
            pay(vec![output(7, 5), output(21, 25), output(21, 15)]),
            pay(vec![output(7, 5), output(21, 15), output(22, 25)]),
        ] {
            assert!(check(&other, &accept(&other, 31)).is_err());
        }
        let fork = pay(vec![output(8, 5), output(21, 15), output(21, 25)]);
        assert!(check(&fork, &selected).is_err());
        check(&fork, &accept(&fork, 31)).unwrap();
    }

    #[test]
    fn historical_market_credit_is_the_ranked_addition_at_the_accepting_daa() {
        let tx = paid();
        let old = accept(&tx, 28);
        let replacement = accept(&tx, 34);
        let target = TransactionOutpoint::new(tx.id(), 1);
        let sibling = TransactionOutpoint::new(tx.id(), 0);
        let expected = &old.utxo_diff.add[&target];
        let single = || PayoutAdditions::single(target, PalwPayoutV2 { payload: BlockHash::from_u64_word(7), amount: 23 });
        let mut outputs = single();
        // The same script and amount at a different rank cannot prove this sale.
        outputs.observe(28, false, sibling, &old.utxo_diff.add[&sibling]).unwrap();
        assert!(outputs.finish().is_err());
        let mut outputs = single();
        assert!(outputs.observe(28, false, target, &replacement.utxo_diff.add[&target]).is_err());
        assert!(outputs.observe(28, true, sibling, expected).is_err());
        for wrong in [
            UtxoEntry { is_coinbase: false, ..expected.clone() },
            UtxoEntry { amount: 24, ..expected.clone() },
            UtxoEntry { script_public_key: output(8, 23).script_public_key, ..expected.clone() },
        ] {
            assert!(outputs.observe(28, false, target, &wrong).is_err());
        }
        outputs.observe(28, false, target, expected).unwrap();
        assert!(outputs.observe(28, false, target, expected).is_err());
        let mut fresh = single();
        fresh.observe(34, false, target, &replacement.utxo_diff.add[&target]).unwrap();
        fresh.finish().unwrap();
    }

    #[test]
    fn court_payouts_check_each_accepted_rank_once_even_when_the_bounty_is_indistinguishable() {
        let tx = paid();
        let child = accept(&tx, 27);
        let at = |i| TransactionOutpoint::new(tx.id(), i);
        let observe = |out: &mut PayoutAdditions, index| out.observe(27, false, at(index), &child.utxo_diff.add[&at(index)]);
        for (count, end) in [(2, Some(2)), (1, None)] {
            let mut incomplete = PayoutAdditions::drain(&tx, count, end).unwrap();
            observe(&mut incomplete, 1).unwrap();
            assert!(observe(&mut incomplete, 1).is_err());
            assert!(incomplete.finish().is_err());
            let mut complete = PayoutAdditions::drain(&tx, count, end).unwrap();
            observe(&mut complete, 1).unwrap();
            observe(&mut complete, 0).unwrap();
            complete.finish().unwrap();
        }
        let mut before_bounty = PayoutAdditions::drain(&tx, 1, Some(1)).unwrap();
        observe(&mut before_bounty, 1).unwrap();
        assert!(before_bounty.finish().is_err());
        assert!(PayoutAdditions::drain(&tx, 2, None).is_err());
        assert!(PayoutAdditions::drain(&tx, 0, Some(1)).is_err());
    }

    #[test]
    fn payout_restore_reaccepts_at_new_child_daa_only_after_undo() {
        let tx = paid();
        let old = accept(&tx, 28);
        let new = accept(&tx, 34);
        let old_table = &old.utxo_diff.add;
        check_acceptance(&tx, &old, BlockHash::default(), &[], |p, e| Ok(old_table.get(p) == e)).unwrap();
        assert!(check_acceptance(&tx, &new, BlockHash::default(), &[], |p, e| Ok(old_table.get(p) == e)).is_err());
        let undo = old.utxo_diff.with_diff(&old.utxo_diff.as_reversed()).unwrap();
        assert!(undo.add.is_empty() && undo.remove.is_empty());
        let restored = undo.with_diff(&new.utxo_diff).unwrap();
        check_acceptance(&tx, &new, BlockHash::default(), &[], |p, e| Ok(restored.add.get(p) == e)).unwrap();
        let mut duplicate = new.clone();
        duplicate.accepted_tx_ids.push(tx.id());
        assert!(check_acceptance(&tx, &duplicate, BlockHash::default(), &[], |_, _| Ok(true)).is_err());
        let mut overwritten = new;
        overwritten.utxo_diff.remove = old_table.clone();
        assert!(check_acceptance(&tx, &overwritten, BlockHash::default(), &[], |_, _| Ok(true)).is_err());
    }

    #[test]
    fn payout_restore_rejects_incomplete_install_and_joint_diff_table_corruption() {
        let tx = paid();
        let view = accept(&tx, 31);
        let point = TransactionOutpoint::new(tx.id(), 1);
        assert!(check_acceptance(&tx, &view, BlockHash::default(), &[], |p, _| Ok(*p != point)).is_err());
        let reason = check_acceptance(&tx, &view, BlockHash::default(), &[], |_, _| Err(unavailable("read failed"))).unwrap_err();
        assert_eq!(reason.kind(), io::ErrorKind::WouldBlock);
        for field in 0..4 {
            let mut bad = view.clone();
            let entry = bad.utxo_diff.add.get_mut(&point).unwrap();
            match field {
                0 => entry.block_daa_score -= 1,
                1 => entry.is_coinbase = false,
                2 => entry.amount += 1,
                _ => entry.script_public_key = output(8, 23).script_public_key,
            }
            assert!(check_acceptance(&tx, &bad, BlockHash::default(), &[], |_, _| Ok(true)).is_err());
        }
        let mut stale = tx.clone();
        stale.outputs[0].value += 1;
        assert!(check_acceptance(&stale, &view, BlockHash::default(), &[], |_, _| Ok(true)).is_err());
    }
}

#[cfg(test)]
mod issuance_tests {
    use super::*;
    use kaspa_consensus_core::{
        constants::TX_VERSION, palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
        palw_state_v2::moe3_award::{market_expiry::{MarketBurn, ReserveDebit, ServiceDebit}, source_script},
        subnets::SUBNETWORK_ID_COINBASE, tx::ValidatedTransaction,
    };

    fn reference() -> Moe2AwardReference {
        let h = BlockHash::from_u64_word;
        Moe2AwardReference { claim: h(1), close: h(2), slot: 1, attempt: [3; 32], reservation: h(4) }
    }

    fn payment(value: u64) -> Transaction {
        let script = source_script(BlockHash::default(), reference(), true);
        Transaction::new(TX_VERSION, vec![], vec![TransactionOutput::new(value, script)], 0, SUBNETWORK_ID_COINBASE, 0, vec![1])
    }

    #[test]
    fn mdc24_coinbase_opens_actual_issuance_without_reissuing_fees_or_unused_panel() {
        let tx = payment(99);
        let script = tx.outputs[0].script_public_key.clone();
        let point = TransactionOutpoint::new(tx.id(), 0);
        // Nominal 100, unissued 5, fees 4. Native funding stores the gross output.
        assert_eq!(moe3_debits::award_output(&tx, &script, 95), Ok((point, 99)));
        assert!(moe3_debits::award_output(&tx, &script, 100).is_err());
        let mut ambiguous = tx.clone();
        ambiguous.outputs.push(tx.outputs[0].clone());
        ambiguous.finalize();
        assert!(moe3_debits::award_output(&ambiguous, &script, 95).is_err());
    }

    #[test]
    fn mdc24_restored_award_spends_service_then_market_once_in_same_acceptance() {
        let tx = payment(110);
        let point = TransactionOutpoint::new(tx.id(), 0);
        let service = ServiceDebit { reference: reference(), outpoint: point, source_daa: 29, input_sompi: 110, service_sompi: 10 };
        let (middle, input_sompi) = service.market_input().unwrap();
        let reserve = ReserveDebit { reference: reference(), source_daa: 29, outpoint: middle, input_sompi, reserve_sompi: 90 };
        let (last, fee) = reserve.remainder_output().unwrap();
        assert_eq!(fee, 10);
        let debits = moe3_debits::ordered(Some(service), &[reserve], None, 31).unwrap().collect::<Vec<_>>();
        let mut view = VirtualState { daa_score: 31, accepted_tx_ids: vec![tx.id()], ..Default::default() };
        view.utxo_diff.add_transaction(&ValidatedTransaction::new_coinbase(&tx), 31).unwrap();
        for debit in &debits {
            let input = view.utxo_diff.add[&debit.input].clone();
            view.utxo_diff.remove_utxo(&debit.input, &input).unwrap();
            let (key, amount) = debit.change.unwrap();
            view.utxo_diff.add_utxo(key, UtxoEntry { amount, ..input }).unwrap();
        }
        assert!(view.utxo_diff.remove.is_empty());
        assert_eq!(view.utxo_diff.add.len(), 1);
        let mut table = view.utxo_diff.add.clone();
        let check = |db: &kaspa_consensus_core::utxo::utxo_collection::UtxoCollection, rows: &[Debit]| {
            check_acceptance(&tx, &view, BlockHash::default(), rows, |p, entry| Ok(db.get(p) == entry))
        };
        check(&table, &debits).unwrap();
        assert!(check(&table, &debits[..1]).is_err());
        assert!(check(&table, &[debits[0], debits[0], debits[1]]).is_err());
        for id in [middle, point] {
            table.insert(id, table[&last].clone());
            assert!(check(&table, &debits).is_err());
            table.remove(&id);
        }
        table.get_mut(&last).unwrap().block_daa_score -= 1;
        assert!(check(&table, &debits).is_err());
        let undo = view.utxo_diff.with_diff(&view.utxo_diff.as_reversed()).unwrap();
        assert!(undo.add.is_empty() && undo.remove.is_empty());
    }

    #[test]
    fn mdc24_restored_previous_expiry_keeps_birth_daa_and_original_deadline() {
        let tx = payment(15);
        let old = payment(97);
        let prior = TransactionOutpoint::new(old.id(), 0);
        let burn = MarketBurn {
            claim: reference().claim, reference: reference(), source_daa: 19, outpoint: prior,
            input_sompi: 97, burned_sompi: 90, deadline: 30,
        };
        assert!(moe3_debits::ordered(None, &[], Some(burn), 30).is_err());
        let debits = moe3_debits::ordered(None, &[], Some(burn), 31).unwrap().collect::<Vec<_>>();
        let mut view = VirtualState { daa_score: 31, accepted_tx_ids: vec![tx.id()], ..Default::default() };
        view.utxo_diff.add_transaction(&ValidatedTransaction::new_coinbase(&tx), 31).unwrap();
        let entry = UtxoEntry::new(97, old.outputs[0].script_public_key.clone(), 21, true);
        view.utxo_diff.remove_utxo(&prior, &entry).unwrap();
        let (point, amount) = burn.remainder_output().unwrap();
        view.utxo_diff.add_utxo(point, UtxoEntry { amount, ..entry }).unwrap();
        let check = |v: &VirtualState| check_acceptance(&tx, v, BlockHash::default(), &debits, |p, e| Ok(v.utxo_diff.add.get(p) == e));
        check(&view).unwrap();
        view.utxo_diff.add.get_mut(&point).unwrap().block_daa_score = 31;
        assert!(check(&view).is_err());
    }
}
