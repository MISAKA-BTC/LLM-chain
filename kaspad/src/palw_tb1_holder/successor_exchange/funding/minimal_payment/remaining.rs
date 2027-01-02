//! The original payment policy is independent of Job-carrier funding. Its
//! durable debits include still-unselected actions and survive a later fee
//! release, reorg or leadership transfer. Never infer permission from room.
use super::*;
use kaspa_consensus_core::{api::ConsensusApi, palw_fast_final600::offer::JobOfferV1};

#[derive(Debug)]
pub(in crate::palw_tb1_holder::successor_exchange) struct PaymentRoom {
    actions: usize,
    service_sompi: u64,
    carrier_sompi: u64,
    input_sompi: u64,
    signed_bytes: u64,
    expires_exclusive_daa: u64,
}

pub(super) fn debit_bytes(unsigned: &kaspa_consensus_core::tx::Transaction) -> io::Result<u64> {
    // Same two ML-DSA pushes as the live journal. No witness bytes are
    // constructed or made available by a preview.
    u64::try_from(borsh::to_vec(unsigned)?.len())
        .ok()
        .and_then(|n| n.checked_add(3 + 4628 + 3 + 2592))
        .ok_or_else(|| invalid("review payment size overflow"))
}

fn payment_width(point: TransactionOutpoint, payer: Hash64) -> io::Result<u64> {
    use kaspa_consensus_core::{
        constants::{MAX_TX_IN_SEQUENCE_NUM, TX_VERSION},
        mldsa87_primitives::p2pkh_mldsa87_spk,
        palw_minimal_review_v1::fees::PAYLOAD_BYTES,
        subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
        tx::{Transaction, TransactionInput, TransactionOutput},
    };
    // Size-only projection of prepare_minimal_review_fee_carrier: both
    // P2PKH scripts have fixed length. No recipient, allocation, or actual
    // settlement can be inferred from it. Never finalize this shape.
    let script = p2pkh_mldsa87_spk(&payer.as_bytes());
    debit_bytes(&Transaction::new_non_finalized(
        TX_VERSION,
        vec![TransactionInput::new(point, vec![], MAX_TX_IN_SEQUENCE_NUM, 1)],
        vec![TransactionOutput::new(0, script.clone()), TransactionOutput::new(0, script)],
        0,
        SUBNETWORK_ID_PALW_LIFECYCLE.clone(),
        0,
        vec![0; PAYLOAD_BYTES],
    ))
}

#[derive(Debug, PartialEq, Eq)]
pub(in crate::palw_tb1_holder::successor_exchange) struct PaymentGaps {
    actions: u128,
    service_sompi: u128,
    carrier_sompi: u128,
    input_sompi: Option<u128>,
    signed_bytes: u128,
}

impl PaymentGaps {
    pub(in crate::palw_tb1_holder::successor_exchange::funding) fn covered(&self) -> bool {
        self.actions == 0
            && self.service_sompi == 0
            && self.carrier_sompi == 0
            && self.input_sompi == Some(0)
            && self.signed_bytes == 0
    }
}

impl PaymentRoom {
    // Only fresh trial envelopes. Old payment holds are reported
    // separately and their journaled debits are already subtracted.
    pub(in crate::palw_tb1_holder::successor_exchange) fn review_gaps(
        &self,
        actions: u128,
        service: u128,
        carrier: u128,
        inputs: Option<u128>,
        point: TransactionOutpoint,
        payer: Hash64,
    ) -> io::Result<PaymentGaps> {
        let bytes =
            actions.checked_mul(u128::from(payment_width(point, payer)?)).ok_or_else(|| invalid("review series size overflow"))?;
        Ok(PaymentGaps {
            actions: actions.saturating_sub(self.actions as u128),
            service_sompi: service.saturating_sub(u128::from(self.service_sompi)),
            carrier_sompi: carrier.saturating_sub(u128::from(self.carrier_sompi)),
            input_sompi: inputs.map(|n| n.saturating_sub(u128::from(self.input_sompi))),
            signed_bytes: bytes.saturating_sub(u128::from(self.signed_bytes)),
        })
    }

    pub(super) fn covers(&self, record: &Record) -> bool {
        self.actions != 0
            && record.service_sompi <= self.service_sompi
            && record.fee_sompi <= self.carrier_sompi
            && record.input_sompi <= self.input_sompi
            && record.signed_bytes <= self.signed_bytes
            && record.admitted_daa < self.expires_exclusive_daa
    }
}

impl Policy {
    pub(super) fn remaining(&self) -> io::Result<PaymentRoom> {
        let t = &self.terms;
        let overflow = || invalid("minimal payment counters exceed the original grant");
        Ok(PaymentRoom {
            actions: (t.maximum_actions as usize).checked_sub(self.rows.len()).ok_or_else(overflow)?,
            service_sompi: t.maximum_service_sompi.checked_sub(self.service).ok_or_else(overflow)?,
            carrier_sompi: t.maximum_total_fees_sompi.checked_sub(self.fees).ok_or_else(overflow)?,
            input_sompi: t.maximum_reserved_input_sompi.checked_sub(self.inputs).ok_or_else(overflow)?,
            signed_bytes: t.maximum_signed_bytes.checked_sub(self.bytes).ok_or_else(overflow)?,
            expires_exclusive_daa: t.expires_daa,
        })
    }

    pub(in crate::palw_tb1_holder::successor_exchange::funding) fn quote_room(
        &self,
        params: &Params,
        native: &dyn ConsensusApi,
        tip: Hash64,
        epoch: u64,
        daa: u64,
        offer: &JobOfferV1,
    ) -> io::Result<Option<PaymentRoom>> {
        if self.payer() != kaspa_hashes::blake2b_512_address_payload(&offer.original_fee.payer_key)
            || offer.profile != self.terms.profile
            || !(self.terms.not_before_daa..self.terms.expires_daa).contains(&daa)
            || !self.permits(native, tip, epoch, offer.lease)?
        {
            return Ok(None);
        }
        self.check_params(params)?;
        let root = self.debits.directory();
        let _writer = recovery::writer(root)?;
        let next = self.rows.len();
        let raw = bounded_packet(&root.join("autonomous-minimal-review-payments-v2.json"), 1 << 20)?
            .ok_or_else(|| invalid("missing minimal payment policy"))?;
        // Do not repair or issue payment records from a Job preview. The
        // payment lane owns append recovery and checks each actual quote.
        if hash(&raw) != self.authority
            || root.join(format!("resident-prepared-v1-{}", self.id)).try_exists()?
            || root.join(format!("minimal-payment-reservation-{}-{next}", self.id)).try_exists()?
            || root.join(format!("minimal-payment-commit-v1-{}-{next}", self.id)).try_exists()?
        {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        if let Some(last) = next.checked_sub(1) {
            let (&action, _) = self.indices.iter().find(|(_, i)| **i == last).ok_or_else(|| invalid("missing payment cursor"))?;
            self.verify_row(root, action)?;
        }
        self.remaining().map(Some)
    }
}

#[test]
fn missing_input_observation_or_any_gap_blocks_fresh_review() {
    let mut gaps = PaymentGaps { actions: 0, service_sompi: 0, carrier_sompi: 0, input_sompi: None, signed_bytes: 0 };
    assert!(!gaps.covered());
    gaps.input_sompi = Some(0);
    assert!(gaps.covered());
    for row in [
        PaymentGaps { actions: 1, ..gaps },
        PaymentGaps { service_sompi: 1, ..gaps },
        PaymentGaps { carrier_sompi: 1, ..gaps },
        PaymentGaps { input_sompi: Some(1), ..gaps },
        PaymentGaps { signed_bytes: 1, ..gaps },
    ] {
        assert!(!row.covered());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payment_preview_and_actual_new_debit_share_original_limits_without_drain_extension() {
        let room = PaymentRoom {
            actions: 1,
            service_sompi: 7,
            carrier_sompi: 2,
            input_sompi: 51,
            signed_bytes: 101,
            expires_exclusive_daa: 10,
        };
        let h = Hash64::from_u64_word(1);
        let r = Record {
            action: h,
            binding: h,
            offer: h,
            lease: h,
            allocation: h,
            input: TransactionOutpoint::new(h, 1),
            input_sompi: 51,
            service_sompi: 7,
            fee_sompi: 2,
            signed_bytes: 101,
            admitted_daa: 9,
        };
        assert!(room.covers(&r));
        let width = u128::from(payment_width(r.input, h).unwrap());
        assert!(width > 7226);
        assert_eq!(
            room.review_gaps(1, 7, 2, None, r.input, h).unwrap(),
            PaymentGaps { actions: 0, service_sompi: 0, carrier_sompi: 0, input_sompi: None, signed_bytes: width - 101 }
        );
        assert_eq!(
            room.review_gaps(2, 6, 5, Some(60), r.input, h).unwrap(),
            PaymentGaps { actions: 1, service_sompi: 0, carrier_sompi: 3, input_sompi: Some(9), signed_bytes: 2 * width - 101 }
        );
        assert!(room.review_gaps(u128::MAX, 0, 0, None, r.input, h).is_err());
        for change in 0..5 {
            let mut next = r.clone();
            match change {
                0 => next.service_sompi += 1,
                1 => next.fee_sompi += 1,
                2 => next.input_sompi += 1,
                3 => next.signed_bytes += 1,
                _ => next.admitted_daa += 1,
            }
            assert!(!room.covers(&next));
        }
        assert!(!PaymentRoom { actions: 0, ..room }.covers(&r));
    }
}
