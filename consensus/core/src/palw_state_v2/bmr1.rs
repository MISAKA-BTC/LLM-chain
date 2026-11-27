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
    daa: u64,
    take: bool,
) -> Result<(), PalwStateV2Error> {
    let refused = PalwStateV2Error::DeltaMismatch;
    let amount = builder.params.registration_exposure_sompi();
    let existing = builder.state.bmr1_registrant_lot(model);
    let (source, lot) = if take {
        if existing.is_some() {
            return Err(refused("BMR1 duplicate live registrant lot"));
        }
        let backing = builder.state.bond(&bond).ok_or(refused("BMR1 missing registration funding"))?;
        let source =
            builder.state.bmr1_source(bond).unwrap_or(Source { funding: bond, owner: backing.operator_id, reserved: 0, sequence: 0 });
        if source.owner != backing.operator_id || source.funding != bond {
            return Err(refused("BMR1 registrant funding identity changed"));
        }
        // Registration already tested all legacy obligations, the price and
        // the registration burn against this bond. Tag that same reservation.
        let (source, lot) = source
            .reserve(backing.collateral, model, Purpose::Registrant, amount, None)
            .map_err(|_| refused("BMR1 unfunded registrant lot"))?;
        (source, Lot { held: true, ..lot })
    } else {
        let Some(lot) = existing else {
            if builder.state.effective_common_admission(model).is_some() {
                return Err(refused("BMR1 approved model lacks registrant reservation"));
            }
            return Ok(());
        };
        if lot.funding != bond || lot.model != model || lot.purpose != Purpose::Registrant || lot.remaining != amount {
            return Err(refused("BMR1 registry release scope mismatch"));
        }
        let source = builder.state.bmr1_source(bond).ok_or(refused("BMR1 missing registry source"))?;
        // This native lifecycle edge ends the registry hold. Unrelated claim
        // holds remain in their own ledger. The authenticated class transition
        // is the only caller that can clear this hold.
        source
            .release(Lot { held: false, ..lot }, daa, false, lot.sequence)
            .map_err(|_| refused("BMR1 registry release while liable"))?
    };
    builder.write_kernel_row(TABLE, source_key(bond), Some(borsh::to_vec(&source).expect("fixed source")))?;
    builder.write_kernel_row(TABLE, lot_key(bond, lot.index), Some(borsh::to_vec(&lot).expect("fixed lot")))?;
    builder.write_kernel_row(
        TABLE,
        key(b'J', &model.as_bytes()),
        take.then(|| borsh::to_vec(&(bond, lot.index)).expect("fixed lot pointer")),
    )
}
