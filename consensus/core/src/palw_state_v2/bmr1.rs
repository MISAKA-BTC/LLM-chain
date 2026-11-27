//! Root the model-specific owner of the existing registry reservation in the
//! same delta as its funding exposure. Untagged genesis reservations retain
//! their original release contract.
pub(super) mod review_hold;
pub(super) mod producer;
pub(super) mod formula;
use super::qf1_terminal_court::{TABLE, key};
use super::*;
use crate::palw_bmr1::{Lot, Purpose, Source};

// The model prefix permits bounded enumeration of outstanding receipt rights.
// The claim row retains its original funding outpoint, quantum count and spent set.
fn receipt_key(model: Hash64, claim: Hash64) -> Vec<u8> {
    let mut bytes = vec![b'U'];
    bytes.extend_from_slice(model.as_byte_slice());
    bytes.extend_from_slice(claim.as_byte_slice());
    bytes
}

impl PalwChainStateV2 {
    pub fn bmr1_receipt_held(&self, id: Hash64, daa: u64) -> bool {
        let Some(route) = &self.kernel_route else { return false };
        let Some(claim) = self.claim(&id) else { return false };
        route.aux.contains_key(&(TABLE, receipt_key(claim.class_id, id)))
            && self.retirement_review(claim.class_id).is_some_and(|review| review.active(daa))
    }
}

pub(super) fn enroll_receipt(builder: &mut TransitionBuilder<'_>, claim: &PalwClaimStateV2, id: Hash64) -> Result<(), PalwStateV2Error> {
    if !builder.extras.private_common_admission {
        return Ok(());
    }
    if builder.state.kernel_route.is_none() {
        return Err(PalwStateV2Error::DeltaMismatch("BMR1 receipt has no native ledger"));
    }
    builder.write_kernel_row_encoded_v1(TABLE, &receipt_key(claim.class_id, id), Some(&claim.bond))
}

pub(super) fn close_receipt(builder: &mut TransitionBuilder<'_>, id: Hash64, next: Option<&PalwClaimStateV2>) -> Result<(), PalwStateV2Error> {
    let Some(route) = &builder.state.kernel_route else { return Ok(()) };
    let Some(old) = builder.state.claim(&id) else { return Ok(()) };
    if !matches!(old.source, PalwClaimSourceV2::FreePrompt { .. }) {
        return Ok(());
    }
    if let Some(claim) = next
        && let PalwClaimSourceV2::FreePrompt { quanta, spent } = &claim.source
        && spent.len() < *quanta as usize
        && !matches!(claim.phase, PalwClaimPhaseV2::Voided { .. })
    {
        return Ok(());
    }
    let k = receipt_key(old.class_id, id);
    if route.aux.contains_key(&(TABLE, k.clone())) {
        builder.write_kernel_row(TABLE, k, None)?;
    }
    Ok(())
}

fn source_key(bond: PalwBondKeyV2) -> Vec<u8> {
    let mut bytes = vec![b'F'];
    bytes.extend_from_slice(bond.0.transaction_id.as_byte_slice());
    bytes.extend_from_slice(&bond.0.index.to_be_bytes());
    bytes
}

fn lot_key(bond: PalwBondKeyV2, index: u64) -> Vec<u8> {
    let mut bytes = source_key(bond);
    bytes[0] = b'L';
    bytes.extend_from_slice(&index.to_be_bytes());
    bytes
}

/// One active duty per role, claim and funding outpoint. Released lots keep
/// their original source and sequence when a redraw binds another duty.
#[derive(Clone, Copy)]
pub(super) enum Duty {
    Executor,
    PanelSeat,
    GateCAttestor,
    Producer,
    ReceiptRights,
    Escrow,
}

impl Duty {
    fn purpose(self) -> Purpose {
        match self {
            Self::Executor | Self::Producer | Self::ReceiptRights | Self::Escrow => Purpose::Mining,
            Self::PanelSeat => Purpose::Panel,
            Self::GateCAttestor => Purpose::GateC,
        }
    }

    fn key(self, claim: Hash64, bond: PalwBondKeyV2) -> Vec<u8> {
        let mut key = Vec::with_capacity(134);
        key.push(b'K');
        key.push(match self {
            Self::Executor => 1,
            Self::PanelSeat => 2,
            Self::GateCAttestor => 3,
            Self::Producer => 4,
            Self::ReceiptRights => 5,
            Self::Escrow => 6,
        });
        key.extend_from_slice(claim.as_byte_slice());
        key.extend_from_slice(bond.0.transaction_id.as_byte_slice());
        key.extend_from_slice(&bond.0.index.to_be_bytes());
        key
    }
}

impl PalwChainStateV2 {
    /// Walk the selected model's active burnable lots in funding/index order.
    /// Reaching the work cap with more rows rejects the whole scope.
    pub fn bmr1_retirement_lot_scope(
        &self,
        model: Hash64,
        limit: u32,
    ) -> Result<crate::palw_bmr1::RetirementLotScope, PalwStateV2Error> {
        use crate::{palw_bmr1::RetirementLotScope, tx::TransactionOutpoint};
        use sha3::{Digest, Sha3_512};
        let refused = PalwStateV2Error::DeltaMismatch;
        let route = self.kernel_route.as_ref().ok_or(refused("BMR1 scope has no native ledger"))?;
        let low = PalwBondKeyV2(TransactionOutpoint::new(Hash64::default(), 0));
        let high = PalwBondKeyV2(TransactionOutpoint::new(Hash64::from_bytes([255; 64]), u32::MAX));
        let rows = route.retirement_lots.range((model, low, 0)..=(model, high, u64::MAX));
        let mut hash = Sha3_512::new().chain_update(b"MISAKA/private/BMR1/retirement-lots/v1").chain_update(model.as_bytes());
        let mut count = 0u32;
        let mut registrant_sompi = 0u128;
        let mut mining_sompi = 0u128;
        let mut previous = None;
        let mut source_subtotal = 0u64;
        for &(_, bond, index) in rows {
            if count == limit {
                return Err(refused("BMR1 lot scope exceeds authorized count"));
            }
            let lot = self.bmr1_lot(bond, index).ok_or(refused("BMR1 indexed lot absent"))?;
            if (lot.model, lot.funding, lot.index) != (model, bond, index) || lot.remaining == 0 {
                return Err(refused("BMR1 index and outstanding lot disagree"));
            }
            let source = self.bmr1_source(bond).ok_or(refused("BMR1 indexed lot has no funding source"))?;
            let backing = self.bond(&bond).ok_or(refused("BMR1 indexed lot has no backing bond"))?;
            if previous != Some(bond) {
                previous = Some(bond);
                source_subtotal = 0;
            }
            source_subtotal = source_subtotal.checked_add(lot.remaining).ok_or(refused("BMR1 source subtotal overflow"))?;
            if source.owner != lot.owner
                || source.funding != bond
                || source.sequence < index
                || backing.operator_id != lot.owner
                || source_subtotal > source.reserved
                || source.reserved > backing.collateral
            {
                return Err(refused("BMR1 lot scope exceeds authenticated funding"));
            }
            match lot.purpose {
                Purpose::Registrant => registrant_sompi += u128::from(lot.remaining),
                Purpose::Mining => mining_sompi += u128::from(lot.remaining),
                _ => return Err(refused("BMR1 verification lot in retirement scope")),
            }
            hash.update(borsh::to_vec(&lot).expect("fixed BMR1 lot"));
            count += 1;
        }
        Ok(RetirementLotScope { digest: Hash64::from_bytes(hash.finalize().into()), count, registrant_sompi, mining_sompi })
    }

    pub fn bmr1_source(&self, bond: PalwBondKeyV2) -> Option<Source> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &source_key(bond))
    }

    pub fn bmr1_lot(&self, bond: PalwBondKeyV2, index: u64) -> Option<Lot> {
        self.kernel_route.as_ref()?.aux_row(TABLE, &lot_key(bond, index))
    }

    pub fn bmr1_registrant_lot(&self, model: Hash64) -> Option<Lot> {
        let (bond, index) = self.kernel_route.as_ref()?.aux_row(TABLE, &key(b'J', &model.as_bytes()))?;
        self.bmr1_lot(bond, index)
    }
}

pub(super) fn registration_exposure(
    builder: &mut TransitionBuilder<'_>,
    model: Hash64,
    bond: PalwBondKeyV2,
    take: bool,
) -> Result<(), PalwStateV2Error> {
    let amount = builder.params.registration_exposure_sompi();
    let pointer = key(b'J', &model.as_bytes());
    if !take && builder.state.bmr1_registrant_lot(model).is_none() && builder.state.effective_common_admission(model).is_none() {
        return Ok(());
    }
    move_hold(builder, model, bond, Purpose::Registrant, pointer, amount, take)
}

pub(super) fn duty_exposure(
    builder: &mut TransitionBuilder<'_>,
    duty: Duty,
    claim: Hash64,
    model: Hash64,
    bond: PalwBondKeyV2,
    amount: u128,
    take: bool,
) -> Result<(), PalwStateV2Error> {
    if !builder.extras.private_common_admission || amount == 0 {
        return Ok(());
    }
    let amount = u64::try_from(amount).map_err(|_| PalwStateV2Error::Overflow("BMR1 duty exceeds collateral width"))?;
    move_hold(builder, model, bond, duty.purpose(), duty.key(claim, bond), amount, take)
}

fn move_hold(
    builder: &mut TransitionBuilder<'_>,
    model: Hash64,
    bond: PalwBondKeyV2,
    purpose: Purpose,
    pointer: Vec<u8>,
    amount: u64,
    take: bool,
) -> Result<(), PalwStateV2Error> {
    let refused = PalwStateV2Error::DeltaMismatch;
    let active: Option<(PalwBondKeyV2, u64)> = builder.state.kernel_route.as_ref().and_then(|r| r.aux_row(TABLE, &pointer));
    let (source, lot) = if take {
        if purpose.subject_to_retirement() && review_hold::scheduled_case(&builder.state, model).is_some() {
            return Err(refused("new mining or registrar lot during retirement review"));
        }
        if active.is_some() {
            return Err(refused("BMR1 duplicate live lot"));
        }
        let backing = builder.state.bond(&bond).ok_or(refused("BMR1 missing lot funding"))?;
        let source =
            builder.state.bmr1_source(bond).unwrap_or(Source { funding: bond, owner: backing.operator_id, reserved: 0, sequence: 0 });
        if source.owner != backing.operator_id || source.funding != bond {
            return Err(refused("BMR1 lot funding identity changed"));
        }
        // The caller owns the ordinary exposure. The lot tags that same reservation.
        let (source, lot) =
            source.reserve(backing.collateral, model, purpose, amount, None).map_err(|_| refused("BMR1 unfunded lot"))?;
        (source, Lot { held: true, ..lot })
    } else {
        let (funding, index) = active.ok_or(refused("BMR1 missing active lot pointer"))?;
        let lot = builder.state.bmr1_lot(funding, index).ok_or(refused("BMR1 missing active lot"))?;
        if lot.funding != bond || lot.model != model || lot.purpose != purpose || lot.remaining != amount {
            return Err(refused("BMR1 release scope mismatch"));
        }
        let source = builder.state.bmr1_source(bond).ok_or(refused("BMR1 missing lot source"))?;
        // The same lifecycle edge that closes the reservation clears its hold.
        if lot.purpose.subject_to_retirement() && let Some(case) = review_hold::scheduled_case(&builder.state, model) {
            (source, review_hold::detach(builder,case,lot)?)
        } else {
            source.end_native_hold(lot).map_err(|_| refused("BMR1 lot release while liable"))?
        }
    };
    builder.write_kernel_row(TABLE, source_key(bond), Some(borsh::to_vec(&source).expect("fixed source")))?;
    builder.write_kernel_row(TABLE, lot_key(bond, lot.index), Some(borsh::to_vec(&lot).expect("fixed lot")))?;
    builder.write_kernel_row(TABLE, pointer, take.then(|| borsh::to_vec(&(bond, lot.index)).expect("fixed lot pointer")))
}
