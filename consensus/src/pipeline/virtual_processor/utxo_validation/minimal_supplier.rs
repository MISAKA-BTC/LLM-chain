//! A selected reply has already rolled its two funding locks forward.
//! Only acceptance of both original transactions may realize that roll.
//! Neither a fee exception nor a later merge can substitute for either leg.
use super::*;
use crate::errors::RuleError;
use kaspa_consensus_core::{mldsa87_primitives::p2pkh_mldsa87_payload, palw_tb1::panel_material::MaterialPayment};
use std::collections::HashSet;

impl<'a> BondSpendFilter<'a> {
    pub(super) fn with_supplier_locks(mut self, locks: &'a HashSet<TransactionOutpoint>) -> Self {
        self.minimal_supplier_locks = (!locks.is_empty()).then_some(locks);
        self
    }

    pub(super) fn supplier_refusal(&self, tx: &Transaction) -> Option<TransactionOutpoint> {
        let held = self.minimal_supplier_locks?;
        tx.inputs.iter().map(|input| input.previous_outpoint).find(|point| held.contains(point))
    }
}

impl VirtualStateProcessor {
    pub(super) fn check_minimal_supplier(
        &self,
        ctx: &UtxoProcessingContext<'_>,
        state: Option<&PalwChainStateV2>,
        parent_view: &impl UtxoView,
        daa: u64,
        virtual_tip: bool,
    ) -> BlockProcessResult<()> {
        if ctx.minimal_supplier_locks.is_empty() {
            return Ok(());
        }
        let missing = || LocalNativeStateContextUnavailable(PalwSourceBootstrapContextFaultV1::HistoryUnavailable);
        if ctx.gc2_order().is_none()
            || ctx.minimal_supplier_virtual != virtual_tip
            || !self.native_redemption_params_v33.enforces_minimal_supplier_custody()
        {
            return Err(missing());
        }
        let invalid = |why: &str| RuleError::InvalidGc2Header(format!("Minimal Court supplier: {why}"));
        if ctx.mergeset_diff.remove.keys().any(|point| ctx.minimal_supplier_locks.contains(point)) {
            return Err(invalid("reserved coin removed"));
        }
        let state = state.ok_or_else(missing)?;
        let parent = ctx.selected_parent();
        let Some(paid) = state.minimal_supplier_reply_at_tip(parent).map_err(|_| missing())? else {
            return Ok(());
        };
        // Reopen only a paid parent. Its signatures and authorized prices
        // were checked at admission. Do not charge or validate them again.
        let body = self.funding_body(parent).map_err(LocalNativeCapacityUnavailable)?;
        let parent_daa = state.last_point().ok_or_else(missing)?.daa_score;
        reconcile(ctx, paid, &body, parent_daa, daa, virtual_tip, parent_view).map_err(invalid)
    }
}

fn reconcile(
    ctx: &UtxoProcessingContext<'_>,
    paid: [MaterialPayment; 2],
    body: &[Transaction],
    parent_daa: u64,
    daa: u64,
    virtual_tip: bool,
    parent_view: &impl UtxoView,
) -> Result<(), &'static str> {
    let Some((first, others)) = ctx.mergeset_acceptance_data.split_first() else {
        return Err("missing selected parent");
    };
    if first.block_hash != ctx.selected_parent() || paid[0].transaction == paid[1].transaction || paid[0].input == paid[1].input {
        return Err("wrong selected parent or repeated leg");
    }
    let pending = virtual_tip && !ctx.accepted_tx_ids.iter().any(|id| paid.iter().any(|leg| leg.transaction == *id));
    let diff = &ctx.mergeset_diff;
    for leg in paid {
        let change = TransactionOutpoint::new(leg.transaction, 0);
        let mut occurrences = body.iter().enumerate().filter(|(_, tx)| tx.id() == leg.transaction);
        let Some((index, tx)) = occurrences.next() else { return Err("missing original transaction") };
        if index == 0
            || occurrences.next().is_some()
            || !ctx.minimal_supplier_locks.contains(&change)
            || ctx.minimal_supplier_locks.contains(&leg.input)
            || diff.add.contains_key(&leg.input)
            || diff.remove.contains_key(&change)
        {
            return Err("invalid original or lock transition");
        }
        let mut accepted = first
            .accepted_transactions
            .iter()
            .filter(|entry| entry.transaction_id == leg.transaction || entry.index_within_block as usize == index);
        let actual = accepted.next().map(|entry| (entry.transaction_id, entry.index_within_block as usize));
        if actual != (!pending).then_some((leg.transaction, index))
            || accepted.next().is_some()
            || others.iter().any(|group| group.accepted_transactions.iter().any(|entry| entry.transaction_id == leg.transaction))
            || ctx.accepted_tx_ids.iter().filter(|&&id| id == leg.transaction).count() != usize::from(!pending)
        {
            return Err("reply and reference must occupy their original positions together");
        }
        let ([source], [output]) = (tx.inputs.as_slice(), tx.outputs.as_slice()) else { return Err("wrong payment shape") };
        let pending_coin;
        let input = if pending {
            if diff.remove.contains_key(&leg.input) || diff.add.contains_key(&change) {
                return Err("unaccepted virtual payment moved funds");
            }
            pending_coin = parent_view.get(&leg.input).ok_or("missing pending supplier input")?;
            &pending_coin
        } else {
            let created = diff.add.get(&change).ok_or("missing supplier change")?;
            if created.is_coinbase
                || created.block_daa_score != daa
                || created.script_public_key != output.script_public_key
                || created.amount != output.value
            {
                return Err("supplier change differs from the original output");
            }
            diff.remove.get(&leg.input).ok_or("missing supplier debit")?
        };
        if source.previous_outpoint != leg.input
            || input.is_coinbase
            || input.block_daa_score > parent_daa
            || p2pkh_mldsa87_payload(&input.script_public_key) != Some(leg.payer)
            || input.script_public_key != output.script_public_key
            || output.value == 0
            || input.amount.checked_sub(leg.fee) != Some(output.value)
        {
            return Err("supplier debit differs from recorded funding");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{mldsa87_primitives::p2pkh_mldsa87_spk, tx::TransactionInput};

    fn h(n: u64) -> BlockHash {
        BlockHash::from_u64_word(n)
    }

    fn fixture<'a>(raw: &'a GhostdagData) -> (UtxoProcessingContext<'a>, [MaterialPayment; 2], Vec<Transaction>) {
        let mut ctx = UtxoProcessingContext::new(raw.into(), MuHash::new());
        let script = p2pkh_mldsa87_spk(&h(7).as_bytes());
        let mut body = Vec::new();
        let mut accepted = Vec::new();
        for i in 0..3u32 {
            let point = TransactionOutpoint::new(h(10), i);
            let tx = Transaction::new(
                0,
                vec![TransactionInput::new(point, vec![], 0, 1)],
                vec![TransactionOutput::new(15, script.clone())],
                0,
                SUBNETWORK_ID_PALW_LIFECYCLE,
                0,
                i.to_be_bytes().to_vec(),
            );
            if i != 0 {
                let change = TransactionOutpoint::new(tx.id(), 0);
                ctx.minimal_supplier_locks.insert(change);
                ctx.mergeset_diff.remove.insert(point, UtxoEntry::new(18, script.clone(), 6, false));
                ctx.mergeset_diff.add.insert(change, UtxoEntry::new(15, script.clone(), 9, false));
            }
            ctx.accepted_tx_ids.push(tx.id());
            accepted.push(AcceptedTxEntry { transaction_id: tx.id(), index_within_block: i });
            body.push(tx);
        }
        ctx.mergeset_acceptance_data
            .push(MergesetBlockAcceptanceData { block_hash: raw.selected_parent, accepted_transactions: accepted });
        // Logical payment order need not equal the physical body order.
        let paid = [2usize, 1].map(|i| MaterialPayment {
            transaction: body[i].id(),
            input: body[i].inputs[0].previous_outpoint,
            payer: h(7),
            fee: 3,
        });
        (ctx, paid, body)
    }

    #[test]
    fn minimal_supplier_lock_precedes_native_fee_exceptions_on_every_input() {
        let raw = GhostdagData::new_with_selected_parent(h(1), 1);
        let (ctx, _, body) = fixture(&raw);
        let base = BondSpendFilter::palw_only_for_tests(9, &ctx.palw_v2_locked_bonds, &ctx.palw_v2_bond_burns);
        assert!(!base.has_restrictions());
        let filter = BondSpendFilter { tb1_fees: Some(&ctx.tb1_fees), ..base.with_supplier_locks(&ctx.minimal_supplier_locks) };
        assert!(filter.has_restrictions());
        for tx in &body[1..] {
            assert_eq!(filter.supplier_refusal(tx), None);
            let point = TransactionOutpoint::new(tx.id(), 0);
            let mut later = tx.clone();
            later.inputs.push(TransactionInput::new(point, vec![], 0, 1));
            later.finalize();
            assert_eq!(filter.supplier_refusal(&later), Some(point));
            assert_eq!(base.supplier_refusal(&later), None);
        }
    }

    #[test]
    fn minimal_supplier_requires_both_original_positions_in_the_selected_parent() {
        let raw = GhostdagData::new_with_selected_parent(h(1), 1);
        let (mut ctx, paid, body) = fixture(&raw);
        assert_eq!(reconcile(&ctx, paid, &body, 8, 9, false, &ctx.mergeset_diff.remove), Ok(()));
        ctx.mergeset_acceptance_data[0].accepted_transactions[1].index_within_block = 2;
        assert!(reconcile(&ctx, paid, &body, 8, 9, false, &ctx.mergeset_diff.remove).is_err());
        ctx.mergeset_acceptance_data[0].accepted_transactions[1].index_within_block = 1;
        let reply = ctx.mergeset_acceptance_data[0].accepted_transactions.pop().unwrap();
        assert!(reconcile(&ctx, paid, &body, 8, 9, false, &ctx.mergeset_diff.remove).is_err());
        ctx.mergeset_acceptance_data
            .push(MergesetBlockAcceptanceData { block_hash: h(4), accepted_transactions: vec![reply.clone()] });
        assert!(reconcile(&ctx, paid, &body, 8, 9, false, &ctx.mergeset_diff.remove).is_err());
        ctx.mergeset_acceptance_data[0].accepted_transactions.push(reply);
        assert!(reconcile(&ctx, paid, &body, 8, 9, false, &ctx.mergeset_diff.remove).is_err());
    }

    #[test]
    fn minimal_supplier_requires_exact_debits_and_held_change_after_replay() {
        let raw = GhostdagData::new_with_selected_parent(h(1), 1);
        for i in 0..2 {
            let (mut ctx, paid, body) = fixture(&raw);
            let point = paid[i].input;
            let out = TransactionOutpoint::new(paid[i].transaction, 0);
            let check = |ctx: &UtxoProcessingContext<'_>| reconcile(ctx, paid, &body, 8, 9, false, &ctx.mergeset_diff.remove);
            let coin = ctx.mergeset_diff.remove.remove(&point).unwrap();
            assert!(check(&ctx).is_err());
            ctx.mergeset_diff.remove.insert(point, coin.clone());
            ctx.mergeset_diff.add.insert(point, coin);
            assert!(check(&ctx).is_err());
            ctx.mergeset_diff.add.remove(&point);
            let change = ctx.mergeset_diff.add.remove(&out).unwrap();
            assert!(check(&ctx).is_err());
            for wrong in [
                UtxoEntry { amount: 16, ..change.clone() },
                UtxoEntry { block_daa_score: 8, ..change.clone() },
                UtxoEntry { script_public_key: p2pkh_mldsa87_spk(&h(8).as_bytes()), ..change.clone() },
            ] {
                ctx.mergeset_diff.add.insert(out, wrong);
                assert!(check(&ctx).is_err());
            }
            ctx.mergeset_diff.add.insert(out, change);
            assert_eq!(check(&ctx), Ok(()));
            ctx.minimal_supplier_locks.remove(&out);
            assert!(check(&ctx).is_err());
        }
    }

    #[test]
    fn minimal_supplier_fee_replay_keeps_locks_but_drops_old_acceptance() {
        let raw = GhostdagData::new_with_selected_parent(h(1), 1);
        let (mut ctx, paid, body) = fixture(&raw);
        let parent = ctx.mergeset_diff.remove.clone();
        let groups = ctx.restart_native_acceptance_v3(MuHash::new());
        assert_eq!(ctx.minimal_supplier_locks.len(), 2);
        assert!(reconcile(&ctx, paid, &body, 8, 9, false, &parent).is_err());
        ctx.mergeset_acceptance_data = groups;
        assert!(reconcile(&ctx, paid, &body, 8, 9, false, &parent).is_err());
    }

    #[test]
    fn minimal_supplier_only_virtual_can_leave_both_legs_pending_and_untouched() {
        let raw = GhostdagData::new_with_selected_parent(h(1), 1);
        let (mut ctx, paid, body) = fixture(&raw);
        let parent = ctx.mergeset_diff.remove.clone();
        let check = |ctx: &UtxoProcessingContext<'_>| reconcile(ctx, paid, &body, 8, 9, true, &parent);
        assert_eq!(check(&ctx), Ok(()));
        ctx.accepted_tx_ids.pop();
        ctx.mergeset_acceptance_data[0].accepted_transactions.pop();
        assert!(check(&ctx).is_err());
        ctx.accepted_tx_ids.pop();
        ctx.mergeset_acceptance_data[0].accepted_transactions.pop();
        assert!(check(&ctx).is_err());
        ctx.mergeset_diff = UtxoDiff::default();
        assert!(reconcile(&ctx, paid, &body, 8, 9, true, &ctx.mergeset_diff.remove).is_err());
        assert_eq!(check(&ctx), Ok(()));
        assert!(reconcile(&ctx, paid, &body, 8, 9, false, &ctx.mergeset_diff.remove).is_err());
    }
}
