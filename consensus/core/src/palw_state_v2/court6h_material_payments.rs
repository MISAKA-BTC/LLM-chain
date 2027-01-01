//! One material carrier pays for a whole request, even when several
//! coordinates share its block. A reply is a separate carrier. The optional
//! reference is a real debit when present, never another service grant.
use super::*;
use crate::{
    palw_state_v2::{
        PalwBondKeyV2,
        minimal_review_fee::ownership,
        moe3_award::funding_owner_key,
        qf1_terminal_court::{MATERIAL_PAYMENT, REFERENCE_PAYMENT, supplier_input_key},
    },
    palw_tb1::panel_material::MaterialPayment,
};

fn overlaps(a: MaterialPayment, b: MaterialPayment) -> bool {
    a.input == b.input || a.transaction == b.transaction
}

#[derive(Clone, Copy)]
pub(super) struct Postage {
    carrier: MaterialPayment,
    reference: Option<MaterialPayment>,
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

    fn legs(self) -> impl Iterator<Item = MaterialPayment> {
        std::iter::once(self.carrier).chain(self.reference)
    }

    pub(super) fn independent_of(self, request: Self) -> io::Result<()> {
        if self.legs().any(|a| request.legs().any(|b| overlaps(a, b))) {
            return Err(invalid());
        }
        Ok(())
    }

    // Inspect the accepting state only. A supplier can legitimately pay
    // from its reserved response pair. The existing supplier fold verifies
    // that use and owns the change. A request has no such right.
    pub(super) fn check_live(self, state: &PalwChainStateV2, reply: Option<Hash64>) -> io::Result<()> {
        let route = state.kernel_route.as_ref().ok_or_else(invalid)?;
        for p in self.legs() {
            if let Some(raw) = route.aux.get(&(TABLE, supplier_input_key(p.input))) {
                let owner: Hash64 = borsh::from_slice(raw)?;
                if reply != Some(owner) {
                    return Err(invalid());
                }
            }
            if !ownership::available_for_probe(state, p.input)?
                || state.bond(&PalwBondKeyV2(p.input)).is_some()
                || state.external_payout_reserved(&p.input)?
                || route.aux.contains_key(&(TABLE, funding_owner_key(p.input)))
            {
                return Err(invalid());
            }
        }
        Ok(())
    }

    // Both redo and undo retain the original forward delta. Read the
    // carrier and reference from that delta, including when the undo has
    // already removed them from the selected route.
    pub(super) fn from_delta(route: &PalwKernelRouteStateV1, delta: &PalwStateDeltaV2, applied: bool) -> io::Result<Self> {
        let mut carrier = None;
        let mut reference = None;
        for entry in &delta.entries {
            let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, old, new } = entry else { continue };
            let (block, target) = if let Some(block) = k.strip_prefix(MATERIAL_PAYMENT) {
                (block, &mut carrier)
            } else if let Some(block) = k.strip_prefix(REFERENCE_PAYMENT) {
                (block, &mut reference)
            } else {
                continue;
            };
            if block != delta.point.block.as_byte_slice() || old.is_some() || target.is_some() {
                return Err(invalid());
            }
            *target = Some(new.as_deref().ok_or_else(invalid)?);
        }
        let selected = |prefix: &[u8]| route.aux.get(&(TABLE, key(prefix, delta.point.block))).map(Vec::as_slice);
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
