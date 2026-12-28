//! Off-chain preparation of all five payments for the T12 incident. Unspent
//! inputs and mempool conflicts are checked by the payer on the same tip.
//! An accepted seat is authenticated against its receipt instead of requiring
//! an already spent coin to appear as unspent at a later tip.
use super::super::{EnrollmentFence, FeeInput};
use super::*;
use crate::palw_state_v2::{PalwBondKeyV2, PalwBondStatusV2};

pub const REGISTRATION_BYTES: usize = PART.len() + PACKET;

pub struct Payments<'a> {
    params: &'a Params,
    plan: Transport,
    entries: [UtxoEntry; 5],
    frames: [Vec<u8>; 5],
    recorded: [Option<Payment>; 4],
    end: u64,
}
impl<'a> Payments<'a> {
    pub fn review(
        params: &'a Params,
        state: &PalwChainStateV2,
        at: &PalwBlockContextV2,
        id: Hash64,
        registrations: [&[u8]; 4],
        funding: [FeeInput; 5],
        entries: [UtxoEntry; 5],
        total_cap: u64,
        quote: impl FnMut(u64) -> Option<u64>,
    ) -> io::Result<Self> {
        let fence = params.palw_t12_enrollment.as_ref().filter(|f| f.id() == id).ok_or_else(invalid)?;
        let draft = &fence.terms().draft;
        let parent = *state.last_point().ok_or_else(invalid)?;
        if native::native_enrollment(params, parent.daa_score).is_none()
            || native::native_enrollment(params, at.daa_score).is_none()
            || parent.daa_score < draft.terms.valid_from_daa
            || funding.iter().any(|f| state.bond(&PalwBondKeyV2(f.point)).is_some() || state.qf1_supplier_input_reserved(f.point))
            || draft.terms.seats.iter().any(|s| state.bond(&s.bond).is_none_or(|b| !matches!(b.status, PalwBondStatusV2::Active)))
        {
            return Err(invalid());
        }
        let parts = Parts::open(params, state, EnrollmentFence::rule_id(), draft, at)?;
        let mut collection = Enrollment::restore(state, parts)?;
        let recorded = collection.receipts.map(|r| r.map(|r| r.payment));
        for (i, bytes) in registrations.into_iter().enumerate() {
            let packet = bytes.strip_prefix(PART).ok_or_else(invalid)?;
            let fresh = collection.parts.insert(i, packet)?;
            if fresh != recorded[i].is_none() {
                return Err(invalid());
            }
        }
        let plan = collection.parts.preview_transport(
            params,
            || Some(parent),
            funding,
            total_cap,
            |p| funding.iter().position(|f| f.point == *p).map(|i| entries[i].clone()),
            quote,
        )?;
        for (i, selected) in recorded.iter().enumerate() {
            if selected.is_some_and(|p| p.input != funding[i].point || p.tx != plan.ids[i]) {
                return Err(invalid());
            }
        }
        Ok(Self { params, plan, entries, frames: collection.parts.frames()?, recorded, end: draft.enrollment_end })
    }

    pub fn quote(&self) -> &Transport {
        &self.plan
    }
    pub fn ids(&self) -> [Hash64; 5] {
        self.plan.ids
    }
    pub fn selected(&self) -> [bool; 4] {
        self.recorded.map(|p| p.is_some())
    }
    pub fn deadline_exclusive(&self) -> u64 {
        self.end
    }
    pub fn payload(&self, index: usize) -> io::Result<&[u8]> {
        self.frames.get(index).map(Vec::as_slice).ok_or_else(invalid)
    }

    /// Compare fee, mass, change, authorization, exact body and the full
    /// transaction hash (including signatures) of every retained receipt.
    pub fn verify(&self, index: usize, tx: &Transaction) -> io::Result<()> {
        if self.payload(index)? != tx.payload {
            return Err(invalid());
        }
        check_payment(self.params, &self.plan.parent, &self.plan, index, tx, self.entries[index].clone())?;
        let actual = Payment::from_tx(tx)?;
        if self.recorded.get(index).is_some_and(|saved| saved.is_some_and(|p| p != actual)) {
            return Err(invalid());
        }
        Ok(())
    }
}
