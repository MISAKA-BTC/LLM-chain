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

struct Edge {
    legs: [Leg; 2],
    prior: Option<Hash64>,
    // The first input existed at Original, before the first signed reply.
    latest_input: u64,
    spent: [Option<u64>; 2],
    created: [bool; 2],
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
            || self.required.iter().enumerate().any(|(i, at)| at.is_some_and(|at| at != daa || !self.created[i]))
        {
            return Err(invalid("missing supplier debit or required surviving change on the accepting edge"));
        }
        Ok(self.spent)
    }
}

type Slot = (Edge, Option<NativeDemandLeaseV1>);
type Pending = BTreeMap<Hash64, Slot>;

fn rewind(vp: &VirtualStateProcessor, pending: &mut Pending, child: Hash64, parent: Hash64) -> io::Result<()> {
    let Some((edge, _lease)) = pending.remove(&parent) else { return Ok(()) };
    let prior = edge.prior;
    let link = vp.with_accepted_link_inner_v1(child, |link, groups| {
        if link.parent() != parent || link.block() != child || child == parent {
            return Err(invalid("wrong supplier payment edge"));
        }
        accepted(parent, edge.legs, groups)?;
        Ok(link)
    })?;
    let daa = vp.headers_store.get_daa_score(child).map_err(reader_store_io_error)?;
    let consumed = vp.reopen_debits_v3(link, daa, None, edge, |e, r, p, c| e.observe(daa, r, p, c), |e| e.finish(daa))?;
    if let Some(prior) = prior {
        pending.get_mut(&prior).ok_or_else(|| invalid("supplier change does not precede its spend"))?.0.required = consumed;
    }
    Ok(())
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

// Virtual acceptance can settle both tip transactions. If it has not, the
// inputs are still locked. The pruning table has no virtual layer at all.
fn check_tip_pair(legs: [Leg; 2], v: &VirtualState) -> io::Result<()> {
    let diff = &v.utxo_diff;
    let accepted = legs.map(|leg| v.accepted_tx_ids.iter().filter(|&&id| id == leg.id).count());
    match accepted {
        [0, 0] => {
            for leg in legs {
                check_virtual_exit(&leg.input, diff, || Ok(true))?;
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

pub(super) fn check(
    vp: &VirtualStateProcessor,
    state: &PalwChainStateV2,
    v: Option<&VirtualState>,
    selected: impl Fn(&TransactionOutpoint) -> io::Result<Option<UtxoEntry>>,
) -> io::Result<()> {
    let tip = state.last_point().ok_or_else(|| invalid("missing selected supplier position"))?;
    let diff = v.map(|v| &v.utxo_diff);
    let mut pending = Pending::new();
    let mut history = None;
    let read = |point: &TransactionOutpoint| {
        if vp.is_consensus_exiting.load(Ordering::Acquire) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        selected(point)
    };
    state.visit_minimal_supplier_funds(|claim, terms, grant, current, payer, held, steps| {
        let original = state.qf1_deadlines(claim).ok_or_else(|| invalid("missing supplier admission clock"))?.accepted;
        let local = state.qf1_local_evidence_policy(claim).ok_or_else(|| invalid("missing supplier quota"))?;
        let turns = grant
            .response_turns(terms, Some(local))
            .ok_or_else(|| invalid("signed supplier allowance cannot fund the original quota"))?;
        let minimum = |i: usize| grant.fees[i].checked_mul(turns).ok_or_else(|| invalid("supplier quota overflow"));
        if original > tip.daa_score {
            return Err(invalid("supplier admission follows selected point"));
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
            let body = vp.restored_body_v1(block)?;
            let daa = body.header.daa_score;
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
                    check_tip_pair(legs, v)?;
                }
                if let Some(id) = prior {
                    pending.get_mut(&id).ok_or_else(|| invalid("missing tip supplier predecessor"))?.0.required = origins;
                }
                return Ok(());
            }
            let lease = reserve_native_pending_requests_v1(btree_node_envelope_bytes_v1::<Hash64, Slot>() as u64)
                .map_err(|e| io::Error::new(io::ErrorKind::WouldBlock, e))?;
            let edge = Edge { legs, prior, latest_input: latest, spent: [None; 2], created: [false; 2], required: [None; 2] };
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
                check_virtual_exit(&point, diff, || Ok(held))?;
            }
        }
        if let Some(id) = prior {
            pending.get_mut(&id).ok_or_else(|| invalid("missing last supplier payment"))?.0.required = origins;
        }
        Ok(())
    })?;
    if let Some(history) = history {
        // No clock cuts are added by this pass. The selected history walk
        // checks physical edges even when adjacent blocks have equal DAA.
        let elapsed = state.selected_rate_clock_ms()?.ok_or_else(|| invalid("supplier history has no selected clock"))?;
        history.finish_with_edges(tip.block, elapsed, |child, parent| {
            if let Some(parent) = parent {
                rewind(vp, &mut pending, child, parent)?;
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
    fn h(i: u64) -> Hash64 {
        Hash64::from_u64_word(i)
    }
    fn coin(amount: u64, daa: u64) -> UtxoEntry {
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
        check_tip_pair(legs, &v).unwrap();
        for leg in legs {
            v.accepted_tx_ids.push(leg.id);
            v.utxo_diff.remove.insert(leg.input, coin(14, 8));
            assert!(check_tip_pair(legs, &v).is_err());
            v.utxo_diff.add.insert(change(leg), coin(11, 15));
        }
        check_tip_pair(legs, &v).unwrap();
        for wrong in [coin(10, 15), coin(11, 14), UtxoEntry { is_coinbase: true, ..coin(11, 15) }] {
            v.utxo_diff.add.insert(change(legs[1]), wrong);
            assert!(check_tip_pair(legs, &v).is_err());
        }
        v.utxo_diff.add.insert(change(legs[1]), coin(11, 15));
        v.utxo_diff.remove.insert(legs[0].input, coin(13, 8));
        assert!(check_tip_pair(legs, &v).is_err());
        v.utxo_diff.remove.insert(legs[0].input, coin(14, 8));
        v.accepted_tx_ids.clear();
        assert!(check_tip_pair(legs, &v).is_err());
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

    #[test]
    fn supplier_child_reconciles_real_spends_and_change_at_acceptance_not_publication() {
        let legs = pair();
        let edge = || Edge { legs, prior: None, latest_input: 8, spent: [None; 2], created: [false; 2], required: [Some(15); 2] };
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
