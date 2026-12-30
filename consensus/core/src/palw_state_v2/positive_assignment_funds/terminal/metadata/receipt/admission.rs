//! Necessary checks on recovered writer DATA. The original schedule and
//! actual admission constrain the invoice. This is not evidence of how many
//! bytes were replayed: only the signed catalogue owner may supply those.
use super::*;
use crate::palw_positive_assignment_material_v2::AssignmentAdmissionMaterialV2;
use crate::palw_positive_court_v2::coordinator::assignment_body::AssignmentBodyLimitsV2;

fn check_charge(
    receipt: &AssignmentMetadataReceiptV2,
    prices: &AssignmentFeeScheduleV2,
    schedule: &AssignmentWorkScheduleV2,
    signatures: u64,
    poster: Option<&AssignmentPhysicalUsageV2>,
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
    if writes == 0 || variable < prices.per_replay_byte {
        return None;
    }
    if let Some(usage) = poster {
        if usage.admission_bytes != receipt.bytes
            || usage.signatures != signatures
            || variable % prices.per_replay_byte != 0
            || variable / prices.per_replay_byte > usage.replay_bytes
        {
            return None;
        }
    }
    Some(())
}

impl AssignmentAdmissionMaterialV2 {
    pub(in crate::palw_state_v2) fn check_admission_charge_v2(
        &self,
        receipt: &AssignmentMetadataReceiptV2,
        body: &[u8],
        personal: Option<(u64, u64)>,
    ) -> Option<()> {
        receipt.check_shape(self.assignment).ok()?;
        let policy = &self.assignment_policy;
        let summary = scan_assignment_body_v2(body, AssignmentBodyLimitsV2::from_policy(policy).ok()?).ok()?;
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
        let valid = |r, p, cap| check_charge(&r, &prices, &super::super::tests::RATES, 3, p, cap).is_some();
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
        let excessive = AssignmentFeeScheduleV2 { per_signature: u64::MAX - 1, ..prices };
        let r = AssignmentMetadataReceiptV2 { schedule: excessive.id(), ..invoice };
        assert!(check_charge(&r, &excessive, &super::super::tests::RATES, 3, Some(&usage), (34, 0)).is_none());
    }
}
