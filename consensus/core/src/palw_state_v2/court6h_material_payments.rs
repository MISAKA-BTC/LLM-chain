//! One material carrier pays for a whole request, even when several
//! coordinates share its block. A reply is a separate carrier. The optional
//! reference is a real debit when present, never another service grant.
use super::*;
use crate::{
    palw_state_v2::{
        PalwBondKeyV2,
        minimal_review_fee::ownership,
        moe3_award::funding_owner_key,
        qf1_terminal_court::{MATERIAL_PAYMENT, REFERENCE_PAYMENT, supplier_input_key, supplier_inputs},
    },
    palw_tb1::panel_material::MaterialPayment,
};

fn overlaps(a: MaterialPayment, b: MaterialPayment) -> bool {
    a.input == b.input || a.transaction == b.transaction
}

#[derive(Clone, Copy)]
pub(super) struct Postage {
    pub(super) carrier: MaterialPayment,
    pub(super) reference: Option<MaterialPayment>,
}

impl Postage {
    pub(super) fn new(payment: Option<MaterialPayment>, reference: Option<MaterialPayment>) -> io::Result<Self> {
        let carrier = payment.ok_or_else(invalid)?;
        if carrier.fee == 0 || reference.is_some_and(|r| r.fee == 0 || overlaps(r, carrier)) {
            return Err(invalid());
        }
        Ok(Self { carrier, reference })
    }

    pub(super) fn read_at(route: &PalwKernelRouteStateV1, block: Hash64) -> io::Result<Self> {
        Self::new(read(route, MATERIAL_PAYMENT, block)?, read(route, REFERENCE_PAYMENT, block)?)
    }

    pub(super) fn legs(self) -> impl Iterator<Item = MaterialPayment> {
        std::iter::once(self.carrier).chain(self.reference)
    }

    pub(super) fn independent_of(self, request: Self) -> io::Result<()> {
        if self.legs().any(|a| request.legs().any(|b| overlaps(a, b))) {
            return Err(invalid());
        }
        Ok(())
    }

    pub(super) fn check_reserved_pair(
        self,
        funding: crate::palw_tb1::material_supplier::SupplierFunding,
        payer: Hash64,
    ) -> io::Result<()> {
        let pair = [self.carrier, self.reference.ok_or_else(invalid)?];
        if pair.iter().enumerate().any(|(i, p)| p.input != funding.inputs[i] || p.payer != payer || p.fee > funding.fees[i]) {
            return Err(invalid());
        }
        Ok(())
    }

    // A voluntary third-party reply can use its own inputs. Once either
    // reserved input is used, the existing supplier fold must be able to
    // assign both change outputs to this exact request's supplier.
    pub(super) fn check_live(self, state: &PalwChainStateV2, reply: Option<(Hash64, Hash64)>) -> io::Result<()> {
        let route = state.kernel_route.as_ref().ok_or_else(invalid)?;
        let mut reserved = false;
        for p in self.legs() {
            if let Some(raw) = route.aux.get(&(TABLE, supplier_input_key(p.input))) {
                let owner: Hash64 = borsh::from_slice(raw)?;
                if reply.map(|r| r.0) != Some(owner) {
                    return Err(invalid());
                }
                reserved = true;
            }
            if !ownership::available_for_probe(state, p.input)?
                || state.bond(&PalwBondKeyV2(p.input)).is_some()
                || state.external_payout_reserved(&p.input)?
                || route.aux.contains_key(&(TABLE, funding_owner_key(p.input)))
            {
                return Err(invalid());
            }
        }
        if reserved {
            let (claim, actor) = reply.ok_or_else(invalid)?;
            if !supplier_inputs::minimal_source(route, claim)? {
                return Ok(());
            }
            let (terms, funding) = supplier_inputs::pair(route, claim, true)?;
            let liability = state.qf1_material_request_supplier(claim, actor).ok_or_else(invalid)?;
            if state.qf1_supplier_liability(claim) != Some(liability)
                || (liability.1, liability.2) != (terms.bond, terms.lot)
                || state.qf1_deadlines(claim).is_none()
            {
                return Err(invalid());
            }
            let owner = state.bond(&terms.bond).ok_or_else(invalid)?;
            self.check_reserved_pair(funding, kaspa_hashes::blake2b_512_address_payload(&owner.pubkey))?;
        }
        Ok(())
    }

    // Both redo and undo retain the original forward delta. Read the
    // carrier and reference from that delta, including when the undo has
    // already removed them from the selected route.
    pub(super) fn from_entries(
        route: &PalwKernelRouteStateV1,
        at: Hash64,
        entries: &[PalwDeltaEntryV2],
        applied: bool,
    ) -> io::Result<Self> {
        let mut carrier = None;
        let mut reference = None;
        for entry in entries {
            let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, old, new } = entry else { continue };
            let (block, target) = if let Some(block) = k.strip_prefix(MATERIAL_PAYMENT) {
                (block, &mut carrier)
            } else if let Some(block) = k.strip_prefix(REFERENCE_PAYMENT) {
                (block, &mut reference)
            } else {
                continue;
            };
            if block != at.as_byte_slice() || old.is_some() || target.is_some() {
                return Err(invalid());
            }
            *target = Some(new.as_deref().ok_or_else(invalid)?);
        }
        let selected = |prefix: &[u8]| route.aux.get(&(TABLE, key(prefix, at))).map(Vec::as_slice);
        let current = (selected(MATERIAL_PAYMENT), selected(REFERENCE_PAYMENT));
        // After undo neither debit may remain. When present, the selected
        // pair must be byte-for-byte the one journaled on this edge.
        let expected = if applied { (carrier, reference) } else { (None, None) };
        if current != expected {
            return Err(invalid());
        }
        Self::new(carrier.map(borsh::from_slice).transpose()?, reference.map(borsh::from_slice).transpose()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_tb1::material_supplier::{AttributionPolicy, SupplierFunding};
    use crate::tx::TransactionOutpoint;

    #[test]
    fn reserved_reply_requires_both_current_legs_in_signed_order_with_their_own_caps() {
        let h = Hash64::from_u64_word;
        let payer = h(1);
        let carrier = MaterialPayment { transaction: h(2), input: TransactionOutpoint::new(h(3), 0), payer, fee: 4 };
        let reference = MaterialPayment { transaction: h(4), input: TransactionOutpoint::new(h(3), 1), payer, fee: 6 };
        let funding = SupplierFunding {
            attribution: AttributionPolicy { from_daa: 1, inclusion_delay_daa: 1, protected_pair_mass: 2, relay_sompi_per_kg: 1 },
            inputs: [carrier.input, reference.input],
            fees: [5, 6],
            reuse_response_change: true,
        };
        let check = |a, b| Postage::new(Some(a), b).unwrap().check_reserved_pair(funding, payer);
        check(carrier, Some(reference)).unwrap();
        assert!(check(carrier, None).is_err());
        assert!(check(reference, Some(carrier)).is_err());
        for changed in [
            MaterialPayment { fee: 7, ..reference },
            MaterialPayment { payer: h(5), ..reference },
            MaterialPayment { input: TransactionOutpoint::new(h(6), 0), ..reference },
        ] {
            assert!(check(carrier, Some(changed)).is_err());
        }
    }
}
