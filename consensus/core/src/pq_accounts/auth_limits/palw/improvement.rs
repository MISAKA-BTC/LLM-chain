//! The historical improvement objects can ride before their fence.
//! Pricing is independent of the acceptance walk's decision to drop a
//! row, and cannot open the improvement protocol or its payment sink.
use super::{
    KEY, PALW_LIFECYCLE_TX_VERSION_V2, Usage, collection, invalid,
    material::{signature, skip},
    seats, take,
};
use crate::{
    palw_improve_artifact_v1::PalwTirArtifactRefV1, palw_improve_candidate_v1::PalwCandidateSubmissionV1,
    palw_improve_material_v1 as material, palw_improve_state_v1 as state, pq_accounts::auth_limits::Block,
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE, tx::Transaction,
};
use std::io;

pub(super) fn price(tag: u8, mut body: &[u8]) -> io::Result<Usage> {
    match tag {
        70 => skip::<state::PalwImprovementPolicySetV1>(&mut body)?,
        71 => skip::<material::PalwHardCaseV1>(&mut body)?,
        72 => skip::<material::PalwDataUseOptInV1>(&mut body)?,
        73 => skip::<material::PalwSetterSetCommitmentV1>(&mut body)?,
        74 => skip::<material::PalwSetterSetRevealV1>(&mut body)?,
        75 => skip::<material::PalwSetterKeysRevealV1>(&mut body)?,
        76 => skip::<material::PalwDatasetV1>(&mut body)?,
        77 => skip::<material::PalwTeachingArtifactCommitV1>(&mut body)?,
        78 => skip::<material::PalwTeachingArtifactV1>(&mut body)?,
        79 => {
            // A licence carries the key; other signed objects resolve
            // it from the claim, line owner or specified bond.
            take(&mut body, 64)?;
            if collection(&mut body, 1)? != KEY {
                return Err(invalid());
            }
            take(&mut body, 64)?;
            collection(&mut body, 2)?;
            take(&mut body, 1 + 8 + 8)?;
        }
        80 => skip::<PalwCandidateSubmissionV1>(&mut body)?,
        81 => skip::<state::PalwLineageRollbackV1>(&mut body)?,
        82 => skip::<state::PalwImprovementPoolFundingV1>(&mut body)?,
        86 => skip::<material::PalwCaseKeyRevealV1>(&mut body)?,
        _ => return Err(invalid()),
    }
    if matches!(tag, 71 | 73 | 76 | 77 | 80 | 81) {
        take(&mut body, 64 + 4)?; // explicit submitter, setter, registrant, teacher or filer
    }
    let cost = if matches!(tag, 74 | 75 | 78 | 82 | 86) {
        Usage::default() // commitment openings and deposits have no signature
    } else {
        signature(&mut body)?;
        seats(1)?
    };
    if !body.is_empty() {
        return Err(invalid());
    }
    Ok(cost)
}

impl Block {
    /// After the static reservation. Only a composite takes the same
    /// admission sizing slot as a TIR registration. palw_accept checks
    /// its submitter before the ordinary object validator checks again.
    pub fn reserve_improvement_candidate_v1(&mut self, tx: &Transaction, active: bool) -> io::Result<()> {
        use borsh::BorshDeserialize;
        if !active || tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE {
            return Ok(());
        }
        let Some(mut body) =
            tx.payload.strip_prefix(&PALW_LIFECYCLE_TX_VERSION_V2.to_le_bytes()).and_then(|row| row.strip_prefix(&[80]))
        else {
            return Ok(());
        };
        take(&mut body, 64 + 8 + 64)?; // line, epoch, class
        // Both artifact variants have fixed fields, no vector allocations.
        if PalwTirArtifactRefV1::deserialize(&mut body)?.composite().is_some() {
            self.reserve_ml_recheck(tx, 1)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
