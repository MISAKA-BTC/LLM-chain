//! Root the model-specific owner of the existing registry reservation in the
//! same delta as its funding exposure. Untagged genesis reservations retain
//! their original release contract.
use super::qf1_terminal_court::{TABLE, key};
use super::*;
use crate::palw_bmr1::{Lot, Purpose, Source};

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
}

impl Duty {
    fn purpose(self) -> Purpose {
        match self {
            Self::Executor => Purpose::Mining,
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
        });
        key.extend_from_slice(claim.as_byte_slice());
        key.extend_from_slice(bond.0.transaction_id.as_byte_slice());
        key.extend_from_slice(&bond.0.index.to_be_bytes());
        key
    }
}

impl PalwChainStateV2 {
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
        source.end_native_hold(lot).map_err(|_| refused("BMR1 lot release while liable"))?
    };
    builder.write_kernel_row(TABLE, source_key(bond), Some(borsh::to_vec(&source).expect("fixed source")))?;
    builder.write_kernel_row(TABLE, lot_key(bond, lot.index), Some(borsh::to_vec(&lot).expect("fixed lot")))?;
    builder.write_kernel_row(TABLE, pointer, take.then(|| borsh::to_vec(&(bond, lot.index)).expect("fixed lot pointer")))
}
