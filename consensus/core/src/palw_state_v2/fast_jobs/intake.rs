//! Necessary conditions for an independently prepared lease.
//! Later stages still check the actual clocks and signed terms.
use super::*;
use crate::palw_state_v2::fast_cycle::FastCycleLeaseReceipt;

impl FastCycleLeaseReceipt {
    pub(super) fn original_fee_maturity(&self, params: &Params) -> u64 {
        if self.lease.independent() { params.coinbase_spend_maturity() } else { params.coinbase_maturity() }
    }

    /// Admission can be later than the signed snapshot. Even if DAA stops
    /// advancing, the candidate freeze and certificates must precede its cut.
    /// No conversion between DAA and the native execution clock is valid.
    pub fn review_window_possible(&self, offer: &JobOfferV1, daa: u64) -> io::Result<bool> {
        if !self.lease.independent() {
            return Ok(true);
        }
        let terms = offer.review.as_ref().ok_or_else(|| invalid("independent Job lacks review terms"))?;
        let policy = self.profile.review.ok_or_else(|| invalid("independent Job lacks review policy"))?;
        let start = self.profile.cycle_start(offer.cycle_sequence).map_err(invalid)?;
        let earliest = start.checked_add(ORIGINAL_WINDOW_MS[0]).ok_or_else(|| invalid("Original clock overflow"))?;
        let panel = start.checked_add(ORIGINAL_WINDOW_MS[1]).ok_or_else(|| invalid("PANEL clock overflow"))?;
        // V3 protects a late Original as well. Frozen Work is rechecked
        // against its actual native admission time, which can be later still.
        if self.lease.version == crate::palw_fast_final600::cycle::CycleLeaseV1::RESIDENT
            && !super::super::minimal_review::review_fits(
                self.lease.version, &policy, panel, terms.original_deadline_ms, daa, terms.original_deadline_daa,
            )
        {
            return Ok(false);
        }
        Ok(daa < terms.original_deadline_daa
            && daa < offer.job.deadline_exclusive_daa
            && panel < terms.original_deadline_ms
            && policy.randomness.absolute(earliest, terms.original_deadline_ms).is_ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_fast_final600::cycle::CycleLeaseV1;
    #[test]
    fn independent_round_coinbase_reservation_and_unsigned_holds_preserve_legacy_semantics() {
        let params = crate::config::params::TESTNET_PARAMS;
        let mut duty = crate::palw_state_v2::fast_cycle::tests::fixture().2.receipt().clone();
        assert!(params.coinbase_spend_maturity() > params.coinbase_maturity());
        assert_eq!(duty.original_fee_maturity(&params), params.coinbase_maturity());
        duty.lease.version = CycleLeaseV1::INDEPENDENT;
        assert_eq!(duty.original_fee_maturity(&params), params.coinbase_spend_maturity());
        for hold in [ClaimCapacityHold::Reviews { pending: 1, active: 1, limit: 2 }, ClaimCapacityHold::ReviewWindow] {
            let refusal = io::Error::new(io::ErrorKind::InvalidData, hold);
            assert_eq!(refusal.kind(), io::ErrorKind::InvalidData);
            let unsigned = unsigned_hold(refusal);
            assert_eq!(unsigned.kind(), io::ErrorKind::WouldBlock);
            assert_eq!(unsigned.get_ref().unwrap().downcast_ref::<ClaimCapacityHold>(), Some(&hold));
        }
        assert_eq!(unsigned_hold(invalid("malformed ledger")).kind(), io::ErrorKind::InvalidData);
    }
}
