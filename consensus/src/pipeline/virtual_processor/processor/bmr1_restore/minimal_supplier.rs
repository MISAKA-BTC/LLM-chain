//! Cold restore and import of minimal Court response funding. A payment is
//! recorded by its carrier, but the UTXO debit belongs to its selected child.
//! Pin one history for every Claim and reopen each paid edge only once.
use super::super::round_restore::History;
use super::{material::Leg, *};
use crate::model::stores::headers::HeaderStoreReader;
use kaspa_consensus_core::{
    acceptance_data::AcceptanceData,
    block::Block,
    palw_model_market_v1::moe2::award_reference::Moe2AwardSource,
    palw_native_resource_v1::{NativeDemandLeaseV1, btree_node_envelope_bytes_v1, reserve_native_pending_requests_v1},
    palw_tb1::panel_material::{MaterialPayment, REPLY_TAG},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
};
use kaspa_database::prelude::StoreError;
use std::collections::BTreeMap;

#[path = "minimal_supplier/adjacent.rs"]
pub(super) mod adjacent;

fn change(leg: Leg) -> TransactionOutpoint {
    TransactionOutpoint::new(leg.id, 0)
}

fn signed_pair(block: &Block, claim: Hash64, paid: [MaterialPayment; 2]) -> io::Result<[Leg; 2]> {
    let (source, reference) =
        Moe2AwardSource::from_transactions_with_carrier(block.transactions.iter()).map_err(|e| invalid(e.reason()))?;
    if source.reference.claim != claim || reference.id() != paid[1].transaction {
        return Err(invalid("supplier reference belongs to another response"));
    }
    let leg = |payment: MaterialPayment| {
        let mut found = block.transactions.iter().enumerate().filter(|(_, tx)| tx.id() == payment.transaction);
        let (i, tx) = found.next().ok_or_else(|| invalid("supplier debit missing from its original carrier"))?;
        if found.next().is_some()
            || payment.transaction == paid[0].transaction
                && (tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE || !tx.payload.starts_with(REPLY_TAG))
        {
            return Err(invalid("ambiguous supplier response or incorrect transaction kind"));
        }
        payment.check_gc2_signed_debit(tx)?;
        Leg::read(i, tx, payment)
    };
    Ok([leg(paid[0])?, leg(paid[1])?])
}

fn accepted(parent: Hash64, legs: [Leg; 2], groups: &AcceptanceData) -> io::Result<()> {
    let first = groups.first().filter(|g| g.block_hash == parent).ok_or_else(|| invalid("missing supplier acceptance parent"))?;
    for leg in legs {
        let mut matches =
            first.accepted_transactions.iter().filter(|t| t.index_within_block == leg.ordinal || t.transaction_id == leg.id);
        if matches.next().map(|tx| (tx.transaction_id, tx.index_within_block)) != Some((leg.id, leg.ordinal))
            || matches.next().is_some()
            || groups[1..].iter().any(|g| g.accepted_transactions.iter().any(|tx| tx.transaction_id == leg.id))
        {
            return Err(invalid("supplier payment did not occupy its unique original acceptance position"));
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct Edge {
    legs: [Leg; 2],
    prior: Option<Hash64>,
    // The first input existed at Original, before the first signed reply.
    latest_input: u64,
    spent: [Option<u64>; 2],
    created: [bool; 2],
    // New contracts reserve both change outputs until a later transition.
    // A later release can hide them from the tip, never from this edge.
    custody: bool,
    // A later debit or an unspent coin pins the creation DAA exactly.
    required: [Option<u64>; 2],
}

impl Edge {
    fn observe(&mut self, accepting: u64, removed: bool, point: TransactionOutpoint, coin: UtxoEntry) -> Result<(), StoreError> {
        for (i, leg) in self.legs.iter().copied().enumerate() {
            if point == leg.input {
                if !removed
                    || coin.is_coinbase
                    || leg.check(&coin, self.latest_input).is_err()
                    || self.spent[i].replace(coin.block_daa_score).is_some()
                {
                    return Err(StoreError::DataInconsistency("supplier debit differs from the selected input".into()));
                }
            } else if point.transaction_id == leg.id {
                if removed || point.index != 0 || !leg.created(&coin, accepting) || std::mem::replace(&mut self.created[i], true) {
                    return Err(StoreError::DataInconsistency("supplier change differs from its signed output".into()));
                }
            }
        }
        Ok(())
    }

    fn finish(self, daa: u64) -> io::Result<[Option<u64>; 2]> {
        if self.spent.contains(&None)
            || self.custody && self.created.contains(&false)
            || self.required.iter().enumerate().any(|(i, at)| at.is_some_and(|at| at != daa || !self.created[i]))
        {
            return Err(invalid("missing supplier debit or required surviving change on the accepting edge"));
        }
        Ok(self.spent)
    }
}

type Slot = (Edge, Option<NativeDemandLeaseV1>);
type Pending = BTreeMap<Hash64, Slot>;

// Keep the original slot and its lease until the complete accepting
// edge has been checked. Never let a partial read consume a pending pair
// or alter the creation requirement on the preceding change.
fn consume(pending: &mut Pending, parent: Hash64, read: impl FnOnce(Edge) -> io::Result<[Option<u64>; 2]>) -> io::Result<()> {
    let Some((edge, _)) = pending.get(&parent) else { return Ok(()) };
    let prior = edge.prior;
    let consumed = read(*edge)?;
    if let Some(prior) = prior {
        if prior == parent {
            return Err(invalid("supplier change cannot fund its own creation"));
        }
        pending.get_mut(&prior).ok_or_else(|| invalid("supplier change does not precede its spend"))?.0.required = consumed;
    }
    pending.remove(&parent);
    Ok(())
}

fn rewind(
    vp: &VirtualStateProcessor,
    pending: &mut Pending,
    child: Hash64,
    parent: Hash64,
    tip: Hash64,
    published: Option<(&VirtualState, &DbUtxoSetStore)>,
) -> io::Result<()> {
    consume(pending, parent, |edge| {
        let link = vp.with_accepted_link_inner_v1(child, |link, groups| {
            if link.parent() != parent || link.block() != child || child == parent {
                return Err(invalid("wrong supplier payment edge"));
            }
            accepted(parent, edge.legs, groups)?;
            Ok(link)
        })?;
        let daa = vp.headers_store.get_daa_score(child).map_err(reader_store_io_error)?;
        vp.reopen_debits_v3(link, daa, None, edge, |e, r, p, c| e.observe(daa, r, p, c), |e| e.finish(daa)).or_else(|error| {
            if !adjacent::missing_delta(&error, child) {
                return Err(error);
            }
            match published {
                Some((publication, store)) => adjacent::reopen(vp, link, daa, edge, tip, publication, store)?,
                None => adjacent::unpublished(vp, link, daa, edge, tip)?,
            }
            .ok_or(error)
        })
    })
}

fn live(coin: Option<&UtxoEntry>, owner: Hash64, through: u64, held: bool) -> io::Result<Option<u64>> {
    let Some(coin) = coin else {
        return if held { Err(invalid("missing held supplier response or reference")) } else { Ok(None) };
    };
    if coin.is_coinbase
        || coin.amount == 0
        || coin.block_daa_score > through
        || coin.script_public_key != p2pkh_mldsa87_spk(&owner.as_bytes())
    {
        return Err(invalid("supplier funding has another payer, amount or creation point"));
    }
    Ok(Some(coin.block_daa_score))
}

fn retired(point: TransactionOutpoint, coin: Option<UtxoEntry>, diff: Option<&UtxoDiff>) -> io::Result<()> {
    if coin.is_some() || diff.is_some_and(|d| d.add.contains_key(&point)) {
        return Err(invalid("spent supplier input reappeared in selected or virtual UTXOs"));
    }
    Ok(())
}

// A live reservation excludes even reacceptance at a different DAA.
// Legacy or released coins retain the ordinary virtual exit rule.
fn idle_coin(point: TransactionOutpoint, diff: &UtxoDiff, held: bool, custody: bool) -> io::Result<()> {
    if custody && held && (diff.remove.contains_key(&point) || diff.add.contains_key(&point)) {
        return Err(invalid("virtual acceptance replaced reserved supplier funding"));
    }
    check_virtual_exit(&point, diff, || Ok(held))
}

// Virtual acceptance can settle both tip transactions. If it has not, the
// inputs are still locked. The pruning table has no virtual layer at all.
fn check_tip_pair(legs: [Leg; 2], v: &VirtualState, custody: bool) -> io::Result<()> {
    let diff = &v.utxo_diff;
    let accepted = legs.map(|leg| v.accepted_tx_ids.iter().filter(|&&id| id == leg.id).count());
    if custody && legs.iter().any(|&leg| diff.remove.contains_key(&change(leg))) {
        return Err(invalid("virtual supplier roll replaced a locked coin"));
    }
    match accepted {
        [0, 0] => {
            for leg in legs {
                idle_coin(leg.input, diff, true, custody)?;
                if diff.add.contains_key(&change(leg)) {
                    return Err(invalid("unaccepted supplier change in virtual view"));
                }
            }
        }
        [1, 1] => {
            for leg in legs {
                if diff.remove.get(&leg.input).is_none_or(|coin| coin.is_coinbase || leg.check(coin, v.daa_score).is_err())
                    || diff.add.contains_key(&leg.input)
                    || diff.add.get(&change(leg)).is_none_or(|coin| !leg.created(coin, v.daa_score))
                {
                    return Err(invalid("virtual supplier debit or reserved change missing"));
                }
            }
        }
        _ => return Err(invalid("incomplete or duplicated virtual supplier acceptance")),
    }
    Ok(())
}

// A clocked direct ruling can collect on the filing itself. A supplier
// default uses the earlier request. Equal DAA alone proves neither order
// nor membership: remember both positions in the same selected walk.
fn recovery_positions(
    filing: (Hash64, u64),
    decision: (Hash64, u64),
    mut event: impl FnMut(Hash64, u64) -> io::Result<u64>,
) -> io::Result<()> {
    let first = event(filing.0, filing.1)?;
    if filing == decision {
        return Ok(());
    }
    if filing.0 == decision.0 || filing.1 > decision.1 || first >= event(decision.0, decision.1)? {
        return Err(invalid("Court recovery does not follow its selected filing"));
    }
    Ok(())
}

pub(super) fn check(
    vp: &VirtualStateProcessor,
    state: &PalwChainStateV2,
    v: Option<&VirtualState>,
    store: &DbUtxoSetStore,
) -> io::Result<()> {
    let selected = selected_reader(store, v);
    let tip = state.last_point().ok_or_else(|| invalid("missing selected supplier position"))?;
    let diff = v.map(|v| &v.utxo_diff);
    let mut pending = Pending::new();
    let mut history = None;
    let mut capture = None;
    let params = &vp.native_redemption_params_v33;
    // The checkpoint owner already checked the configured descriptor.
    // Apply the same fence as the selected child at its parent's DAA.
    let custody_from = if params.enforces_minimal_supplier_custody() {
        state.gc2_minimal_contract()?.map(|contract| contract.activation_daa)
    } else {
        None
    };
    let read = |point: &TransactionOutpoint| {
        if vp.is_consensus_exiting.load(Ordering::Acquire) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        selected(point)
    };
    let observed = state.visit_minimal_supplier_funds(|claim, terms, grant, current, payer, held, steps| {
        let original = state.qf1_deadlines(claim).ok_or_else(|| invalid("missing supplier admission clock"))?.accepted;
        let local = state.qf1_local_evidence_policy(claim).ok_or_else(|| invalid("missing supplier quota"))?;
        let turns = grant
            .response_turns(terms, Some(local))
            .ok_or_else(|| invalid("signed supplier allowance cannot fund the original quota"))?;
        let minimum = |i: usize| grant.fees[i].checked_mul(turns).ok_or_else(|| invalid("supplier quota overflow"));
        if original > tip.daa_score {
            return Err(invalid("supplier admission follows selected point"));
        }

        // An idle supplier still owns two real coins. Capture their view
        // even if no reply has yet created a history cursor.
        if capture.is_none() && (custody_from.is_some() || !steps.is_empty()) {
            let view = vp.palw_historical_view_capture_v1()?;
            if custody_from.is_some() {
                view.check_minimal_activation_import_point_v1(tip.block)?;
            }
            capture = Some(view);
        }
        // A recovery can survive release with no supplier reply at all.
        // Reuse the recorded offence, never infer a debit from a timeout.
        for id in [
            state.qf1_bmr1_offence(claim, false),
            state.qf1_bmr1_offence(claim, true),
            state.qf1_supplier_liability(claim).map(|row| row.0),
        ]
        .into_iter()
        .flatten()
        {
            let Some(receipt) = state.qf1_bmr1_recovery(id) else { continue };
            let used = state.consumed_offence(&id).ok_or_else(|| invalid("Court recovery lacks its consumed offence"))?;
            if receipt.claim != claim || receipt.filing_daa < original || used.accepted_daa > tip.daa_score {
                return Err(invalid("Court recovery outside the selected Claim"));
            }
            // Even without reply coins or the newer custody fence, the
            // first carrier read can fail before finish_with_edges checks
            // its floor. Classify that failure against the same import.
            if capture.is_none() {
                capture = Some(vp.palw_historical_view_capture_v1()?);
            }
            if history.is_none() {
                history = Some(History::new(vp)?);
            }
            let walk = history.as_mut().ok_or_else(|| invalid("missing Court recovery history"))?;
            recovery_positions((receipt.evidence_case, receipt.filing_daa), (receipt.decision, used.accepted_daa), |block, daa| {
                walk.court_event(block, daa, None)
            })?;
        }
        let mut prior = None;
        let mut previous: Option<[Leg; 2]> = None;
        for &(block, paid) in steps {
            if vp.is_consensus_exiting.load(Ordering::Acquire) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            if history.is_none() {
                history = Some(History::new(vp)?);
            }
            // Minimal-review registration is post-activation. Retention is
            // pinned to the adopted predecessor, not the moving served tip.
            let body = vp.restored_supplier_body(state, block)?;
            let daa = body.header.daa_score;
            let custody = custody_from.is_some_and(|activation| daa >= activation);
            let blue = history.as_mut().ok_or_else(|| invalid("missing supplier history"))?.court_event(block, daa, None)?;
            if daa < original || daa > tip.daa_score || blue > tip.blue_score {
                return Err(invalid("supplier response outside the selected lifetime"));
            }
            let legs = signed_pair(&body, claim, paid)?;
            let latest = if prior.is_none() { original } else { daa };
            let mut origins = [None; 2];
            for (i, leg) in legs.iter().copied().enumerate() {
                if let Some(last) = previous {
                    if !last[i].funds(leg) {
                        return Err(invalid("supplier payment changed the previous change amount or owner"));
                    }
                } else {
                    let tx = &body.transactions[leg.ordinal as usize];
                    let gross =
                        tx.outputs[0].value.checked_add(paid[i].fee).ok_or_else(|| invalid("supplier payment amount overflow"))?;
                    if gross <= minimum(i)? {
                        return Err(invalid("initial supplier input could not cover the signed quota"));
                    }
                }
                let input = read(&leg.input)?;
                if block == tip.block {
                    origins[i] = live(input.as_ref(), payer, latest, true)?;
                    leg.check(input.as_ref().ok_or_else(|| invalid("tip supplier input missing"))?, latest)?;
                    if read(&change(leg))?.is_some() {
                        return Err(invalid("tip supplier change already exists in the selected table"));
                    }
                } else {
                    retired(leg.input, input, diff)?;
                }
            }
            if block == tip.block {
                if steps.last().map(|s| s.0) != Some(block) || !held {
                    return Err(invalid("supplier tip was released or spent before acceptance"));
                }
                if let Some(v) = v {
                    check_tip_pair(legs, v, custody)?;
                }
                if let Some(id) = prior {
                    pending.get_mut(&id).ok_or_else(|| invalid("missing tip supplier predecessor"))?.0.required = origins;
                }
                return Ok(());
            }
            let lease = reserve_native_pending_requests_v1(btree_node_envelope_bytes_v1::<Hash64, Slot>() as u64)
                .map_err(|e| io::Error::new(io::ErrorKind::WouldBlock, e))?;
            let edge = Edge { legs, prior, latest_input: latest, custody, spent: [None; 2], created: [false; 2], required: [None; 2] };
            if pending.insert(block, (edge, lease)).is_some() {
                return Err(invalid("two supplier payments share a carrier"));
            }
            if let Some((_, Some(lease))) = pending.get(&block) {
                lease.materialized_v1();
            }
            prior = Some(block);
            previous = Some(legs);
        }
        let mut origins = [None; 2];
        let selected_pair = [read(&current[0])?, read(&current[1])?];
        // Before any supplier payment both actual original UTXOs are still
        // available. Reuse admission's owner, pair Mass and fee coverage.
        if held
            && steps.is_empty()
            && !grant.covers_registration(&vp.native_redemption_params_v33, state, terms, local, |p| {
                current.iter().position(|key| key == p).and_then(|i| selected_pair[i].clone())
            })
        {
            return Err(invalid("retained supplier pair no longer covers its admitted response budget"));
        }
        for (i, (point, coin)) in current.into_iter().zip(selected_pair).enumerate() {
            let through = if previous.is_none() { original } else { tip.daa_score };
            origins[i] = live(coin.as_ref(), payer, through, held)?;
            if let Some(coin) = coin {
                if let Some(last) = previous {
                    if !last[i].created(&coin, coin.block_daa_score) {
                        return Err(invalid("supplier balance differs from its last response"));
                    }
                } else if coin.amount <= minimum(i)? {
                    return Err(invalid("supplier input lacks the original response budget"));
                }
            }
            if let Some(diff) = diff {
                idle_coin(point, diff, held, custody_from.is_some_and(|activation| tip.daa_score >= activation))?;
            }
        }
        if let Some(id) = prior {
            pending.get_mut(&id).ok_or_else(|| invalid("missing last supplier payment"))?.0.required = origins;
        }
        Ok(())
    });
    // The selected walk checks its own floor on success and failure. Guard
    // the earlier body/coin reads too, including failures before that walk.
    if let Some(view) = capture {
        finish_supplier_read(observed, vp.is_consensus_exiting.load(Ordering::Acquire), || {
            vp.check_palw_historical_capture_v1(&view)
        })?;
    } else {
        observed?;
    }
    if let Some(history) = history {
        // No clock cuts are added by this pass. The selected history walk
        // checks physical edges even when adjacent blocks have equal DAA.
        let elapsed = state.selected_rate_clock_ms()?.ok_or_else(|| invalid("supplier history has no selected clock"))?;
        history.finish_with_edges(tip.block, elapsed, |child, parent| {
            if let Some(parent) = parent {
                rewind(vp, &mut pending, child, parent, tip.block, v.map(|publication| (publication, store)))?;
            }
            Ok(())
        })?;
    }
    if !pending.is_empty() {
        return Err(invalid("supplier payment lacks a selected accepting child"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        acceptance_data::{AcceptedTxEntry, MergesetBlockAcceptanceData},
        tx::{Transaction, TransactionInput, TransactionOutput},
    };
    pub(super) fn h(i: u64) -> Hash64 {
        Hash64::from_u64_word(i)
    }
    pub(super) fn coin(amount: u64, daa: u64) -> UtxoEntry {
        UtxoEntry::new(amount, p2pkh_mldsa87_spk(&h(2).as_bytes()), daa, false)
    }
    fn pair() -> [Leg; 2] {
        [1u32, 2].map(|n| {
            let point = TransactionOutpoint::new(h(10), n);
            let tx = Transaction::new(
                0,
                vec![TransactionInput::new(point, vec![], 0, 1)],
                vec![TransactionOutput::new(11, p2pkh_mldsa87_spk(&h(2).as_bytes()))],
                0,
                SUBNETWORK_ID_PALW_LIFECYCLE,
                0,
                n.to_be_bytes().to_vec(),
            );
            Leg::read(n as usize, &tx, MaterialPayment { transaction: tx.id(), input: point, payer: h(2), fee: 3 }).unwrap()
        })
    }
    #[test]
    fn minimal_recovery_pins_direct_and_deferred_decisions_even_without_a_reply() {
        let mut seen = Vec::new();
        recovery_positions((h(1), 8), (h(1), 8), |b, d| {
            seen.push((b, d));
            Ok(11)
        })
        .unwrap();
        assert_eq!(seen, [(h(1), 8)]);
        seen.clear();
        recovery_positions((h(1), 8), (h(2), 8), |b, d| {
            seen.push((b, d));
            Ok(10 + seen.len() as u64)
        })
        .unwrap();
        assert_eq!(seen, [(h(1), 8), (h(2), 8)]);
        assert!(recovery_positions((h(1), 8), (h(2), 8), |_, _| Ok(11)).is_err());
        assert!(recovery_positions((h(1), 8), (h(1), 9), |_, _| Ok(11)).is_err());
        let error =
            recovery_positions((h(1), 8), (h(2), 9), |b, _| if b == h(1) { Ok(11) } else { Err(io::ErrorKind::WouldBlock.into()) })
                .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
    }

    #[test]
    fn supplier_original_is_required_until_release_and_cannot_reappear_after_payment() {
        let point = pair()[0].input;
        assert_eq!(live(Some(&coin(14, 8)), h(2), 8, true).unwrap(), Some(8));
        assert!(live(None, h(2), 8, true).is_err());
        assert_eq!(live(None, h(2), 8, false).unwrap(), None);
        for wrong in [coin(14, 9), coin(0, 8), UtxoEntry { is_coinbase: true, ..coin(14, 8) }] {
            assert!(live(Some(&wrong), h(2), 8, true).is_err());
        }
        assert!(live(Some(&coin(14, 8)), h(3), 8, true).is_err());
        retired(point, None, None).unwrap();
        assert!(retired(point, Some(coin(14, 8)), None).is_err());
        let mut diff = UtxoDiff::default();
        diff.add.insert(point, coin(14, 8));
        assert!(retired(point, None, Some(&diff)).is_err());
    }

    #[test]
    fn supplier_tip_allows_pending_or_both_exact_virtual_debits_and_change() {
        let legs = pair();
        let mut v = VirtualState { daa_score: 15, ..Default::default() };
        check_tip_pair(legs, &v, true).unwrap();
        for leg in legs {
            v.accepted_tx_ids.push(leg.id);
            v.utxo_diff.remove.insert(leg.input, coin(14, 8));
            assert!(check_tip_pair(legs, &v, true).is_err());
            v.utxo_diff.add.insert(change(leg), coin(11, 15));
        }
        check_tip_pair(legs, &v, true).unwrap();
        for wrong in [coin(10, 15), coin(11, 14), UtxoEntry { is_coinbase: true, ..coin(11, 15) }] {
            v.utxo_diff.add.insert(change(legs[1]), wrong);
            assert!(check_tip_pair(legs, &v, true).is_err());
        }
        v.utxo_diff.add.insert(change(legs[1]), coin(11, 15));
        v.utxo_diff.remove.insert(legs[0].input, coin(13, 8));
        assert!(check_tip_pair(legs, &v, true).is_err());
        v.utxo_diff.remove.insert(legs[0].input, coin(14, 8));
        v.accepted_tx_ids.clear();
        assert!(check_tip_pair(legs, &v, true).is_err());
    }

    #[test]
    fn supplier_debits_belong_to_the_security_parent_and_original_positions() {
        let legs = pair();
        let mut groups = vec![MergesetBlockAcceptanceData {
            block_hash: h(5),
            accepted_transactions: legs
                .map(|leg| AcceptedTxEntry { transaction_id: leg.id, index_within_block: leg.ordinal })
                .to_vec(),
        }];
        accepted(h(5), legs, &groups).unwrap();
        assert!(accepted(h(6), legs, &groups).is_err());
        groups[0].accepted_transactions[1].index_within_block += 1;
        assert!(accepted(h(5), legs, &groups).is_err());
        groups[0].accepted_transactions[1].index_within_block -= 1;
        groups.push(groups[0].clone());
        assert!(accepted(h(5), legs, &groups).is_err());
    }

    pub(super) fn paid_edge() -> Edge {
        Edge { legs: pair(), prior: None, latest_input: 8, spent: [None; 2], created: [false; 2], custody: true, required: [None; 2] }
    }

    #[test]
    fn released_supplier_still_created_both_locked_changes_under_custody() {
        for omitted in 0..2 {
            let mut edge = paid_edge();
            for (i, leg) in edge.legs.into_iter().enumerate() {
                edge.observe(15, true, leg.input, coin(14, 8)).unwrap();
                if i != omitted {
                    edge.observe(15, false, change(leg), coin(11, 15)).unwrap();
                }
            }
            // No tip coin or later supplier turn pins the released output.
            // The old contract checked only surviving or re-used change.
            assert_eq!(Edge { custody: false, ..edge }.finish(15).unwrap(), [Some(8); 2]);
            assert_eq!(edge.finish(15).unwrap_err().kind(), io::ErrorKind::InvalidData);
            edge.observe(15, false, change(edge.legs[omitted]), coin(11, 15)).unwrap();
            assert_eq!(edge.finish(15).unwrap(), [Some(8); 2]);
        }
    }

    #[test]
    fn missing_supplier_delta_keeps_both_pending_edges_until_exact_retry() {
        use kaspa_consensus_core::errors::consensus::HistoryReadV1;
        use kaspa_database::{prelude::DbKey, registry::DatabaseStorePrefixes};
        let mut pending = Pending::new();
        pending.insert(h(1), (paid_edge(), None));
        pending.insert(h(2), (Edge { prior: Some(h(1)), ..paid_edge() }, None));
        let error = consume(&mut pending, h(2), |mut edge| {
            edge.observe(15, true, edge.legs[0].input, coin(14, 8)).unwrap();
            Err(reader_store_io_error(StoreError::KeyNotFound(DbKey::new(&[DatabaseStorePrefixes::UtxoDiffs as u8], h(3)))))
        })
        .unwrap_err();
        assert_eq!(VirtualStateProcessor::history_read_kind_v1(&error), HistoryReadV1::Source);
        assert_eq!(pending.len(), 2);
        assert_eq!(pending[&h(1)].0.required, [None; 2]);
        assert_eq!(pending[&h(2)].0.spent, [None; 2]);
        let invalid = consume(&mut pending, h(2), |edge| edge.finish(15)).unwrap_err();
        assert_eq!(VirtualStateProcessor::history_read_kind_v1(&invalid), HistoryReadV1::InvalidData);
        assert_eq!(pending.len(), 2);
        consume(&mut pending, h(2), |mut edge| {
            for leg in edge.legs {
                edge.observe(15, true, leg.input, coin(14, 8)).unwrap();
                edge.observe(15, false, change(leg), coin(11, 15)).unwrap();
            }
            edge.finish(15)
        })
        .unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[&h(1)].0.required, [Some(8); 2]);
        consume(&mut pending, h(2), |_| panic!("paid edge replayed twice")).unwrap();
    }

    #[test]
    fn idle_supplier_funds_stay_locked_until_actual_release_at_the_selected_tip() {
        for point in [pair()[0].input, change(pair()[1])] {
            let mut diff = UtxoDiff::default();
            idle_coin(point, &diff, true, true).unwrap();
            diff.remove.insert(point, coin(14, 8));
            idle_coin(point, &diff, false, true).unwrap();
            assert!(idle_coin(point, &diff, true, true).is_err());
            diff.add.insert(point, coin(14, 15));
            idle_coin(point, &diff, true, false).unwrap();
            idle_coin(point, &diff, false, true).unwrap();
            assert!(idle_coin(point, &diff, true, true).is_err());
        }
    }

    #[test]
    fn pending_supplier_virtual_inputs_cannot_be_replaced_after_custody_activation() {
        let legs = pair();
        let mut v = VirtualState { daa_score: 15, ..Default::default() };
        v.utxo_diff.remove.insert(legs[1].input, coin(14, 8));
        v.utxo_diff.add.insert(legs[1].input, coin(14, 15));
        check_tip_pair(legs, &v, false).unwrap();
        assert!(check_tip_pair(legs, &v, true).is_err());
        v.utxo_diff = UtxoDiff::default();
        v.utxo_diff.remove.insert(change(legs[0]), coin(11, 14));
        assert!(check_tip_pair(legs, &v, true).is_err());
    }

    #[test]
    fn supplier_child_reconciles_real_spends_and_change_at_acceptance_not_publication() {
        let legs = pair();
        let edge = || Edge { custody: false, required: [Some(15); 2], ..paid_edge() };
        let mut full = edge();
        for leg in legs {
            full.observe(15, true, leg.input, coin(14, 8)).unwrap();
            full.observe(15, false, change(leg), coin(11, 15)).unwrap();
        }
        assert_eq!(full.finish(15).unwrap(), [Some(8); 2]);
        let mut absent = edge();
        for leg in legs {
            absent.observe(15, true, leg.input, coin(14, 8)).unwrap();
        }
        assert!(absent.finish(15).is_err());
        for wrong in [coin(13, 8), coin(14, 9), UtxoEntry { is_coinbase: true, ..coin(14, 8) }] {
            assert!(edge().observe(15, true, legs[0].input, wrong).is_err());
        }
        assert!(edge().observe(15, false, change(legs[0]), coin(11, 14)).is_err());
        assert!(edge().observe(15, false, change(legs[1]), coin(12, 15)).is_err());
    }
}
