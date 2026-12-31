//! The same finite source chain is checked after live debit, undo/redo and IBD.
use super::super::moe3_award::minimal_review as award;
use super::finalization::{FINAL, MinimalReviewFeeFinalizationV1};
use super::*;
use std::collections::BTreeSet;
fn exact(k: &[u8], prefix: &[u8], n: usize) -> bool {
    k.strip_prefix(prefix).is_some_and(|s| s.len() == n)
}
fn owner(state: &PalwChainStateV2, k: &[u8], raw: &[u8]) -> io::Result<Hash64> {
    if k.starts_with(award::PREFIX) {
        award::row_lease(k, raw)
    } else if k.starts_with(ACCOUNT) {
        Ok(borsh::from_slice::<FeeAccount>(raw)?.lease)
    } else if k.starts_with(PAID) {
        Ok(borsh::from_slice::<PaymentSlot>(raw)?.lease)
    } else if k.starts_with(FINAL) {
        Ok(borsh::from_slice::<MinimalReviewFeeFinalizationV1>(raw)?.lease)
    } else if k.starts_with(ACTIVE) {
        borsh::from_slice(raw)
    } else if k.starts_with(LOCK) {
        let id: Hash64 = borsh::from_slice(raw)?;
        Ok(read::<FeeAccount>(state, key(ACCOUNT, id))?.ok_or_else(|| invalid("fee lock lost account"))?.lease)
    } else {
        Err(invalid("unknown review fee row"))
    }
}
pub fn retained_bytes(state: &PalwChainStateV2, lease: Hash64) -> io::Result<u64> {
    let Some(route) = &state.kernel_route else { return Ok(0) };
    let mut sum = 0u64;
    for ((t, k), raw) in route.aux.range((TABLE, PREFIX.to_vec())..) {
        if *t != TABLE || !k.starts_with(PREFIX) {
            break;
        }
        if owner(state, k, raw)? == lease {
            sum = sum.checked_add((9 + k.len() + raw.len()) as u64).ok_or_else(|| invalid("fee retained stock overflows"))?;
        }
    }
    Ok(sum)
}
pub(crate) fn scan_row<R: io::Read>(k: &[u8], r: &mut NativeWireReaderV1<R>) -> io::Result<NativeWireShapeV1> {
    if k.starts_with(award::PREFIX) {
        award::scan(k, r)
    } else if exact(k, ACCOUNT, 64) {
        FeeAccount::scan_native_wire_v1(r)
    } else if exact(k, PAID, 64) {
        PaymentSlot::scan_native_wire_v1(r)
    } else if exact(k, FINAL, 64) {
        MinimalReviewFeeFinalizationV1::scan_native_wire_v1(r)
    } else if exact(k, ACTIVE, 64) || k.starts_with(LOCK) && borsh::from_slice::<TransactionOutpoint>(&k[LOCK.len()..]).is_ok() {
        Hash64::scan_native_wire_v1(r)
    } else {
        Err(invalid("unknown review fee state row"))
    }
}
pub(in crate::palw_state_v2) fn validate_state(state: &PalwChainStateV2) -> Result<(), PalwStateV2Error> {
    let Some(route) = &state.kernel_route else { return Ok(()) };
    let mut accounts = BTreeMap::new();
    let mut locks = BTreeMap::new();
    let mut active = BTreeMap::new();
    let mut payments = BTreeMap::new();
    let mut slots = BTreeMap::new();
    let mut finals = BTreeMap::new();
    for ((t, k), raw) in route.aux.range((TABLE, PREFIX.to_vec())..) {
        if *t != TABLE || !k.starts_with(PREFIX) {
            break;
        }
        if k.starts_with(award::PREFIX) {
            award::row_lease(k, raw).map_err(|_| INVALID)?;
            continue;
        }
        if exact(k, ACCOUNT, 64) {
            let a: FeeAccount = borsh::from_slice(raw).map_err(|_| INVALID)?;
            check_account(state, &a).map_err(|_| INVALID)?;
            if *k != key(ACCOUNT, a.offer) || accounts.insert(a.offer, a).is_some() {
                return Err(INVALID);
            }
        } else if exact(k, PAID, 64) {
            let s: PaymentSlot = borsh::from_slice(raw).map_err(|_| INVALID)?;
            s.validate().map_err(|_| INVALID)?;
            if *k != payment_key(s.offer, s.role) {
                return Err(INVALID);
            }
            if s.paid && payments.insert(s.payment.opening.transaction, s.payment.clone()).is_some() {
                return Err(INVALID);
            }
            slots.insert(k.clone(), s);
        } else if exact(k, FINAL, 64) {
            let f: MinimalReviewFeeFinalizationV1 = borsh::from_slice(raw).map_err(|_| INVALID)?;
            if *k != key(FINAL, f.offer) || finals.insert(f.offer, f).is_some() {
                return Err(INVALID);
            }
        } else if exact(k, ACTIVE, 64) {
            let id = Hash64::from_bytes(k[ACTIVE.len()..].try_into().map_err(|_| INVALID)?);
            let lease: Hash64 = borsh::from_slice(raw).map_err(|_| INVALID)?;
            active.insert(id, lease);
        } else if k.starts_with(LOCK) {
            let input: TransactionOutpoint = borsh::from_slice(&k[LOCK.len()..]).map_err(|_| INVALID)?;
            let id: Hash64 = borsh::from_slice(raw).map_err(|_| INVALID)?;
            if locks.insert((input.transaction_id, input.index), id).is_some() {
                return Err(INVALID);
            }
        } else {
            return Err(INVALID);
        }
    }
    let mut seen_payments = BTreeSet::new();
    for a in accounts.values() {
        let row = state.fast_cycle_offer(a.offer).map_err(|_| INVALID)?.ok_or(INVALID)?;
        let terms = row.offer.review.as_ref().ok_or(INVALID)?;
        let f = finals.remove(&a.offer).ok_or(INVALID)?;
        finalization::check(state, a, &f).map_err(|_| INVALID)?;
        for role in [ReviewRoleV1::G14, ReviewRoleV1::GateC] {
            let s = slots.remove(&payment_key(a.offer, role)).ok_or(INVALID)?;
            if s.lease != a.lease || s.paid && a.paid.get(&s.payment.allocation()) != Some(&s.payment.opening.transaction) {
                return Err(INVALID);
            }
        }
        if let Some(claim) = a.claim.value {
            if state.minimal_review_original_offer(claim).map_err(|_| INVALID)?.is_none_or(|r| r.id() != a.offer) {
                return Err(INVALID);
            }
        }
        let mut receipts = Vec::new();
        for (allocation, tx) in &a.paid {
            let p = payments.get(tx).ok_or(INVALID)?;
            if p.opening.instruction.allocation != *allocation || !seen_payments.insert(*tx) {
                return Err(INVALID);
            }
            receipts.push(p);
        }
        receipts.sort_by_key(|r| r.opening.instruction.sequence);
        let mut input = a.original_input;
        let mut amount = a.initial_amount;
        let mut service = 0u64;
        let mut txfees = 0u64;
        let mut previous_blue = a.accepted.blue_score;
        for (n, p) in receipts.into_iter().enumerate() {
            let o = &p.opening;
            let Some((earned, recipient, price)) = super::earned(state, a.offer, o.instruction.allocation).map_err(|_| INVALID)?
            else {
                return Err(INVALID);
            };
            if o.instruction.version != 2
                || o.instruction.offer != a.offer
                || o.instruction.claim != earned.claim
                || o.instruction.role != earned.role
                || o.instruction.position != earned.position
                || o.instruction.sequence as usize != n
                || o.lease != a.lease
                || o.payer != a.payer
                || o.recipient != recipient
                || o.service_sompi != price
                || o.input != input
                || o.input_amount != amount
                || o.transaction_fee_sompi == 0
                || o.transaction_fee_sompi > terms.fee_transaction_maximum_sompi
                || o.change != TransactionOutpoint::new(o.transaction, 1)
                || o.change_amount == 0
                || o.service_sompi.checked_add(o.transaction_fee_sompi).and_then(|x| x.checked_add(o.change_amount)) != Some(amount)
                || o.source_index == 0
                || o.source.subsidy != 0
                || p.accepted.blue_score <= o.source.blue_score
                || p.accepted.blue_score <= previous_blue
                || p.accepted.daa_score < a.accepted.daa_score
                || [o.transaction, o.transaction_hash, o.entry_hash, o.source.block, p.accepted.block].contains(&Hash64::default())
            {
                return Err(INVALID);
            }
            ownership::check_spent(state, &row, input).map_err(|_| INVALID)?;
            previous_blue = p.accepted.blue_score;
            input = o.change;
            amount = o.change_amount;
            service = service.checked_add(o.service_sompi).ok_or(INVALID)?;
            txfees = txfees.checked_add(o.transaction_fee_sompi).ok_or(INVALID)?;
        }
        if input != a.head || amount != a.remaining || service != a.service_paid || txfees != a.transaction_fees {
            return Err(INVALID);
        }
        let reassigned = ownership::check_review(state, &row, a).map_err(|_| INVALID)?;
        if let Some((release, clock)) = a.released.value {
            if (!reassigned && locks.contains_key(&(a.head.transaction_id, a.head.index))) || active.remove(&a.offer).is_some() {
                return Err(INVALID);
            }
            let mut completed = 0;
            if let Some(claim) = a.claim.value {
                for role in [ReviewRoleV1::G14, ReviewRoleV1::GateC] {
                    if let Some(signed) = state.minimal_review_signed_approval(claim, role).map_err(|_| INVALID)? {
                        let (approval, _) = crate::palw_minimal_review_v1::decode_approval(&signed).map_err(|_| INVALID)?;
                        if super::earned(state, a.offer, approval.allocation).map_err(|_| INVALID)?.is_some() {
                            completed += 1;
                            if !a.paid.contains_key(&approval.allocation) {
                                return Err(INVALID);
                            }
                        }
                    }
                }
            }
            if completed != 2
                && !matches!(row.phase, super::super::fast_jobs::JobPhaseV1::Unexecuted { .. })
                && clock < terms.original_deadline_ms
                && release.daa_score <= terms.original_deadline_daa
            {
                return Err(INVALID);
            }
        } else if locks.remove(&(a.head.transaction_id, a.head.index)) != Some(a.offer) || active.remove(&a.offer) != Some(a.lease) {
            return Err(INVALID);
        }
    }
    if !locks.is_empty() || !active.is_empty() || !slots.is_empty() || !finals.is_empty() || seen_payments.len() != payments.len() {
        return Err(INVALID);
    }
    for ((t, k), raw) in route.aux.range((TABLE, super::super::fast_jobs::OFFER.to_vec())..) {
        if *t != TABLE || !k.starts_with(super::super::fast_jobs::OFFER) {
            break;
        }
        let row: super::super::fast_jobs::AcceptedJobOfferV1 = borsh::from_slice(raw).map_err(|_| INVALID)?;
        if row.offer.review.is_some() != accounts.contains_key(&row.id()) {
            return Err(INVALID);
        }
    }
    check_review_slots(state, None).map_err(|_| INVALID)?;
    award::validate_state(state)?;
    Ok(())
}
pub(in crate::palw_state_v2) fn check_delta(delta: &PalwStateDeltaV2) -> Result<(), PalwStateV2Error> {
    award::check_delta(delta)?;
    for e in &delta.entries {
        let PalwDeltaEntryV2::KernelRouteRow { table, key: k, old, new } = e else { continue };
        if !k.starts_with(PREFIX) {
            continue;
        }
        if *table != TABLE {
            return Err(INVALID);
        }
        if k.starts_with(award::PREFIX) {
            continue;
        }
        if exact(k, ACCOUNT, 64) {
            let a: FeeAccount = borsh::from_slice(new.as_ref().ok_or(INVALID)?).map_err(|_| INVALID)?;
            a.paid.validate().map_err(|_| INVALID)?;
            if *k != key(ACCOUNT, a.offer) {
                return Err(INVALID);
            }
            if let Some(raw) = old {
                let prior: FeeAccount = borsh::from_slice(raw).map_err(|_| INVALID)?;
                if a.offer != prior.offer
                    || a.lease != prior.lease
                    || a.accepted != prior.accepted
                    || a.payer != prior.payer
                    || a.original_input != prior.original_input
                    || a.initial_amount != prior.initial_amount
                    || a.remaining > prior.remaining
                    || a.service_paid < prior.service_paid
                    || a.transaction_fees < prior.transaction_fees
                    || a.sequence < prior.sequence
                    || a.sequence > prior.sequence.checked_add(1).ok_or(INVALID)?
                    || prior.claim.value.is_some() && a.claim.value != prior.claim.value
                    || prior.released.value.is_some() && a.released != prior.released
                    || prior.paid.iter().any(|(id, tx)| a.paid.get(id) != Some(tx))
                {
                    return Err(INVALID);
                }
            } else if a.accepted != delta.point || a.sequence != 0 || a.claim.value.is_some() || a.released.value.is_some() {
                return Err(INVALID);
            }
        } else if exact(k, PAID, 64) {
            let s: PaymentSlot = borsh::from_slice(new.as_ref().ok_or(INVALID)?).map_err(|_| INVALID)?;
            s.validate().map_err(|_| INVALID)?;
            if *k != payment_key(s.offer, s.role) {
                return Err(INVALID);
            }
            if let Some(raw) = old {
                let prior: PaymentSlot = borsh::from_slice(raw).map_err(|_| INVALID)?;
                if prior.offer != s.offer
                    || prior.lease != s.lease
                    || prior.role != s.role
                    || prior.paid && prior != s
                    || !prior.paid && (!s.paid || s.payment.accepted != delta.point)
                {
                    return Err(INVALID);
                }
            } else if s.paid {
                return Err(INVALID);
            }
        } else if exact(k, FINAL, 64) {
            let f: MinimalReviewFeeFinalizationV1 = borsh::from_slice(new.as_ref().ok_or(INVALID)?).map_err(|_| INVALID)?;
            if *k != key(FINAL, f.offer) {
                return Err(INVALID);
            }
            if let Some(raw) = old {
                let prior: MinimalReviewFeeFinalizationV1 = borsh::from_slice(raw).map_err(|_| INVALID)?;
                if prior.version != f.version
                    || prior.offer != f.offer
                    || prior.lease != f.lease
                    || prior.cutoff_daa != f.cutoff_daa
                    || prior.finalized && prior != f
                    || !prior.finalized && (!f.finalized || f.point != delta.point)
                {
                    return Err(INVALID);
                }
            } else if f.finalized {
                return Err(INVALID);
            }
        } else if exact(k, ACTIVE, 64) || k.starts_with(LOCK) && borsh::from_slice::<TransactionOutpoint>(&k[LOCK.len()..]).is_ok() {
            if old.is_some() == new.is_some() {
                return Err(INVALID);
            }
            let _: Hash64 = borsh::from_slice(old.as_ref().or(new.as_ref()).ok_or(INVALID)?).map_err(|_| INVALID)?;
        } else {
            return Err(INVALID);
        }
    }
    Ok(())
}
pub(in crate::palw_state_v2) fn finish_delta(state: &PalwChainStateV2, delta: &PalwStateDeltaV2) -> Result<(), PalwStateV2Error> {
    if delta.entries.iter().any(|e|matches!(e,PalwDeltaEntryV2::KernelRouteRow{key,..} if key.starts_with(PREFIX)||key.starts_with(super::super::fast_jobs::OFFER)||key.starts_with(b"MOE3r")||key.starts_with(b"MOE3U"))){validate_state(state)?;}
    Ok(())
}
