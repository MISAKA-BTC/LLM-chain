//! Producer policy only. The peer can deliver the fee-paying reply,
//! reference and consent in distinct batches and in any order.
use kaspa_consensus_core::{
    Hash64,
    errors::block::RuleError,
    palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
    palw_tb1::{
        candidate_carriage::is_court_transport_tag,
        fast_court_consent::{self, DutyRoleV1},
        panel_reply_carrier, qf1_original_carrier, qf1_work_carrier,
    },
    pq_accounts::auth_limits::{Block as AuthBlock, TemplateProbes},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::Transaction,
};

pub(super) fn reply(tx: &Transaction) -> bool {
    tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && tx.payload.starts_with(panel_reply_carrier::TAG)
}

pub(super) fn consent(tx: &Transaction) -> bool {
    tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE
        && (tx.payload.starts_with(b"G14LOT01") || fast_court_consent::role(&tx.payload) == Some(DutyRoleV1::Panel))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Trial {
    Accepted,
    Rejected,
    Exhausted,
}

impl From<bool> for Trial {
    fn from(valid: bool) -> Self {
        if valid { Self::Accepted } else { Self::Rejected }
    }
}

/// A bad reply never reaches consent verification. Keep its debit and
/// leave the lot's first reservation available until it is actually read.
pub(super) fn authenticate(
    probes: &mut TemplateProbes,
    prefix: Option<&AuthBlock>,
    body: &[Transaction],
    has_consent: bool,
    check_reply: impl FnOnce() -> bool,
    check_lot: impl FnOnce() -> bool,
) -> Trial {
    if !body.iter().filter(|tx| reply(tx)).all(|tx| probes.permit_g14(prefix, tx)) {
        return Trial::Exhausted;
    }
    if !check_reply() { return Trial::Rejected; }
    if has_consent {
        if !body.iter().filter(|tx| consent(tx)).all(|tx| probes.permit_g14(prefix, tx)) {
            return Trial::Exhausted;
        }
        if !check_lot() { return Trial::Rejected; }
    }
    Trial::Accepted
}

pub(super) fn retain_complete<R: Into<Trial>>(
    txs: &mut Vec<Transaction>,
    fees: &mut Vec<u64>,
    primary: impl Fn(&Transaction) -> Option<[u8; 8]>,
    awaiting: impl Fn(Hash64) -> bool,
    requires_consent: impl Fn(Hash64) -> bool,
    mut eligible: impl FnMut(Moe2AwardReference, bool, &[Transaction]) -> Result<R, RuleError>,
) -> Result<(), RuleError> {
    if !txs.iter().any(|tx| reply(tx) || consent(tx) || Moe2AwardReference::is_carrier(tx)) {
        return Ok(());
    }
    let replies = txs.iter().filter(|tx| reply(tx)).count();
    let consents = txs.iter().filter(|tx| consent(tx)).count();
    if replies == 1
        && consents <= 1
        && let Ok(reference) = Moe2AwardReference::from_transactions(txs.iter())
        && requires_consent(reference.claim) == (consents == 1)
        && let Trial::Accepted = eligible(reference, consents == 1, txs)?.into()
    {
        return Ok(());
    }

    // A different Claim's lot or reply may have arrived in a refill.
    // A reply signs the selected duty, not its fee transaction's ordering.
    // Never choose between two references for one Claim. Check the exact
    // projected body, including background, against the usual GC2 budget.
    if replies != 0
        && (replies > 1 || consents > 1 || txs.iter().filter(|tx| Moe2AwardReference::is_carrier(tx)).count() > 1)
        && let Some(ids) = select_competing(txs, requires_consent, eligible)?
    {
        super::defer_packet_rows(txs, fees, |tx| member(tx) && !ids.contains(&tx.id()));
        return Ok(());
    }

    // Other transitions also use these same wire references. Only hold a
    // standalone reference when its own parent has a pending PANEL draw.
    let shared = txs.iter().filter_map(primary).any(|tag| {
        is_court_transport_tag(&tag)
            || tag == *qf1_original_carrier::TAG
            || tag == *qf1_work_carrier::FINAL_TAG
            || tag == *kaspa_consensus_core::palw_state_v2::moe3_award::TAG
    });
    super::defer_packet_rows(txs, fees, |tx| {
        reply(tx)
            || consent(tx)
            || (!shared
                && Moe2AwardReference::is_carrier(tx)
                && (replies != 0 || Moe2AwardReference::from_transactions([tx]).is_ok_and(|r| awaiting(r.claim))))
    });
    Ok(())
}

pub(super) fn member(tx: &Transaction) -> bool {
    reply(tx) || consent(tx) || Moe2AwardReference::is_carrier(tx)
}

/// Bound repeated signature and physical checks like the funded Original
/// selector. Exhaustion leaves every ambiguous candidate in the mempool.
fn select_competing<R: Into<Trial>>(
    txs: &[Transaction],
    requires: impl Fn(Hash64) -> bool,
    mut eligible: impl FnMut(Moe2AwardReference, bool, &[Transaction]) -> Result<R, RuleError>,
) -> Result<Option<Vec<kaspa_consensus_core::tx::TransactionId>>, RuleError> {
    // Index in original fee order. Only consent-bearing draws require a
    // single actor. Legacy draws retain their original reply set encoding.
    let mut by_actor = std::collections::HashMap::new();
    for response in txs.iter().filter(|tx| reply(tx)) {
        let Ok(bytes) = panel_reply_carrier::decode_panel_replies(&response.payload, 1) else { continue };
        let Some((key, _)) = bytes.split_first_chunk() else { continue };
        let actor = panel_reply_carrier::actor_id(&libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey::new(*key));
        by_actor.entry(actor).or_insert_with(Vec::new).push(response);
    }
    let mut by_claim = std::collections::HashMap::new();
    for lot in txs.iter().filter(|tx| consent(tx)) {
        if let Some((claim, actor)) = kaspa_consensus_core::palw_bmr1_consent::template_claim_actor(&lot.payload) {
            by_claim.entry(claim).or_insert_with(Vec::new).push((lot, actor));
        }
    }

    let mut checks = 32usize;
    let refs = txs.iter().filter_map(|tx| Moe2AwardReference::from_transactions([tx]).ok().map(|r| (tx, r)));
    let mut counts = std::collections::HashMap::new();
    for (_, reference) in refs.clone() {
        *counts.entry(reference.claim).or_insert(0usize) += 1;
    }
    for (source, reference) in refs {
        if counts[&reference.claim] != 1 {
            continue;
        }
        let needs = requires(reference.claim);
        let mut winner = None;
        // Hints only exclude impossible pairs. The authoritative selected
        // parent still authenticates every candidate, even on an exact hit.
        let pairs = by_claim
            .get(&reference.claim)
            .into_iter()
            .flatten()
            .flat_map(|&(lot, actor)| by_actor.get(&actor).into_iter().flatten().map(move |&response| (response, Some(lot))));
        let legacy = txs.iter().filter(|tx| reply(tx)).map(|tx| (tx, None));
        for (response, lot) in needs.then_some(pairs).into_iter().flatten().chain((!needs).then_some(legacy).into_iter().flatten()) {
            if checks == 0 {
                return Ok(None);
            }
            checks -= 1;
            let mut ids = vec![source.id(), response.id()];
            if let Some(tx) = lot {
                ids.push(tx.id());
            }
            let body: Vec<_> = txs.iter().filter(|tx| !member(tx) || ids.contains(&tx.id())).cloned().collect();
            match eligible(reference, needs, &body)?.into() {
                Trial::Rejected => continue,
                // A partially checked set cannot prove uniqueness. Drop
                // even a previous winner if another trial cannot fit.
                Trial::Exhausted => return Ok(None),
                Trial::Accepted if winner.is_some() => return Ok(None),
                Trial::Accepted => winner = Some(ids),
            }
        }
        if winner.is_some() {
            return Ok(winner);
        }
    }
    Ok(None)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use kaspa_consensus_core::palw_tb1::candidate_carriage::transaction_primary_tag;

    fn row(payload: &[u8], nonce: u64) -> Transaction {
        Transaction::new(0, vec![], vec![], nonce, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload.to_vec())
    }

    fn reference() -> Moe2AwardReference {
        Moe2AwardReference {
            claim: Hash64::from_u64_word(1),
            attempt: [2; 32],
            close: Hash64::from_u64_word(3),
            slot: 4,
            reservation: Hash64::from_u64_word(5),
        }
    }

    fn filter(rows: &[Transaction], requires: bool, valid: bool) -> Vec<u64> {
        let mut txs = rows.to_vec();
        let mut fees: Vec<_> = txs.iter().map(|tx| tx.lock_time + 10).collect();
        retain_complete(
            &mut txs,
            &mut fees,
            |tx| transaction_primary_tag(tx, true, true, true, true, true).copied(),
            |claim| claim == reference().claim,
            |_| requires,
            |source, has_consent, _| {
                assert_eq!(source, reference());
                assert_eq!(requires, has_consent);
                Ok(valid)
            },
        )
        .unwrap();
        assert_eq!(fees, txs.iter().map(|tx| tx.lock_time + 10).collect::<Vec<_>>());
        fees
    }

    #[test]
    fn paid_g14_defers_every_fragment_and_preserves_fee_order_after_refill() {
        for tag in [b"G14LOT01", b"FCMSPAN1"] {
            let packet = [row(panel_reply_carrier::TAG, 1), row(&reference().encode(), 2), row(tag, 3)];
            for order in [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]] {
                let mut batch = vec![row(b"other", 4)];
                for index in order {
                    batch.push(packet[index].clone());
                    if batch.len() < 4 {
                        assert_eq!(filter(&batch, true, true), [14]);
                    }
                }
                batch.insert(2, row(b"background", 5));
                assert_eq!(filter(&batch, true, true), [14, 11 + order[0] as u64, 15, 11 + order[1] as u64, 11 + order[2] as u64]);
                assert_eq!(filter(&batch, true, false), [14, 15]);
                for duplicate in &packet {
                    let mut invalid = batch.clone();
                    invalid.push(duplicate.clone());
                    assert_eq!(filter(&invalid, true, true), [14, 15]);
                }
            }
        }
    }

    // Real wire layout with inert signatures. These fixtures exercise
    // routing only. The eligibility callback models the parent check.
    pub(in super::super) fn routed(job: Moe2AwardReference, actor: u8, nonce: u64, wrapped: bool) -> [Transaction; 3] {
        use kaspa_consensus_core::{palw_bmr1_consent::Responsibility, palw_state_v2::PalwBondKeyV2, tx::TransactionOutpoint};
        use libcrux_ml_dsa::ml_dsa_87::{MLDSA87Signature, MLDSA87VerificationKey};
        let key = MLDSA87VerificationKey::new([actor; panel_reply_carrier::PANEL_REPLY_KEY_BYTES]);
        let sig = MLDSA87Signature::new([0; panel_reply_carrier::PANEL_REPLY_SIGNATURE_BYTES]);
        let actor = panel_reply_carrier::actor_id(&key);
        let bond = PalwBondKeyV2(TransactionOutpoint::new(job.claim, 0));
        let lot = Responsibility {
            chain: [1; 64],
            profile: job.close,
            claim: job.claim,
            original_block: job.close,
            execution: job.close,
            model: job.close,
            certificate: job.close,
            duty: [2; 64],
            actor,
            bond,
            lot: 1,
            cap: 1,
            until_exclusive: 100,
        }
        .payload(&key, &sig, &sig);
        let lot = if wrapped {
            fast_court_consent::DutyTermsV1 {
                version: 1,
                network: job.close,
                profile: job.close,
                cycle_terms: job.close,
                registration: job.close,
                claim: job.claim,
                role: DutyRoleV1::Panel,
                actor,
                bond,
                lot: 1,
                principal: 1,
                native_terms: fast_court_consent::native_terms(&lot),
                public_window_ms: 1,
                preserve_unresolved: true,
            }
            .wrap(&lot, &[&sig, &sig])
            .unwrap()
        } else {
            lot
        };
        [row(&panel_reply_carrier::encode_panel_replies(&[(&key, &sig)]), nonce), row(&job.encode(), nonce + 1), row(&lot, nonce + 2)]
    }

    #[test]
    fn competing_g14_keeps_failed_lot_costs_and_never_publishes_a_partial_winner() {
        use kaspa_consensus_core::pq_accounts::auth_limits::{BLOCK_MAX, Scheme};
        let unit = Scheme::MlDsa87.cost();
        let capacity = BLOCK_MAX.auth_bytes / unit.auth_bytes;
        for wrapped in [false, true] {
            let lot_cost = if wrapped { 4 } else { 2 };
            for short in [false, true] {
                let [first, source, lot] = routed(reference(), 1, 1, wrapped);
                let [second, _, _] = routed(reference(), 1, 4, wrapped);
                let [third, _, _] = routed(reference(), 1, 7, wrapped);
                let mut rows = vec![first, source, lot];
                let mut prefix = AuthBlock::default();
                for row in &rows { prefix.reserve_native(row).unwrap(); }
                // Refill adds two contenders for the same duty.
                for row in [second, third] {
                    prefix.reserve_native(&row).unwrap();
                    rows.push(row);
                }
                assert_eq!(prefix.used(), unit.times(3 + lot_cost).unwrap());
                let remaining = 2 * lot_cost - u64::from(short);
                for _ in prefix.used().checks..capacity - remaining {
                    prefix.reserve_native(&rows[0]).unwrap();
                }
                let mut fees: Vec<_> = rows.iter().map(|tx| tx.lock_time).collect();
                let mut probes = TemplateProbes::default();
                let (mut replies, mut lots) = (0, 0);
                retain_complete(
                    &mut rows, &mut fees, |_| None, |_| true, |_| true,
                    |_, paid, group| Ok(authenticate(
                        &mut probes, Some(&prefix), group, paid,
                        || { replies += 1; true },
                        || { lots += 1; lots == 1 },
                    )),
                ).unwrap();
                // The first group succeeds, the second fails. If the last
                // consent cannot fit, uniqueness was never established.
                assert_eq!(replies, 3);
                if short {
                    assert_eq!(lots, 2);
                    assert!(rows.is_empty() && fees.is_empty());
                } else {
                    assert_eq!(lots, 3);
                    assert_eq!(fees, [1, 2, 3]);
                    assert_eq!(rows.len(), 3);
                }
            }
        }
    }

    #[test]
    fn g14_bad_reply_does_not_consume_the_first_consent_or_refund_its_own_check() {
        let [first, source, lot] = routed(reference(), 1, 1, true);
        let [second, _, _] = routed(reference(), 1, 4, true);
        let mut prefix = AuthBlock::default();
        for tx in [&first, &second, &source, &lot] { prefix.reserve_native(tx).unwrap(); }
        use kaspa_consensus_core::pq_accounts::auth_limits::{BLOCK_MAX, Scheme};
        let capacity = BLOCK_MAX.auth_bytes / Scheme::MlDsa87.cost().auth_bytes;
        for _ in prefix.used().checks..capacity { prefix.reserve_native(&first).unwrap(); }
        let mut probes = TemplateProbes::default();
        let mut group = [first, source, lot];
        assert_eq!(authenticate(&mut probes, Some(&prefix), &group, true, || false, || unreachable!()), Trial::Rejected);
        let failed = std::mem::replace(&mut group[0], second);
        assert_eq!(authenticate(&mut probes, Some(&prefix), &group, true, || true, || true), Trial::Accepted);
        group[0] = failed;
        assert_eq!(authenticate(&mut probes, Some(&prefix), &group, true, || unreachable!(), || unreachable!()), Trial::Exhausted);
        assert_eq!(authenticate(&mut probes, None, &group, true, || true, || true), Trial::Accepted);
    }

    #[test]
    fn thirty_two_draws_share_the_existing_check_limit_without_cross_pairing() {
        for shared_actor in [false, true] {
            let mut txs = Vec::new();
            for n in 1..=32u64 {
                let job = Moe2AwardReference { claim: Hash64::from_u64_word(n), ..reference() };
                txs.extend(routed(job, if shared_actor { 1 } else { n as u8 }, 3 * n, n % 2 == 0));
            }
            txs.reverse();
            let mut checks = 0;
            let chosen = select_competing(
                &txs,
                |_| true,
                |job, paid, body| {
                    checks += 1;
                    assert!(paid);
                    assert_eq!(job.claim, Hash64::from_u64_word(32));
                    assert_eq!(body.len(), 3);
                    assert_eq!(body[0].lock_time, 98);
                    Ok(body.iter().any(|tx| tx.lock_time == 96))
                },
            )
            .unwrap()
            .unwrap();
            assert_eq!(checks, if shared_actor { 32 } else { 1 });
            assert!(txs[..3].iter().all(|tx| chosen.contains(&tx.id())));
            assert!(select_competing(&txs, |_| true, |_, _, _| Ok(false)).unwrap().is_none());
            if shared_actor {
                assert!(select_competing(&txs, |_| true, |_, _, _| Ok(true)).unwrap().is_none());
            }
        }
    }

    #[test]
    fn interleaved_duties_use_only_their_own_reply_and_lot_after_refill() {
        let a = reference();
        let b = Moe2AwardReference { claim: Hash64::from_u64_word(9), ..a };
        let [ra, sa, la] = routed(a, 1, 1, false);
        let [rb, sb, lb] = routed(b, 2, 4, true);
        let batch = [ra, sb, row(b"other", 7), la, rb, sa, lb];
        for reverse in [false, true] {
            for missing in 0..=6 {
                let mut txs: Vec<_> = batch.iter().filter(|tx| tx.lock_time != missing).cloned().collect();
                if reverse {
                    txs.reverse();
                }
                let mut fees: Vec<_> = txs.iter().map(|tx| tx.lock_time).collect();
                let before = fees.clone();
                retain_complete(
                    &mut txs,
                    &mut fees,
                    |tx| transaction_primary_tag(tx, true, true, true, true, true).copied(),
                    |_| true,
                    |_| true,
                    |job, has_lot, body| {
                        assert!(has_lot);
                        assert_eq!(Moe2AwardReference::from_transactions(body.iter()).unwrap(), job);
                        assert_eq!(body.len(), 4);
                        let ids = if job == a { [1, 2, 3, 7] } else { [4, 5, 6, 7] };
                        Ok(body.iter().all(|tx| ids.contains(&tx.lock_time)))
                    },
                )
                .unwrap();
                let keep_a = missing > 3 || (missing == 0 && reverse);
                let expected: Vec<_> = before.into_iter().filter(|&n| n == 7 || ((n <= 3) == keep_a)).collect();
                assert_eq!(fees, expected);
                assert_eq!(fees, txs.iter().map(|tx| tx.lock_time).collect::<Vec<_>>());
            }
        }
        let conflict = Moe2AwardReference { slot: a.slot + 1, ..a };
        assert!(filter(&[batch[0].clone(), batch[3].clone(), batch[5].clone(), row(&conflict.encode(), 8)], true, true).is_empty());
    }

    #[test]
    fn legacy_pair_and_shared_references_keep_their_own_contract() {
        let reply = row(panel_reply_carrier::TAG, 1);
        let lot = row(b"G14LOT01", 3);
        let reference_tx = row(&reference().encode(), 2);
        assert_eq!(filter(&[reference_tx.clone(), reply.clone()], false, true), [12, 11]);
        assert!(filter(&[reference_tx.clone(), lot.clone(), reply], false, true).is_empty());
        for tx in [reference_tx, row(&reference().encode_with_registration(&[1]).unwrap(), 2)] {
            for tag in [
                qf1_original_carrier::TAG,
                qf1_work_carrier::FINAL_TAG,
                kaspa_consensus_core::palw_tb1::panel_material::REQUEST_TAG,
                kaspa_consensus_core::palw_tb1::panel_material::REPLY_TAG,
                kaspa_consensus_core::palw_state_v2::moe3_award::TAG,
            ] {
                assert_eq!(filter(&[tx.clone(), lot.clone(), row(tag, 4)], true, false), [12, 14]);
            }
        }
        let unrelated = Moe2AwardReference { claim: Hash64::from_u64_word(9), ..reference() };
        assert_eq!(filter(&[row(&unrelated.encode(), 6)], true, false), [16]);
    }
}
