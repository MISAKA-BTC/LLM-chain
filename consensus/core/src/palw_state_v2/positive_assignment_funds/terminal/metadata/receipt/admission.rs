//! Necessary checks on recovered writer DATA. The original schedule and
//! actual admission constrain the invoice. This is not evidence of how many
//! bytes were replayed: only the signed catalogue owner may supply those.
use super::*;
use crate::palw_positive_assignment_material_v2::AssignmentAdmissionMaterialV2;
use crate::palw_positive_court_v2::coordinator::assignment_body::AssignmentBodyLimitsV2;

// The mandatory first write is already in the base. An old J receipt
// omits the split between replay bytes and additional UTXO writes.
// Reject impossible totals without assuming either maximum was billed.
// This only tests existence and never reconstructs a payable quantity.
fn possible_join_charge(variable: u64, replay: u64, write: u64, max_replay: u64, max_writes: u64) -> Option<()> {
    // Leave room for at least one replay byte. The highest feasible
    // write count minimizes replay. Never walk a caller-sized interval.
    let upper = max_writes.checked_sub(1)?.min(variable.checked_sub(replay)?.checked_div(write)?);
    if replay == 0 || max_replay == 0 {
        return None;
    }
    // Solve write * extra == variable (mod replay) by Euclid. All
    // solutions differ by replay/gcd. Work depends only on word width.
    let (mut a, mut b) = (replay, write);
    let (mut x, mut y) = (0i128, 1i128);
    while b != 0 {
        let next = x.checked_sub(i128::from(a / b).checked_mul(y)?)?;
        (a, b) = (b, a % b);
        (x, y) = (y, next);
    }
    if variable % a != 0 {
        return None;
    }
    let step = replay / a;
    let coefficient = u128::try_from(x.rem_euclid(i128::from(step))).ok()?;
    let first = u64::try_from(coefficient.checked_mul(u128::from(variable / a))? % u128::from(step)).ok()?;
    let extra = upper.checked_sub(upper.checked_sub(first)? % step)?;
    let left = variable.checked_sub(extra.checked_mul(write)?)?;
    (left % replay == 0 && (1..=max_replay).contains(&(left / replay))).then_some(())
}

fn check_charge(
    receipt: &AssignmentMetadataReceiptV2,
    prices: &AssignmentFeeScheduleV2,
    schedule: &AssignmentWorkScheduleV2,
    signatures: u64,
    poster: Option<&AssignmentPhysicalUsageV2>,
    (max_replay, max_writes): (u64, u64),
    (fee, accrued): (u64, u64),
) -> Option<()> {
    prices.validate().ok()?;
    let minimum = schedule.charge(AssignmentWorkQuantitiesV2 { signatures, ..checks(receipt.bytes) }).ok()?;
    if receipt.purpose != AssignmentMetadataPurposeV2::Admission
        || receipt.schedule != prices.id()
        || receipt.bytes == 0
        || signatures == 0
        || receipt.work < minimum
        || receipt.fee > fee
        || (accrued != 0 && receipt.fee != accrued)
    {
        return None;
    }
    // A's output count and outer signatures are exact. J can have
    // additional authorized writes; charge no hypothetical increments.
    let writes = poster.map_or(1, |u| u.utxo_writes);
    let (base, _) = prices.price(signatures, receipt.bytes, 0, writes, 0, 0)?;
    let variable = receipt.fee.checked_sub(base)?;
    if writes == 0 || writes > max_writes || variable < prices.per_replay_byte {
        return None;
    }
    if let Some(usage) = poster {
        if usage.admission_bytes != receipt.bytes
            || usage.signatures != signatures
            || variable % prices.per_replay_byte != 0
            || variable / prices.per_replay_byte > usage.replay_bytes.min(max_replay)
        {
            return None;
        }
    } else {
        possible_join_charge(variable, prices.per_replay_byte, prices.per_utxo_write, max_replay, max_writes)?;
    }
    Some(())
}

// Recorded service work and the cost of reading its archive are
// independent. All actual A and J receipts consume one original ceiling.
// A raw retention record lacks the original catalogue. It cannot
// authorize payment, but even a legacy charge must buy a whole number
// of byte-DAA units under the frozen tariff. Do not backdate a new
// confirmation window into an older Open or infer a service date.
fn possible_retention_charge(
    receipt: &AssignmentMetadataReceiptV2,
    prices: &AssignmentFeeScheduleV2,
    schedule: &AssignmentWorkScheduleV2,
    duration_limit: u64,
) -> Option<()> {
    prices.validate().ok()?;
    let unit = prices.retention_price(receipt.bytes, 1)?;
    let duration = receipt.fee.checked_div(unit)?;
    if receipt.purpose != AssignmentMetadataPurposeV2::FixedMetadataRetention
        || receipt.schedule != prices.id()
        || duration == 0
        || duration > duration_limit
        || prices.retention_price(receipt.bytes, duration)? != receipt.fee
        // The native writer requires the entire canonical content,
        // at least one control and one signer even for a single part.
        || receipt.work < schedule.charge(checks(receipt.bytes)).ok()?
    {
        return None;
    }
    Some(())
}

fn receipt_work_left(receipt: &AssignmentMetadataReceiptV2, schedule: Digest, cap: u64, remaining: u64) -> Option<u64> {
    if receipt.schedule != schedule || receipt.bytes > cap || receipt.fee == 0 {
        return None;
    }
    remaining.checked_sub(receipt.work)
}

impl AssignmentAdmissionMaterialV2 {
    /// Necessary bounds only. This neither recognizes a service nor
    /// authorizes a payment from historical metadata.
    pub fn remaining_metadata_work_v2(&self, receipt: &AssignmentMetadataReceiptV2, remaining: u64) -> Option<u64> {
        self.remaining_source_metadata_work_v2(receipt, remaining, None)
    }

    /// The journal index can identify a paid retention unit's exact
    /// funding source. A bound is not a duration or a service finding.
    pub fn remaining_source_metadata_work_v2(
        &self,
        receipt: &AssignmentMetadataReceiptV2,
        remaining: u64,
        source_duration: Option<u64>,
    ) -> Option<u64> {
        receipt.check_shape(self.assignment).ok()?;
        let profile = &self.native_preimages.physical;
        let cap = match receipt.purpose {
            AssignmentMetadataPurposeV2::Admission => profile.max_admission_bytes.min(self.assignment_policy.max_frame_bytes),
            AssignmentMetadataPurposeV2::FixedMetadataRetention => {
                let extent = self.custody.retention_until_daa.checked_sub(self.origin.accepted_daa)?;
                let limit = profile.max_retention_daa.min(extent);
                possible_retention_charge(
                    receipt,
                    &self.native_preimages.assignment_fees,
                    &self.native_preimages.source_policy.work,
                    source_duration.map_or(limit, |span| span.min(limit)),
                )?;
                profile.max_retained_bytes.min(self.assignment_policy.max_retained_bytes)
            }
        };
        if self.money.fee_schedule != self.assignment_policy.assignment_fee_schedule {
            return None;
        }
        receipt_work_left(
            receipt,
            self.money.fee_schedule,
            cap,
            remaining.min(self.custody.replay_work).min(self.assignment_policy.max_replay_work),
        )
    }

    pub(in crate::palw_state_v2) fn check_admission_charge_v2(
        &self,
        receipt: &AssignmentMetadataReceiptV2,
        body: &[u8],
        personal: Option<(u64, u64)>,
    ) -> Option<()> {
        let summary = scan_assignment_body_v2(body, AssignmentBodyLimitsV2::from_policy(&self.assignment_policy).ok()?).ok()?;
        self.check_admission_summary_v2(receipt, &summary, personal)
    }

    /// Validate an archive invoice without retaining another carrier body.
    /// Only the live pre-event delta can additionally attest the accrual.
    pub fn check_retained_admission_v2(
        &self,
        receipt: &AssignmentMetadataReceiptV2,
        summary: &crate::palw_positive_court_v2::coordinator::assignment_body::AssignmentBodySummaryV2,
        personal_fee: Option<u64>,
    ) -> Option<()> {
        self.check_admission_summary_v2(receipt, summary, personal_fee.map(|fee| (fee, 0)))
    }

    fn check_admission_summary_v2(
        &self,
        receipt: &AssignmentMetadataReceiptV2,
        summary: &crate::palw_positive_court_v2::coordinator::assignment_body::AssignmentBodySummaryV2,
        personal: Option<(u64, u64)>,
    ) -> Option<()> {
        receipt.check_shape(self.assignment).ok()?;
        let policy = &self.assignment_policy;
        let original = &self.native_preimages;
        let prices = &original.assignment_fees;
        let expected_kind = if personal.is_some() { 13 } else { 8 };
        if summary.kind != expected_kind
            || summary.canonical_bytes != receipt.bytes
            || receipt.bytes > original.physical.max_admission_bytes
            || summary.signatures > original.physical.max_signatures
            || receipt.schedule != policy.assignment_fee_schedule
            || receipt.schedule != self.money.fee_schedule
        {
            return None;
        }
        check_charge(
            receipt,
            prices,
            &original.source_policy.work,
            summary.signatures,
            personal.is_none().then_some(&self.money.usage),
            (original.physical.max_replay_bytes, original.physical.max_utxo_writes),
            personal.unwrap_or((self.money.fee, 0)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_positive_assignment_funds_v2::tentative_tests::fixture;
    use misaka_palw_positive_contract::identity::PUBKEY_BYTES;

    #[test]
    fn original_tariff_and_work_follow_all_metadata_receipts_in_either_replay_direction() {
        let (f, ..) = fixture(&[17; PUBKEY_BYTES]);
        let schedule = Digest([14; 64]);
        let poster = AssignmentMetadataReceiptV2 {
            version: 2,
            revision: 1,
            assignment: f.assignment,
            provider: f.authorization.payer,
            purpose: AssignmentMetadataPurposeV2::Admission,
            bytes: 10,
            work: 7,
            fee: 5,
            schedule,
        };
        let join = AssignmentMetadataReceiptV2 { bytes: 4, work: 3, ..poster };
        let retention =
            AssignmentMetadataReceiptV2 { purpose: AssignmentMetadataPurposeV2::FixedMetadataRetention, bytes: 8, work: 2, ..poster };
        for entries in [[poster, join, retention], [retention, join, poster]] {
            let walk = |cap| entries.iter().try_fold(cap, |left, r| receipt_work_left(r, schedule, 10, left));
            assert_eq!(walk(12), Some(0));
            assert_eq!(walk(11), None);
            assert_eq!(walk(13), Some(1));
        }
        for changed in [
            AssignmentMetadataReceiptV2 { schedule: Digest([15; 64]), ..poster },
            AssignmentMetadataReceiptV2 { fee: 0, ..poster },
            AssignmentMetadataReceiptV2 { bytes: 11, ..poster },
        ] {
            assert!(receipt_work_left(&changed, schedule, 10, 12).is_none());
        }
    }

    #[test]
    fn retained_storage_needs_integral_byte_daa_and_bounded_original_work() {
        let (f, ..) = fixture(&[17; PUBKEY_BYTES]);
        let prices = AssignmentFeeScheduleV2 {
            version: 2,
            revision: 1,
            admission: 1,
            per_signature: 2,
            per_admission_byte: 3,
            per_replay_byte: 5,
            per_utxo_write: 6,
            per_retained_byte_daa: 4,
            capital_per_retained_byte: 7,
        };
        let receipt = AssignmentMetadataReceiptV2 {
            version: 2,
            revision: 1,
            assignment: f.assignment,
            provider: f.authorization.payer,
            purpose: AssignmentMetadataPurposeV2::FixedMetadataRetention,
            bytes: 3,
            work: 8,
            fee: 60,
            schedule: prices.id(),
        };
        let possible = |r, limit| possible_retention_charge(&r, &prices, &super::super::tests::RATES, limit).is_some();
        assert!(possible(receipt, 5));
        assert!(possible(AssignmentMetadataReceiptV2 { fee: 12, ..receipt }, 5));
        assert!(!possible(receipt, 4));
        for changed in [
            AssignmentMetadataReceiptV2 { fee: 0, ..receipt },
            AssignmentMetadataReceiptV2 { fee: 56, ..receipt },
            AssignmentMetadataReceiptV2 { work: 7, ..receipt },
            AssignmentMetadataReceiptV2 { purpose: AssignmentMetadataPurposeV2::Admission, ..receipt },
            AssignmentMetadataReceiptV2 { bytes: u64::MAX / 4 + 1, ..receipt },
            AssignmentMetadataReceiptV2 { schedule: Digest([99; 64]), ..receipt },
        ] {
            assert!(!possible(changed, 5));
        }
    }

    #[test]
    fn admission_invoice_is_bounded_by_the_original_tariff_body_and_individual_fee_leg() {
        let (f, ..) = fixture(&[17; PUBKEY_BYTES]);
        let prices = AssignmentFeeScheduleV2 {
            version: 2,
            revision: 1,
            admission: 1,
            per_signature: 2,
            per_admission_byte: 3,
            per_replay_byte: 5,
            per_utxo_write: 6,
            per_retained_byte_daa: 4,
            capital_per_retained_byte: 7,
        };
        let usage = AssignmentPhysicalUsageV2 {
            admission_bytes: 2,
            retained_bytes: 1,
            replay_bytes: 3,
            heap_bytes: 100,
            utxo_writes: 1,
            signatures: 3,
        };
        let invoice = AssignmentMetadataReceiptV2 {
            version: 2,
            revision: 1,
            assignment: f.assignment,
            provider: f.authorization.payer,
            purpose: AssignmentMetadataPurposeV2::Admission,
            bytes: 2,
            fee: 29,
            work: 8,
            schedule: prices.id(),
        };
        let valid = |r, p, cap| check_charge(&r, &prices, &super::super::tests::RATES, 3, p, (3, 2), cap).is_some();
        // Fixed 19, plus two actual replay bytes at 5 each. The
        // third reserved byte is not presumed to have been consumed.
        assert!(valid(invoice, Some(&usage), (34, 0)));
        assert!(valid(AssignmentMetadataReceiptV2 { fee: 34, ..invoice }, Some(&usage), (34, 0)));
        for change in [
            AssignmentMetadataReceiptV2 { fee: 19, ..invoice },
            AssignmentMetadataReceiptV2 { fee: 30, ..invoice },
            AssignmentMetadataReceiptV2 { fee: 39, ..invoice },
            AssignmentMetadataReceiptV2 { work: 7, ..invoice },
            AssignmentMetadataReceiptV2 { bytes: 1, ..invoice },
            AssignmentMetadataReceiptV2 { schedule: prices.reserve_id(), ..invoice },
            AssignmentMetadataReceiptV2 { purpose: AssignmentMetadataPurposeV2::FixedMetadataRetention, ..invoice },
        ] {
            assert!(!valid(change, Some(&usage), (100, 0)));
        }
        assert!(!valid(invoice, None, (28, 0)));
        assert!(!valid(invoice, None, (34, 28)));
        assert!(valid(invoice, None, (34, 29)));
        // J admits one or two writes. The same fee leg and even an
        // identical accrual do not make an impossible split valid.
        for fee in [24, 29, 30, 34, 35, 40] {
            assert!(valid(AssignmentMetadataReceiptV2 { fee, ..invoice }, None, (80, fee)));
        }
        for fee in [25, 31, 36, 39, 41] {
            assert!(!valid(AssignmentMetadataReceiptV2 { fee, ..invoice }, None, (80, fee)));
        }
        let excessive = AssignmentFeeScheduleV2 { per_signature: u64::MAX - 1, ..prices };
        let r = AssignmentMetadataReceiptV2 { schedule: excessive.id(), ..invoice };
        assert!(check_charge(&r, &excessive, &super::super::tests::RATES, 3, Some(&usage), (3, 2), (34, 0)).is_none());
    }

    #[test]
    fn join_admission_respects_both_physical_caps_without_iterating_them() {
        // Compare the arithmetic to every permitted split of small
        // invoices, including shared factors and equal unit prices.
        for replay in 1..=6 {
            for write in 1..=6 {
                for bytes in 1..=4 {
                    for writes in 1..=4 {
                        for variable in 0..=44 {
                            let feasible = (1..=bytes).any(|n| (0..writes).any(|m| n * replay + m * write == variable));
                            assert_eq!(possible_join_charge(variable, replay, write, bytes, writes).is_some(), feasible);
                        }
                    }
                }
            }
        }
        let high = u64::MAX - 1;
        assert!(possible_join_charge(high, 1, 1, 1, high).is_some());
        assert!(possible_join_charge(high, high, high - 1, high, high).is_some());
        assert!(possible_join_charge(high, high - 1, high, high, high).is_none());
        assert!(possible_join_charge(100, 10, 5, 0, 2).is_none());
        assert!(possible_join_charge(100, 10, 5, 10, 0).is_none());
    }
}
