//! Additional facts for a bounded follow-on estimate, read at the same
//! selected parent as native admission. Private offer reservations survive
//! a reorg and successful release. They never fund another candidate.
use super::*;
use kaspa_consensus_core::{
    mldsa87_primitives::p2pkh_mldsa87_payload,
    palw_minimal_review_v1::job::ReviewPaymentEnvelope,
    palw_state_v2::{PalwChainStateV2, minimal_review_fee::SelectedFeeHold},
};
use std::collections::HashSet;

#[derive(Debug, Default, PartialEq, Eq)]
pub(in crate::palw_tb1_holder::successor_exchange) struct Holds {
    unselected_offers: usize,
    unselected_cap_sompi: u128,
    original_held_sompi: u128,
    review_held_sompi: u128,
    review_unused_cap_sompi: u128,
    review_service_paid_sompi: u128,
    review_tx_paid_sompi: u128,
    finalized_still_locked: usize,
    review_released: usize,
    selected_unpaid: Allowances,
    selected_unpaid_input_bound_sompi: u128,
    unselected_unspent: Allowances,
    unselected_prices_unavailable: usize,
    unselected_input_bound_sompi: u128,
}

#[derive(Default, Debug, PartialEq, Eq)]
struct Allowances {
    actions: u128,
    service_sompi: u128,
    transaction_sompi: u128,
}

impl Allowances {
    fn include(&mut self, envelope: ReviewPaymentEnvelope) {
        self.actions += u128::from(envelope.actions);
        self.service_sompi += u128::from(envelope.service_sompi);
        self.transaction_sompi += u128::from(envelope.transaction_sompi);
    }
}

// The sum of <= usize::MAX amounts fits u128 on supported platforms.
// Each component is a distinct accounting axis; unused cap is included
// in locked money and MUST NOT be charged a second time.
impl Holds {
    fn include(
        &mut self,
        original_cap: u64,
        review_cap: u64,
        receipt: Option<SelectedFeeHold>,
        mut verify: impl FnMut(TransactionOutpoint, u64) -> io::Result<()>,
    ) -> io::Result<()> {
        let Some(row) = receipt else {
            self.unselected_offers += 1;
            let total = u128::from(original_cap) + u128::from(review_cap);
            self.unselected_cap_sompi = self.unselected_cap_sompi.checked_add(total).ok_or_else(uncertain)?;
            return Ok(());
        };
        if let Some((point, amount)) = row.original_held {
            if amount < original_cap {
                return Err(uncertain());
            }
            verify(point, amount)?;
            self.original_held_sompi += u128::from(amount);
        }
        let left = review_cap.checked_sub(row.service_paid).and_then(|v| v.checked_sub(row.transaction_fees)).ok_or_else(uncertain)?;
        if let Some((point, amount)) = row.review_held {
            let envelope = row.unpaid_envelope.ok_or_else(uncertain)?;
            if amount <= left || envelope.service_sompi.checked_add(envelope.transaction_sompi).is_none_or(|sum| sum > left) {
                return Err(uncertain());
            }
            verify(point, amount)?;
            // Later actions consume diminishing change. The held coin
            // bounds each gross input debit, not spendable capital.
            self.selected_unpaid_input_bound_sompi = self
                .selected_unpaid_input_bound_sompi
                .checked_add(u128::from(amount) * u128::from(envelope.actions))
                .ok_or_else(uncertain)?;
            self.review_held_sompi += u128::from(amount);
            self.review_unused_cap_sompi += u128::from(left);
            self.selected_unpaid.include(envelope);
            self.finalized_still_locked += usize::from(row.finalized);
        } else {
            if row.unpaid_envelope.is_some() {
                return Err(uncertain());
            }
            self.review_released += 1;
        }
        self.review_service_paid_sompi += u128::from(row.service_paid);
        self.review_tx_paid_sompi += u128::from(row.transaction_fees);
        Ok(())
    }
}

fn input_bound(native: &dyn ConsensusApi, offer: &JobOfferV1, actions: u64) -> io::Result<u128> {
    let terms = offer.review.as_ref().ok_or_else(uncertain)?;
    let payer = kaspa_hashes::blake2b_512_address_payload(&offer.original_fee.payer_key);
    let coin = native.get_checked_selected_utxo_entry_v1(terms.fee_input)?.ok_or(io::ErrorKind::WouldBlock)?;
    if coin.amount <= terms.fee_maximum_sompi
        || p2pkh_mldsa87_payload(&coin.script_public_key) != Some(payer)
        || native.get_checked_virtual_utxo_entry_v1(terms.fee_input)?.as_ref() != Some(&coin)
    {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok(u128::from(coin.amount) * u128::from(actions))
}

impl Holds {
    // The payment journal already subtracts actual debits. Add only the
    // outstanding envelope of selected contracts and retained private offers.
    pub(super) fn require_room(
        &self,
        native: &dyn ConsensusApi,
        params: &Params,
        offer: &JobOfferV1,
        room: &super::super::minimal_payment::PaymentRoom,
    ) -> io::Result<()> {
        let terms = offer.review.as_ref().ok_or_else(uncertain)?;
        let policy = params.palw_fast_final600.and_then(|p| p.review).ok_or_else(uncertain)?;
        let fresh = terms.payment_envelope(&policy)?;
        let bound = input_bound(native, offer, fresh.actions)?;
        let sum = |n: u64, a: u128, b: u128| u128::from(n).checked_add(a).and_then(|v| v.checked_add(b)).ok_or_else(uncertain);
        let prior = &self.selected_unpaid;
        let other = &self.unselected_unspent;
        let inputs = bound
            .checked_add(self.selected_unpaid_input_bound_sompi)
            .and_then(|v| v.checked_add(self.unselected_input_bound_sompi))
            .ok_or_else(uncertain)?;
        let payer = kaspa_hashes::blake2b_512_address_payload(&offer.original_fee.payer_key);
        if self.unselected_prices_unavailable != 0
            || !room
                .review_gaps(
                    sum(fresh.actions, prior.actions, other.actions)?,
                    sum(fresh.service_sompi, prior.service_sompi, other.service_sompi)?,
                    sum(fresh.transaction_sompi, prior.transaction_sompi, other.transaction_sompi)?,
                    Some(inputs),
                    terms.fee_input,
                    payer,
                )?
                .covered()
        {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(())
    }
}

pub(super) fn read(
    state: &PalwChainStateV2,
    native: &dyn ConsensusApi,
    current: &JobOfferV1,
    retained: &[JobOfferV1],
) -> io::Result<Holds> {
    let payer = kaspa_hashes::blake2b_512_address_payload(&current.original_fee.payer_key);
    let mut totals = Holds::default();
    let mut heads = HashSet::new();
    // Include this payer across all templates and prior leases, even if
    // the old admission window has ended or its sequence was withdrawn.
    for prior in retained {
        let Some(review) = prior.review.as_ref() else { continue };
        if prior.original_fee.payer_key != current.original_fee.payer_key {
            continue;
        }
        let selected = state.selected_minimal_fee_hold(prior)?;
        if selected.is_none() {
            // Detached contracts still reserve their own input. A vanished
            // lease cannot be priced with the current worker's replacement terms.
            let prices = state.fast_cycle_lease(prior.lease)?.and_then(|duty| duty.profile.review);
            if let Some(policy) = prices.filter(|policy| policy.id() == review.policy) {
                let envelope = review.payment_envelope(&policy)?;
                if let Ok(bound) = input_bound(native, prior, envelope.actions) {
                    totals.unselected_input_bound_sompi =
                        totals.unselected_input_bound_sompi.checked_add(bound).ok_or_else(uncertain)?;
                } else {
                    totals.unselected_prices_unavailable += 1;
                }
                totals.unselected_unspent.include(envelope);
            } else {
                totals.unselected_prices_unavailable += 1;
            }
        }
        totals.include(prior.original_fee.maximum_fee, review.fee_maximum_sompi, selected, |point, amount| {
            let coin = native.get_checked_selected_utxo_entry_v1(point)?.ok_or(io::ErrorKind::WouldBlock)?;
            if !heads.insert(point)
                || coin.amount != amount
                || p2pkh_mldsa87_payload(&coin.script_public_key) != Some(payer)
                || native.get_checked_virtual_utxo_entry_v1(point)? != Some(coin)
            {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            Ok(())
        })?;
    }
    Ok(totals)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reimbursement_cutoff_does_not_refund_the_live_change_or_private_reservation() {
        let head = TransactionOutpoint::new(Hash64::from_u64_word(2), 1);
        let mut row = SelectedFeeHold {
            original_held: None,
            review_held: Some((head, 71)),
            service_paid: 20,
            transaction_fees: 10,
            unpaid_envelope: Some(ReviewPaymentEnvelope { actions: 2, service_sompi: 40, transaction_sompi: 20 }),
            finalized: true,
        };
        let mut total = Holds::default();
        total
            .include(8, 100, Some(row), |point, n| {
                assert_eq!((point, n), (head, 71));
                Ok(())
            })
            .unwrap();
        assert_eq!((total.review_held_sompi, total.review_unused_cap_sompi, total.finalized_still_locked), (71, 70, 1));
        assert!(Holds::default().include(8, 100, Some(row), |_, _| Err(io::ErrorKind::WouldBlock.into())).is_err());
        assert!(Holds::default().include(8, 29, Some(row), |_, _| unreachable!()).is_err());
        assert_eq!(total.selected_unpaid, Allowances { actions: 2, service_sompi: 40, transaction_sompi: 20 });
        assert_eq!(total.selected_unpaid_input_bound_sompi, 142);
        let mut over = row;
        over.unpaid_envelope.as_mut().unwrap().service_sompi = 51;
        assert!(Holds::default().include(8, 100, Some(over), |_, _| unreachable!()).is_err());
        over.unpaid_envelope = None;
        assert!(Holds::default().include(8, 100, Some(over), |_, _| unreachable!()).is_err());
        row.review_held = None;
        assert!(Holds::default().include(8, 100, Some(row), |_, _| unreachable!()).is_err());
        row.unpaid_envelope = None;
        let mut reopened = Holds::default();
        reopened.include(8, 100, Some(row), |_, _| unreachable!()).unwrap();
        assert_eq!((reopened.review_released, reopened.review_held_sompi, reopened.review_service_paid_sompi), (1, 0, 20));
        let mut detached = Holds::default();
        detached.include(8, 100, None, |_, _| unreachable!()).unwrap();
        assert_eq!((detached.unselected_cap_sompi, detached.review_released), (108, 0));
    }
}
