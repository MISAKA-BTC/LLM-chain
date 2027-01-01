//! Cold-open and import only. Structural validation has reconciled the
//! signed offers, accounts, slots and lock indexes. Join their debits and
//! live balances to the very same selected UTXO point, one Job at a time.
use super::*;
use crate::palw_state_v2::{fast_jobs::funding, minimal_review::point_at_or_before};

type Reader<'a> = dyn FnMut(&TransactionOutpoint) -> io::Result<Option<UtxoEntry>> + 'a;

fn source(coin: Option<&UtxoEntry>, payer: Hash64, amount: u64, admitted: u64, maturity: u64, held: bool) -> io::Result<()> {
    let Some(entry) = coin else {
        return if held { Err(invalid("missing selected Job fee lock")) } else { Ok(()) };
    };
    if entry.amount != amount
        || p2pkh_mldsa87_payload(&entry.script_public_key) != Some(payer)
        || entry.block_daa_score > admitted
        || entry.is_coinbase && entry.block_daa_score.checked_add(maturity).is_none_or(|at| at > admitted)
    {
        return Err(invalid("Job fee funding differs from the original payer, amount or maturity"));
    }
    Ok(())
}

// An ordinary payout or released change may already have been spent.
// Absence cannot establish a payment. The caller already has its receipt.
fn output(coin: Option<UtxoEntry>, owner: Hash64, amount: u64, created: u64, held: bool) -> io::Result<()> {
    let Some(entry) = coin else {
        return if held { Err(invalid("missing selected Job fee change")) } else { Ok(()) };
    };
    if entry.amount != amount
        || entry.is_coinbase
        || entry.block_daa_score != created
        || p2pkh_mldsa87_payload(&entry.script_public_key) != Some(owner)
    {
        return Err(invalid("Job fee output differs from its selected payment"));
    }
    Ok(())
}

fn review_outputs(
    a: &FeeAccount,
    payments: &[MinimalReviewFeePaymentV1],
    tip: PalwBlockContextV2,
    maturity: u64,
    selected: &mut Reader<'_>,
) -> io::Result<()> {
    let held = a.released.value.is_none();
    if a.released.value.is_some_and(|(at, _)| !point_at_or_before(at, tip)) {
        return Err(invalid("review fee release lies outside the selected history"));
    }
    let prior = match payments {
        [] if a.sequence == 0 && a.head == a.original_input && a.remaining == a.initial_amount => {
            return source(selected(&a.head)?.as_ref(), a.payer, a.initial_amount, a.accepted.daa_score, maturity, held);
        }
        [_] => None,
        [previous, last] if previous.opening.instruction.role != last.opening.instruction.role => Some(previous),
        _ => return Err(invalid("review fee history lost a payment or duplicated its role")),
    };
    let last = payments.last().ok_or_else(|| invalid("missing review fee payment"))?;
    payment::review_change(a, prior, last)?;
    for payment in payments {
        let o = &payment.opening;
        if !point_at_or_before(payment.accepted, tip) || selected(&o.input)?.is_some() {
            return Err(invalid("review payment is beyond the selected tip or its input is still unspent"));
        }
        let paid = TransactionOutpoint::new(o.transaction, 0);
        output(selected(&paid)?, o.recipient, o.service_sompi, payment.accepted.daa_score, false)?;
    }
    output(selected(&a.head)?, a.payer, a.remaining, last.accepted.daa_score, held)
}

impl PalwChainStateV2 {
    /// Use the selected UTXO view before any virtual spends. Read failures
    /// must propagate even for a coin expected to be absent.
    pub fn check_restored_minimal_job_fees_v1(
        &self,
        params: &Params,
        mut selected: impl FnMut(&TransactionOutpoint) -> io::Result<Option<UtxoEntry>>,
    ) -> io::Result<()> {
        let Some(route) = &self.kernel_route else { return Ok(()) };
        for ((table, k), raw) in route.aux.range((TABLE, ACCOUNT.to_vec())..) {
            if *table != TABLE || !k.starts_with(ACCOUNT) {
                break;
            }
            let tip = *self.last_point().ok_or_else(|| invalid("review account without a selected position"))?;
            let a: FeeAccount = borsh::from_slice(raw)?;
            if *k != key(ACCOUNT, a.offer) || !point_at_or_before(a.accepted, tip) {
                return Err(invalid("misplaced review fee account"));
            }
            self.check_job_coins(params, &a, tip, &mut selected)?;
        }
        Ok(())
    }

    fn check_job_coins(&self, params: &Params, a: &FeeAccount, tip: PalwBlockContextV2, selected: &mut Reader<'_>) -> io::Result<()> {
        check_account(self, a)?;
        let row = self.fast_cycle_offer(a.offer)?.ok_or_else(|| invalid("review fees lack a signed Job"))?;
        let lease = self.fast_cycle_lease(a.lease)?.ok_or_else(|| invalid("review fee lease missing"))?;
        let input = row.offer.original_fee.input;
        if input == a.original_input || row.fee_payer != a.payer {
            return Err(invalid("Job reused its Original fee or changed payer"));
        }
        let coin = selected(&input)?;
        if let Some((change, amount, at)) = funding::restored_original_change(self, &row, coin.as_ref())? {
            if !point_at_or_before(at, tip) {
                return Err(invalid("Original change is later than the selected tip"));
            }
            output(selected(&change)?, a.payer, amount, at.daa_score, false)?;
        } else {
            source(
                coin.as_ref(),
                a.payer,
                row.fee_source_amount,
                a.accepted.daa_score,
                lease.original_fee_maturity(params),
                !row.original_fee_released,
            )?;
        }
        let mut paid = Vec::with_capacity(2);
        for role in [ReviewRoleV1::G14, ReviewRoleV1::GateC] {
            let slot = read::<PaymentSlot>(self, payment_key(a.offer, role))?.ok_or_else(|| invalid("review fee slot missing"))?;
            slot.validate()?;
            if slot.offer != a.offer || slot.role != role || slot.lease != a.lease {
                return Err(invalid("misplaced review fee slot"));
            }
            if slot.paid {
                paid.push(slot.payment);
            }
        }
        paid.sort_by_key(|p| p.opening.instruction.sequence);
        review_outputs(a, &paid, tip, params.coinbase_spend_maturity(), selected)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mldsa87_primitives::p2pkh_mldsa87_spk;

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    fn at(n: u64) -> PalwBlockContextV2 {
        PalwBlockContextV2 { block: h(n), blue_score: n, daa_score: n, subsidy: 0 }
    }
    fn coin(owner: Hash64, amount: u64, daa: u64) -> UtxoEntry {
        UtxoEntry::new(amount, p2pkh_mldsa87_spk(&owner.as_bytes()), daa, false)
    }

    #[test]
    fn fee_source_must_have_matured_at_admission_and_change_is_never_coinbase() {
        let payer = h(7);
        let earned = UtxoEntry { is_coinbase: true, ..coin(payer, 30, 11) };
        source(Some(&earned), payer, 30, 16, 5, true).unwrap();
        assert!(source(Some(&earned), payer, 30, 15, 5, true).is_err());
        assert!(source(Some(&earned), payer, 30, u64::MAX, u64::MAX, false).is_err());
        assert!(output(Some(earned), payer, 30, 11, false).is_err());
        assert!(source(Some(&coin(payer, 30, 12)), payer, 30, 11, 5, true).is_err());
    }

    #[test]
    fn selected_fee_restore_checks_spent_input_optional_service_and_held_change_separately() {
        let mut p = MinimalReviewFeePaymentV1::empty();
        p.accepted = at(12);
        let o = &mut p.opening;
        o.instruction.version = 2;
        o.instruction.offer = h(1);
        o.instruction.claim = h(2);
        o.instruction.allocation = h(3);
        o.lease = h(4);
        o.payer = h(5);
        o.recipient = h(6);
        o.source = at(11);
        o.transaction = h(7);
        o.input = TransactionOutpoint::new(h(8), 2);
        o.change = TransactionOutpoint::new(o.transaction, 1);
        o.input_amount = 100;
        o.service_sompi = 15;
        o.transaction_fee_sompi = 2;
        o.change_amount = 83;
        let mut paid = PaidIndex::default();
        paid.insert(o.instruction.allocation, o.transaction).unwrap();
        let mut a = FeeAccount {
            offer: o.instruction.offer,
            lease: o.lease,
            accepted: at(10),
            payer: o.payer,
            original_input: o.input,
            initial_amount: 100,
            head: o.change,
            remaining: 83,
            service_paid: 15,
            transaction_fees: 2,
            sequence: 1,
            claim: ClaimSlot { value: Some(o.instruction.claim) },
            paid,
            released: ReleaseSlot::default(),
        };
        let service = TransactionOutpoint::new(o.transaction, 0);
        let check = |account: &FeeAccount, input: Option<UtxoEntry>, reward: Option<UtxoEntry>, change: Option<UtxoEntry>| {
            review_outputs(account, std::slice::from_ref(&p), at(14), 10, &mut |key| {
                if *key == account.original_input {
                    return Ok(input.clone());
                }
                if *key == service {
                    return Ok(reward.clone());
                }
                assert_eq!(*key, account.head);
                Ok(change.clone())
            })
        };
        let change = Some(coin(h(5), 83, 12));
        check(&a, None, Some(coin(h(6), 15, 12)), change.clone()).unwrap();
        check(&a, None, None, change.clone()).unwrap();
        assert!(check(&a, Some(coin(h(5), 100, 8)), None, change.clone()).is_err());
        assert!(check(&a, None, Some(coin(h(5), 15, 12)), change.clone()).is_err());
        assert!(check(&a, None, None, None).is_err());
        for bad in [coin(h(6), 83, 12), coin(h(5), 82, 12), coin(h(5), 83, 11)] {
            assert!(check(&a, None, None, Some(bad)).is_err());
        }
        a.released.value = Some((at(13), 40));
        check(&a, None, None, None).unwrap();
        assert!(check(&a, None, None, Some(coin(h(5), 84, 12))).is_err());
        let error = review_outputs(&a, &[p], at(14), 10, &mut |_| Err(io::ErrorKind::WouldBlock.into())).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
    }
}
