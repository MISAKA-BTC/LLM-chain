//! A permanent reporter debt survives expiration of its individual income
//! entries. Neither progress nor a missing temporary entry proves payment.
use super::*;
use crate::palw_bond_budget_v1::{PalwBudgetClaimRowV1 as Debt, PalwBudgetVectorV1 as Vector};

pub(super) fn check_debt(debt: &Debt, maximum: u64) -> io::Result<()> {
    let used = debt.consumed.reward_sompi;
    if debt.origin != Origin::DeferredReporterIncome
        || maximum == 0
        || used > maximum
        || debt.reserved != (Vector { reward_sompi: maximum, ..Vector::ZERO })
        || debt.consumed != (Vector { reward_sompi: used, ..Vector::ZERO })
        || !debt.live
        || debt.open
        || debt.in_window
        || debt.model.is_some()
        || debt.liability_sompi != 0
        || debt.reuse_not_before != 0
    {
        return Err(invalid());
    }
    Ok(())
}

/// Only the immutable, actually funded debts are included. A legacy
/// unbound award has no usable cursor. Do not pretend it paid zero.
pub(super) fn basis(
    state: &State,
    claim: Hash64,
    mut visit: impl FnMut(&Collection, Option<(Hash64, Debt)>) -> io::Result<()>,
) -> io::Result<Option<(Hash64, u128, u128)>> {
    let Some(rows) = state.gc2_court_collections_v3(claim)? else { return Ok(None) };
    let mut digest = court::hash(b"GC2CRT03/reporter-debts/v1", &claim)?;
    let (mut funded, mut redeemed) = (0u128, 0u128);
    for row in rows {
        if row.awarded == 0 {
            // The cash digest excludes unsettled and lapsed reserves,
            // but the selected audit must still reopen their full term.
            if row.reserved != 0 || row.terminal_burn != 0 {
                visit(&row, None)?;
            }
            continue;
        }
        let known = observe(state, claim, &row)?;
        let award = native_reporter_binding_id_v1(row.offence);
        let Some(&debt) = state.bond_budget().and_then(|b| b.claims.get(&award)) else {
            // The one-shot right has no tranche cursor or permanent
            // funded basis. Replay it separately, even after expiry.
            visit(&row, None)?;
            continue;
        };
        let payee = row.beneficiary.ok_or_else(invalid)?;
        check_debt(&debt, row.awarded)?;
        if payee == Hash64::default() || known.unqueued.checked_add(debt.consumed.reward_sompi) != Some(row.awarded) {
            return Err(invalid());
        }
        digest =
            court::hash(b"GC2CRT03/reporter-debt/v1", &(digest, row.offence, row.funding, row.lot, row.sequence, award, payee, debt))?;
        funded = funded.checked_add(u128::from(row.awarded)).ok_or_else(invalid)?;
        redeemed = redeemed.checked_add(u128::from(debt.consumed.reward_sompi)).ok_or_else(invalid)?;
        visit(&row, Some((award, debt)))?;
    }
    Ok((funded != 0).then_some((digest, funded, redeemed)))
}

impl State {
    /// Identity, awarded amount and queued progress of native funded
    /// reporter debts. Includes all offences, even outside the display.
    pub fn gc2_court_reporter_basis_v3(&self, claim: Hash64) -> io::Result<Option<(Hash64, u128, u128)>> {
        basis(self, claim, |_, _| Ok(()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{palw_state_v2::PalwBondKeyV2, tx::TransactionOutpoint};
    #[test]
    fn redeemed_reporter_progress_must_preserve_the_exact_funded_debt() {
        let h = Hash64::from_u64_word;
        let row = Debt {
            bond: PalwBondKeyV2(TransactionOutpoint::new(h(1), 0)),
            model: None,
            accepted_daa: 7,
            reuse_not_before: 0,
            reserved: Vector { reward_sompi: 21, ..Vector::ZERO },
            consumed: Vector { reward_sompi: 9, ..Vector::ZERO },
            origin: Origin::DeferredReporterIncome,
            open: false,
            live: true,
            in_window: false,
            liability_sompi: 0,
        };
        check_debt(&row, 21).unwrap();
        check_debt(&Debt { consumed: row.reserved, ..row }, 21).unwrap();
        for altered in [
            Debt { live: false, ..row },
            Debt { in_window: true, ..row },
            Debt { consumed: Vector { reward_sompi: 22, ..Vector::ZERO }, ..row },
            Debt { reserved: Vector { claims: 1, ..row.reserved }, ..row },
            Debt { origin: Origin::NativeIncomeQueued, ..row },
        ] {
            assert!(check_debt(&altered, 21).is_err());
        }
        assert!(check_debt(&row, 20).is_err());
    }
}
