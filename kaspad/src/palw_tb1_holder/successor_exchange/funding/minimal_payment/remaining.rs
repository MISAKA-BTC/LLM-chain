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

impl PaymentRoom {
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
