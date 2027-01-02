//! Unpublished candidate-local preparation for v5 awards whose full source can be
//! consumed. The outer candidate owns both journals and drops both on any error.
use super::maturity_candidate::*;
use super::*;
use crate::{
    muhash::MuHashExtensions,
    tx::{TransactionOutpoint, UtxoEntry},
    utxo::{utxo_diff::UtxoDiff, utxo_view::UtxoView},
};
use kaspa_muhash::MuHash;

pub(in crate::palw_state_v2) struct FullSourceDebit {
    outpoint: TransactionOutpoint,
    entry: UtxoEntry,
}

impl FullSourceDebit {
    /// Re-read from the virtual processor's composed view just before staging.
    /// Mutate only the uncommitted diff and matching multiset of this candidate.
    pub(in crate::palw_state_v2) fn stage(
        self,
        base: &impl UtxoView,
        diff: &mut UtxoDiff,
        multiset: &mut MuHash,
    ) -> Result<(), PalwStateV2Error> {
        use crate::utxo::utxo_view::UtxoViewComposition;
        let bad = PalwStateV2Error::DeltaMismatch;
        if base.compose(&*diff).get(&self.outpoint).as_ref() != Some(&self.entry) {
            return Err(bad("v5 settlement input changed after pricing"));
        }
        diff.remove_utxo(&self.outpoint, &self.entry).map_err(|_| bad("v5 settlement cannot remove the source"))?;
        multiset.remove_utxo(&self.outpoint, &self.entry);
        Ok(())
    }
}

pub(in crate::palw_state_v2) enum DiscoveredFill {
    Staged(FullSourceDebit),
    Deferred,
    Incomplete,
}

/// Called with the two candidate-local journals, before either commitment is
/// checked. The outer processor owns the canonical award nomination and all
/// native read and history charges. A partial search cannot accept a header.
pub(in crate::palw_state_v2) fn stage_discovered_full_source_fill(
    builder: &mut TransitionBuilder<'_>,
    parent: &PalwChainStateV2,
    selected_parent: Hash64,
    candidate: Hash64,
    claim: Hash64,
    read_budget: usize,
    max_locked_bytes: usize,
    genesis: Hash64,
    mut ancestry: impl FnMut(Hash64, Hash64) -> Result<bool, &'static str>,
    composed: &impl UtxoView,
) -> Result<DiscoveredFill, PalwStateV2Error> {
    // Derive the slot from the accepted close and its indexed intake, including
    // pre-v2 awards whose funding row does not store a slot.
    let Some(close) = parent.qf1_source_close(claim) else {
        return Ok(DiscoveredFill::Deferred);
    };
    let Some(intake) = parent.qf1_panel_intake(close, selected_parent) else {
        return Ok(DiscoveredFill::Deferred);
    };
    let Some(nominated_slot) = unique_settlement_slot(claim, intake)? else {
        return Ok(DiscoveredFill::Deferred);
    };
    let anchors = match builder
        .state
        .select_deferred_anchors(parent, selected_parent, candidate, claim, read_budget, max_locked_bytes, &mut ancestry)
        .map_err(PalwStateV2Error::DeltaMismatch)?
    {
        AnchorSelection::Ready(rows) => rows,
        AnchorSelection::Insufficient => return Ok(DiscoveredFill::Deferred),
        AnchorSelection::Incomplete => return Ok(DiscoveredFill::Incomplete),
    };
    Ok(
        match stage_full_source_fill(
            builder,
            parent,
            selected_parent,
            candidate,
            claim,
            nominated_slot,
            &anchors,
            anchors.len(),
            max_locked_bytes,
            genesis,
            ancestry,
            composed,
        )? {
            Some(debit) => DiscoveredFill::Staged(debit),
            None => DiscoveredFill::Deferred,
        },
    )
}

pub(super) fn unique_settlement_slot(
    claim: Hash64,
    intake: impl Iterator<Item = Result<(u64, Hash64, super::super::Qf1PanelOriginal), PalwStateV2Error>>,
) -> Result<Option<u64>, PalwStateV2Error> {
    use crate::palw_tb1::panel_policy::MAX_ORIGINALS;
    let mut slot_for_claim = None;
    for (index, row) in intake.take(MAX_ORIGINALS + 1).enumerate() {
        if index == MAX_ORIGINALS {
            return Err(PalwStateV2Error::DeltaMismatch("settlement intake exceeds PANEL capacity"));
        }
        let (slot, original, _) = row?;
        if original == claim && slot_for_claim.replace(slot).is_some() {
            return Err(PalwStateV2Error::DeltaMismatch("settlement Original has multiple EXEC slots"));
        }
    }
    Ok(slot_for_claim)
}

/// The only constructor re-prices on the active builder. Unrelated transactions
/// may already have changed the market or spent a fee input in this candidate.
#[expect(clippy::too_many_arguments, reason = "Preserve the existing call signature and its separately validated inputs.")]
fn stage_full_source_fill(
    builder: &mut TransitionBuilder<'_>,
    parent: &PalwChainStateV2,
    selected_parent: Hash64,
    candidate: Hash64,
    claim: Hash64,
    nominated_slot: u64,
    anchors: &[super::super::qf1_terminal_court::EconomicAnchorRow],
    max_anchors: usize,
    max_locked_bytes: usize,
    genesis: Hash64,
    ancestry: impl FnMut(Hash64, Hash64) -> Result<bool, &'static str>,
    composed: &impl UtxoView,
) -> Result<Option<FullSourceDebit>, PalwStateV2Error> {
    let bad = PalwStateV2Error::DeltaMismatch;
    if builder.state.moe3_award_receipt(claim).is_some_and(|r| r.market_terminal.is_some()) {
        return Ok(None);
    }
    let Some(plan) = builder.state.plan_deferred_settlement(
        parent,
        selected_parent,
        candidate,
        claim,
        nominated_slot,
        anchors,
        max_anchors,
        max_locked_bytes,
        genesis,
        builder.extras.current_protocol_cut,
        ancestry,
        |out| composed.get(&out),
    )?
    else {
        return Ok(None);
    };
    let DeferredMarketPlan::Fill { before, quote } = plan.market else {
        return Ok(None);
    };
    if plan.cash.retained() != Some(0) {
        return Ok(None);
    }
    let entry = composed.get(&plan.original).ok_or(bad("v5 settlement lost its source"))?;
    if !entry.is_coinbase
        || plan.input != entry.amount
        || plan.cash.debit() != Some(entry.amount)
        || entry.script_public_key != deferred_source_script(genesis, plan.reference)
        || builder.state.read_moe3_market(plan.receipt_after.model)? != Some(before)
    {
        return Err(bad("v5 settlement priced a different source or market"));
    }
    // Apply from the selected, unfilled receipt. The plan's terminal
    // amounts are an expectation, never an input that can be paid again.
    let mut receipt = builder.state.moe3_award_receipt(claim).ok_or(bad("v5 settlement lost the opening award"))?;
    receipt.bft_paid = plan.receipt_after.bft_paid;
    install_market(builder, claim, candidate, &mut receipt, quote)?;
    if receipt != plan.receipt_after {
        return Err(bad("v5 settlement differs from the quoted award"));
    }
    for (payee, amount) in plan.service_payments {
        builder.add_panel_payout(payee, amount)?;
    }
    receipt.check_conservation().map_err(bad)?;
    builder.write_kernel_row_encoded_v1(TABLE, &row(b'r', claim.as_byte_slice()), Some(&receipt))?;
    // Preserve the original custody and original recipients for authenticated
    // restoration. Terminal v5 layout validation must be enabled together with
    // the strict outer candidate path, never as an independent snapshot change.
    Ok(Some(FullSourceDebit { outpoint: plan.original, entry }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tx::{ScriptPublicKey, TransactionId};
    use crate::utxo::utxo_collection::UtxoCollection;

    #[test]
    fn settlement_slot_must_be_unique_inside_panel_capacity() {
        use crate::palw_state_v2::Qf1PanelOriginal;
        use crate::palw_tb1::panel_policy::MAX_ORIGINALS;

        let claim = Hash64::from_u64_word(1);
        let other = Hash64::from_u64_word(2);
        let row = |slot, original| {
            Ok((
                slot,
                original,
                Qf1PanelOriginal {
                    original_block: Hash64::from_u64_word(3),
                    deadline: 40,
                    registration: Hash64::from_u64_word(4),
                    funding_ref: Hash64::from_u64_word(5),
                },
            ))
        };
        assert_eq!(unique_settlement_slot(claim, [row(0, other), row(2, claim)].into_iter()).unwrap(), Some(2));
        assert_eq!(unique_settlement_slot(claim, [row(0, other)].into_iter()).unwrap(), None);
        assert!(unique_settlement_slot(claim, [row(0, claim), row(2, claim)].into_iter()).is_err());
        let over_capacity = (0..=MAX_ORIGINALS).map(|slot| row(slot as u64, other));
        assert!(unique_settlement_slot(claim, over_capacity).is_err());
    }

    #[test]
    fn full_source_debit_matches_its_entry_and_reverses_once() {
        let outpoint = TransactionOutpoint::new(TransactionId::default(), 2);
        let entry = UtxoEntry::new(100, ScriptPublicKey::default(), 19, true);
        let mut base = UtxoCollection::default();
        base.insert(outpoint, entry.clone());
        let mut commitment = MuHash::from_utxo(&outpoint, &entry);
        let initial = commitment.clone().finalize();
        let mut diff = UtxoDiff::default();
        let debit = || FullSourceDebit { outpoint, entry: entry.clone() };
        for wrong_entry in [
            UtxoEntry { block_daa_score: 17, ..entry.clone() },
            UtxoEntry { amount: 99, ..entry.clone() },
            UtxoEntry { is_coinbase: false, ..entry.clone() },
        ] {
            let wrong = FullSourceDebit { outpoint, entry: wrong_entry };
            assert!(wrong.stage(&base, &mut diff, &mut commitment).is_err());
            assert_eq!(initial, commitment.clone().finalize());
            assert_eq!(diff, UtxoDiff::default());
        }
        debit().stage(&base, &mut diff, &mut commitment).unwrap();
        assert_eq!(commitment.clone().finalize(), MuHash::new().finalize());
        assert!(debit().stage(&base, &mut diff, &mut commitment).is_err());
        assert_eq!(diff.with_diff(&diff.as_reversed()).unwrap(), UtxoDiff::default());
        commitment.add_utxo(&outpoint, &entry);
        assert_eq!(commitment.finalize(), initial);
    }
}
