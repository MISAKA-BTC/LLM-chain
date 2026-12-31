//! Native finalization freezes only actually accepted fixed fees. Late debts
//! remain payable from the same payer source and cannot enlarge reimbursement.
use super::*;
pub(super) const FINAL: &[u8] = b"MinimalReviewFee/v2/final/";
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct MinimalReviewFeeFinalizationV1 {
    pub version: u16,
    pub offer: Hash64,
    pub lease: Hash64,
    pub cutoff_daa: u64,
    pub finalized: bool,
    pub point: PalwBlockContextV2,
    pub paid_service_sompi: u64,
    pub payment_root: Hash64,
}
impl MinimalReviewFeeFinalizationV1 {
    pub fn id(&self) -> Hash64 {
        digest(b"MISAKA/PALW/MinimalGC2/fee-finalization/v2", self)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize, serde::Serialize)]
pub struct MinimalReviewRewardQuoteV1 {
    pub version: u16,
    pub offer: Hash64,
    pub claim: Hash64,
    pub payer: Hash64,
    pub fee_finalization: Hash64,
    pub nominal_sompi: u64,
    pub panel_budget_sompi: u64,
    pub paid_service_sompi: u64,
    pub reimbursement_sompi: u64,
    pub unissued_sompi: u64,
    pub issued_sompi: u64,
}
impl MinimalReviewRewardQuoteV1 {
    pub fn validate(&self) -> io::Result<()> {
        if self.version != 2
            || [self.offer, self.claim, self.payer, self.fee_finalization].contains(&Hash64::default())
            || self.panel_budget_sompi != self.nominal_sompi / 20
            || self.reimbursement_sompi != self.panel_budget_sompi.min(self.paid_service_sompi)
            || self.reimbursement_sompi.checked_add(self.unissued_sompi) != Some(self.panel_budget_sompi)
            || self.issued_sompi.checked_add(self.unissued_sompi) != Some(self.nominal_sompi)
        {
            return Err(invalid("minimal reward quote does not conserve nominal, issued and unissued amounts"));
        }
        Ok(())
    }
}
pub(super) fn initial(a: &FeeAccount, cutoff_daa: u64) -> MinimalReviewFeeFinalizationV1 {
    MinimalReviewFeeFinalizationV1 {
        version: 2,
        offer: a.offer,
        lease: a.lease,
        cutoff_daa,
        finalized: false,
        point: slots::empty_point(),
        paid_service_sompi: 0,
        payment_root: Hash64::default(),
    }
}
pub(super) fn initial_retained_bytes(a: &FeeAccount, cutoff: u64) -> io::Result<u64> {
    super::frame_bytes(&key(FINAL, a.offer), &initial(a, cutoff))
}
pub(super) fn reserve(b: &mut TransitionBuilder<'_>, a: &FeeAccount) -> Result<(), PalwStateV2Error> {
    let offer = b.state.fast_cycle_offer(a.offer).map_err(|_| INVALID)?.ok_or(INVALID)?;
    let t = offer.offer.review.as_ref().ok_or(INVALID)?;
    write(b, a.lease, key(FINAL, a.offer), Some(&initial(a, t.fee_finalization_daa)))
}
fn paid_before(state: &PalwChainStateV2, a: &FeeAccount, cutoff: u64, blue: u64) -> io::Result<(u64, Hash64, usize)> {
    let mut receipts = Vec::new();
    for role in [ReviewRoleV1::G14, ReviewRoleV1::GateC] {
        let slot = read::<PaymentSlot>(state, payment_key(a.offer, role))?
            .ok_or_else(|| invalid("fee finalization lost preallocated receipt slot"))?;
        slot.validate()?;
        if slot.paid {
            receipts.push(slot.payment);
        }
    }
    finalized_payments(receipts, cutoff, blue)
}
fn finalized_payments(payments: Vec<MinimalReviewFeePaymentV1>, cutoff: u64, blue: u64) -> io::Result<(u64, Hash64, usize)> {
    if payments.len() > 2 {
        return Err(invalid("too many successful fee receipts"));
    }
    let mut receipts = Vec::new();
    let mut sum = 0u64;
    let mut paid = 0;
    for payment in payments {
        if payment.accepted.blue_score <= blue {
            paid += 1;
        }
        if payment.accepted.daa_score <= cutoff {
            if payment.accepted.blue_score > blue {
                return Err(invalid("fee finalization omitted an eligible prior payment"));
            }
            sum = sum.checked_add(payment.service_sompi()).ok_or_else(|| invalid("fee sum overflow"))?;
            receipts.push(payment);
        }
    }
    Ok((sum, digest(b"MISAKA/PALW/MinimalGC2/finalized-real-fees/v2", &receipts), paid))
}
pub(super) fn check(state: &PalwChainStateV2, a: &FeeAccount, slot: &MinimalReviewFeeFinalizationV1) -> io::Result<()> {
    let offer = state.fast_cycle_offer(a.offer)?.ok_or_else(|| invalid("fee finalization lost Job"))?;
    let t = offer.offer.review.as_ref().ok_or_else(|| invalid("fee finalization lacks terms"))?;
    if slot.version != 2 || slot.offer != a.offer || slot.lease != a.lease || slot.cutoff_daa != t.fee_finalization_daa {
        return Err(invalid("fee finalization changes original cutoff or owner"));
    }
    if !slot.finalized {
        if slot.point != slots::empty_point() || slot.paid_service_sompi != 0 || slot.payment_root != Hash64::default() {
            return Err(invalid("unsigned finalization slot contains money"));
        }
        return Ok(());
    }
    let (sum, root, paid) = paid_before(state, a, slot.cutoff_daa, slot.point.blue_score)?;
    if slot.point.block == Hash64::default()
        || slot.point.blue_score < a.accepted.blue_score
        || slot.point.daa_score < a.accepted.daa_score
        || slot.paid_service_sompi != sum
        || slot.payment_root != root
        || slot.point.daa_score <= slot.cutoff_daa && paid != 2
    {
        return Err(invalid("fee finalization precedes complete payment or the original finite cutoff"));
    }
    Ok(())
}
pub(super) fn advance(
    b: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    a: &FeeAccount,
    both_successes_paid: bool,
) -> Result<(), PalwStateV2Error> {
    let mut slot = read::<MinimalReviewFeeFinalizationV1>(&b.state, key(FINAL, a.offer)).map_err(|_| INVALID)?.ok_or(INVALID)?;
    check(&b.state, a, &slot).map_err(|_| INVALID)?;
    if slot.finalized || (!both_successes_paid && point.daa_score <= slot.cutoff_daa) {
        return Ok(());
    }
    let (sum, root, _) = paid_before(&b.state, a, slot.cutoff_daa, point.blue_score).map_err(|_| INVALID)?;
    slot.finalized = true;
    slot.point = *point;
    slot.paid_service_sompi = sum;
    slot.payment_root = root;
    check(&b.state, a, &slot).map_err(|_| INVALID)?;
    write(b, a.lease, key(FINAL, a.offer), Some(&slot))
}
impl PalwChainStateV2 {
    pub fn minimal_review_fee_finalization(&self, offer: Hash64) -> io::Result<Option<MinimalReviewFeeFinalizationV1>> {
        let Some(slot) = read::<MinimalReviewFeeFinalizationV1>(self, key(FINAL, offer))? else { return Ok(None) };
        let a = read::<FeeAccount>(self, key(ACCOUNT, offer))?.ok_or_else(|| invalid("fee finalization lost source account"))?;
        check_account(self, &a)?;
        check(self, &a, &slot)?;
        Ok(slot.finalized.then_some(slot))
    }
    /// None is strictly a legacy/non-minimal contract. A new contract with
    /// unresolved actual fees returns WouldBlock, never an invented zero cost.
    pub fn minimal_review_reward_quote(&self, claim: Hash64, nominal_sompi: u64) -> io::Result<Option<MinimalReviewRewardQuoteV1>> {
        let Some(offer) = self.minimal_review_original_offer(claim)? else { return Ok(None) };
        if offer.offer.review.is_none() {
            return Ok(None);
        }
        if self.minimal_review_nominal_reward(claim)?.is_none_or(|r| r.reward != nominal_sompi) {
            return Err(invalid("requested reward is not the certified original CCU reward"));
        }
        let f = self
            .minimal_review_fee_finalization(offer.id())?
            .ok_or_else(|| io::Error::new(io::ErrorKind::WouldBlock, "minimal reward awaits the original fixed-fee finalization"))?;
        let a = read::<FeeAccount>(self, key(ACCOUNT, offer.id()))?.ok_or_else(|| invalid("final fee lost payer"))?;
        if a.claim.value != Some(claim) {
            return Err(invalid("fee reimbursement changes original claim"));
        }
        let panel = nominal_sompi / 20;
        let reimbursement = panel.min(f.paid_service_sompi);
        let unissued = panel.checked_sub(reimbursement).ok_or_else(|| invalid("panel settlement overflow"))?;
        let q = MinimalReviewRewardQuoteV1 {
            version: 2,
            offer: offer.id(),
            claim,
            payer: a.payer,
            fee_finalization: f.id(),
            nominal_sompi,
            panel_budget_sompi: panel,
            paid_service_sompi: f.paid_service_sompi,
            reimbursement_sompi: reimbursement,
            unissued_sompi: unissued,
            issued_sompi: nominal_sompi.checked_sub(unissued).ok_or_else(|| invalid("actual issuance underflow"))?,
        };
        q.validate()?;
        Ok(Some(q))
    }
}
crate::palw_native_resource_v1::native_struct!(MinimalReviewFeeFinalizationV1;version,offer,lease,cutoff_daa,finalized,point,paid_service_sompi,payment_root);
crate::palw_native_resource_v1::wire::wire_struct!(MinimalReviewFeeFinalizationV1;u16,Hash64,Hash64,u64,bool,PalwBlockContextV2,u64,Hash64);
crate::palw_native_resource_v1::native_struct!(MinimalReviewRewardQuoteV1;version,offer,claim,payer,fee_finalization,nominal_sompi,
    panel_budget_sompi,paid_service_sompi,reimbursement_sompi,unissued_sompi,issued_sompi);
crate::palw_native_resource_v1::wire::wire_struct!(MinimalReviewRewardQuoteV1;u16,Hash64,Hash64,Hash64,Hash64,u64,u64,u64,u64,u64,u64);

#[cfg(test)]
mod tests {
    use super::*;
    fn receipt(accepted: u64, blue: u64, service: u64, txfee: u64) -> MinimalReviewFeePaymentV1 {
        let mut p = MinimalReviewFeePaymentV1::empty();
        p.accepted.daa_score = accepted;
        p.accepted.blue_score = blue;
        p.opening.service_sompi = service;
        p.opening.transaction_fee_sompi = txfee;
        p.opening.source.daa_score = accepted.saturating_sub(7);
        p
    }
    #[test]
    fn reimbursement_uses_acceptance_cutoff_and_excludes_transaction_fees() {
        let on_time = receipt(100, 10, 7, 500);
        let late = receipt(101, 11, 19, 800);
        let (sum, root, paid) = finalized_payments(vec![on_time.clone()], 100, 10).unwrap();
        assert_eq!((sum, paid), (7, 1));
        // A later accepted payment remains a real debt payment but cannot change
        // the previously sealed F or its evidence root.
        let (after, after_root, paid_at_seal) = finalized_payments(vec![on_time, late], 100, 10).unwrap();
        assert_eq!((after, after_root, paid_at_seal), (sum, root, paid));
        // Even a producer body before the cutoff cannot backdate acceptance.
        assert_eq!(finalized_payments(vec![receipt(101, 11, 19, 800)], 100, 11).unwrap().0, 0);
        assert!(finalized_payments(vec![receipt(100, 11, 7, 1)], 100, 10).is_err());
    }
    #[test]
    fn actual_fee_sum_and_seat_count_are_bounded() {
        assert!(finalized_payments(vec![receipt(1, 1, u64::MAX, 1), receipt(1, 2, 1, 1)], 1, 2).is_err());
        assert!(finalized_payments(vec![receipt(1, 1, 1, 1); 3], 1, 1).is_err());
    }
    fn quote(c: u64, f: u64) -> MinimalReviewRewardQuoteV1 {
        let p = c / 20;
        let r = p.min(f);
        let u = p - r;
        MinimalReviewRewardQuoteV1 {
            version: 2,
            offer: Hash64::from_u64_word(1),
            claim: Hash64::from_u64_word(2),
            payer: Hash64::from_u64_word(3),
            fee_finalization: Hash64::from_u64_word(4),
            nominal_sompi: c,
            panel_budget_sompi: p,
            paid_service_sompi: f,
            reimbursement_sompi: r,
            unissued_sompi: u,
            issued_sompi: c - u,
        }
    }
    #[test]
    fn nominal_and_actual_issuance_stay_distinct_at_dust_and_full_width() {
        for (c, f) in [(0, 0), (19, 7), (20, 0), (100, 2), (100, 5), (100, 50), (u64::MAX, u64::MAX)] {
            let q = quote(c, f);
            q.validate().unwrap();
            assert_eq!(u128::from(q.issued_sompi) + u128::from(q.unissued_sompi), u128::from(c));
        }
        let q = quote(100, 2);
        assert_eq!((q.panel_budget_sompi, q.reimbursement_sompi, q.unissued_sompi, q.issued_sompi), (5, 2, 3, 97));
        for field in 0..3 {
            let mut forged = q;
            match field {
                0 => forged.issued_sompi += 1,
                1 => forged.reimbursement_sompi += 1,
                _ => forged.unissued_sompi += 1,
            }
            assert!(forged.validate().is_err());
        }
        let mut overflow = q;
        overflow.issued_sompi = u64::MAX;
        overflow.unissued_sompi = 1;
        assert!(overflow.validate().is_err());
    }
}
