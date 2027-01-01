//! A signed Job reserves two independent sources. A debit consumes one
//! actual outpoint. Release only unlocks the last unspent change and can
//! share its acceptance point with the last payment.
use super::*;
use std::collections::BTreeSet;

#[derive(Default)]
pub(super) struct ReviewInputs(BTreeSet<(Hash64, u32)>);

impl ReviewInputs {
    pub(super) fn spend(&mut self, input: TransactionOutpoint) -> Result<(), PalwStateV2Error> {
        if !self.0.insert((input.transaction_id, input.index)) {
            return Err(INVALID);
        }
        Ok(())
    }

    pub(super) fn check_original(&self, input: TransactionOutpoint) -> Result<(), PalwStateV2Error> {
        if self.0.contains(&(input.transaction_id, input.index)) {
            return Err(INVALID);
        }
        Ok(())
    }
}

pub(super) fn later(previous: PalwBlockContextV2, next: PalwBlockContextV2) -> bool {
    next.block != Hash64::default()
        && next.block != previous.block
        && next.blue_score > previous.blue_score
        && next.daa_score >= previous.daa_score
}

pub(super) fn release_after(last: PalwBlockContextV2, release: PalwBlockContextV2) -> bool {
    release == last || later(last, release)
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
        let mut spent = ReviewInputs::default();
        spent.spend(input).unwrap();
        assert!(spent.spend(input).is_err());
        assert!(spent.check_original(input).is_err());
        spent.check_original(TransactionOutpoint::new(tx, 2)).unwrap();
        // Rebuild on the selected branch. A removed spend leaves no mark.
        ReviewInputs::default().check_original(input).unwrap();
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
