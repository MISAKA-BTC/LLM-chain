//! A signed Job reserves two independent sources. A debit consumes one
//! actual outpoint. Release only unlocks the last unspent change and can
//! share its acceptance point with the last payment.
use super::*;
use crate::palw_state_v2::minimal_review::point_at_or_before;
use std::collections::BTreeSet;

#[derive(Default)]
pub(super) struct JobFeeInputs(BTreeSet<(Hash64, u32)>);

impl JobFeeInputs {
    pub(super) fn spend(&mut self, input: TransactionOutpoint) -> Result<(), PalwStateV2Error> {
        if !self.0.insert((input.transaction_id, input.index)) {
            return Err(INVALID);
        }
        Ok(())
    }

    // All independent offers have an account. Consume their paid
    // Original here as well, before comparing the legacy-only offers.
    // A closed reservation without a paid receipt can be assigned again.
    pub(super) fn original(&mut self, row: &crate::palw_state_v2::fast_jobs::AcceptedJobOfferV1) -> Result<(), PalwStateV2Error> {
        if row.original_fee_paid.is_some() {
            self.spend(row.offer.original_fee.input)?;
        }
        Ok(())
    }

    pub(super) fn check_legacy(&self, input: TransactionOutpoint) -> Result<(), PalwStateV2Error> {
        if self.0.contains(&(input.transaction_id, input.index)) {
            return Err(INVALID);
        }
        Ok(())
    }
}

// The second populated input must be the literal ordinary change of
// the previous selected transaction, including its accepting DAA.
pub(super) fn matches_change_entry(o: &payment::FeeOpening, created_daa: u64) -> bool {
    let spk = crate::mldsa87_primitives::p2pkh_mldsa87_spk(&o.payer.as_bytes());
    let entry = UtxoEntry::new(o.input_amount, spk, created_daa, false);
    o.entry_hash == digest(b"MISAKA/PALW/MinimalGC2/fee-input-entry/v2", &entry)
}

pub(super) fn later(previous: PalwBlockContextV2, next: PalwBlockContextV2) -> bool {
    previous.block != next.block && point_at_or_before(previous, next)
}

pub(super) fn release_after(last: PalwBlockContextV2, release: PalwBlockContextV2) -> bool {
    point_at_or_before(last, release)
}

pub(super) fn release_delta(prior: &FeeAccount, next: &FeeAccount, point: PalwBlockContextV2) -> bool {
    if prior.released.value.is_some() {
        return prior == next;
    }
    next.released.value.is_none_or(|(at, _)| at == point)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_review_input_cannot_fund_two_payments_or_an_original_fee() {
        let tx = Hash64::from_u64_word(7);
        let input = TransactionOutpoint::new(tx, 1);
        let mut spent = JobFeeInputs::default();
        spent.spend(input).unwrap();
        assert!(spent.spend(input).is_err());
        assert!(spent.check_legacy(input).is_err());
        spent.check_legacy(TransactionOutpoint::new(tx, 2)).unwrap();
        // Rebuild on the selected branch. A removed spend leaves no mark.
        JobFeeInputs::default().check_legacy(input).unwrap();
    }

    #[test]
    fn review_release_can_share_the_last_acceptance_but_never_precede_it() {
        let at = |n| PalwBlockContextV2 { block: Hash64::from_u64_word(n), blue_score: n, daa_score: n, subsidy: 0 };
        let paid = at(7);
        let same_daa = PalwBlockContextV2 { daa_score: 7, ..at(8) };
        assert!(release_after(paid, paid));
        assert!(!later(paid, paid));
        assert!(later(paid, same_daa));
        assert!(!release_after(paid, at(6)));
        assert!(!release_after(paid, PalwBlockContextV2 { block: at(8).block, ..paid }));
        assert!(!release_after(paid, PalwBlockContextV2 { block: paid.block, ..at(8) }));
        assert!(!later(paid, PalwBlockContextV2 { daa_score: 6, ..at(8) }));
    }
}
