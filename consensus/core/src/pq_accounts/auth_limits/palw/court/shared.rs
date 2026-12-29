//! Shared Court operations. Several of these statements are checked
//! independently by the lifecycle validator and the state transition.
use super::{BOND, Hash64, PalwBondKeyV2, PalwStepBindingV2, collection, invalid, signature, skip, take};
use crate::{
    palw_constraint_stream_carriage_v1 as stage, palw_court_family_material_v1 as family,
    palw_court_shared_material_intake_v1 as intake, palw_court_shared_op_carriage_v1 as shared,
    palw_freeprompt_v3::PalwFreePromptJobV3, palw_step_leg::PalwStepOpeningV1,
};
use std::io;

fn operation(body: &mut &[u8]) -> io::Result<usize> {
    match take(body, 1)?[0] {
        0 => {
            take(body, 64 + 8)?;
            if !(1..=shared::PALW_SHARED_COURT_BODY_MAX_BYTES_V1).contains(&collection(body, 1)?) {
                return Err(invalid());
            }
        }
        1 => {
            take(body, 2 * 64)?;
            if collection(body, 4)? > shared::PALW_SHARED_COURT_MAX_IDS_V1 {
                return Err(invalid());
            }
        }
        2 => {
            // validate_authority_v1 and request_inner both verify the intent.
            take(body, 64 + 2 + 64 + 8 + 64 + BOND)?;
            signature(body)?;
            return Ok(2);
        }
        // Numerical (3) may re-open stored roots and ancestor rounds.
        // Do not treat it like the unsigned Body or the flat Request.
        4 => {
            take(body, 1 + 64)?;
        }
        _ => return Err(invalid()),
    }
    Ok(0)
}

fn movement(body: &mut &[u8]) -> io::Result<usize> {
    skip::<crate::palw_constraint_stream_court_v1::PalwConstraintStreamPhaseV1>(body)?;
    let grant = body.first() == Some(&22);
    if grant {
        // The credited receipt is matched by digest. The grant itself
        // is verified anew by history_control_v1 at the original seat.
        take(body, 1 + 2 + 64 + BOND + 8 + 2 * 64)?;
        signature(body)?;
        skip::<(Hash64, crate::palw_panel_v2::PalwReceiptVerdictV2, PalwBondKeyV2, u64)>(body)?;
        signature(body)?;
    } else {
        skip::<stage::PalwConstraintStreamActionV1>(body)?;
    }
    signature(body)?;
    // A delegated answer may require a second key, reserved by the
    // selected prefix before the first attempt (ChunkBudget::admit_court).
    Ok(if grant { 2 } else { 1 })
}

pub(super) fn checks(tag: u8, body: &mut &[u8]) -> io::Result<usize> {
    match tag {
        178 => return operation(body),
        250 => {
            skip::<(u16, Hash64, family::FamilyMaterialTargetV1, PalwBondKeyV2, family::FamilyMaterialActionV1)>(body)?;
            signature(body)?;
            return Ok(2); // admission and apply_family_material_v1
        }
        255 => {
            skip::<(u16, Hash64, Hash64, intake::MaterialTargetV1, PalwBondKeyV2, intake::MaterialActionV1)>(body)?;
            signature(body)?;
            return Ok(2); // admission and material_intake_inner
        }
        _ => {}
    }
    take(body, 2 + 64 + BOND + 8)?;
    match tag {
        165 => {
            skip::<(PalwStepBindingV2, Option<Box<PalwFreePromptJobV3>>, crate::palw_step_refute::PalwTiledDecodePinV1)>(body)?;
            skip::<(Option<u32>, u32, PalwStepOpeningV1, Option<stage::PalwAuxiliaryPublicCourtSeedV1>)>(body)?;
        }
        166 => skip::<(Hash64, u32, bool, u32, PalwStepOpeningV1)>(body)?,
        167 => {
            take(body, 64)?;
            return movement(body);
        }
        168 => skip::<(Hash64, u32, Option<Box<PalwFreePromptJobV3>>, stage::PalwNativeSeedFamilyV1)>(body)?,
        _ => return Err(invalid()),
    }
    signature(body)?;
    if tag == 165 {
        skip::<Option<stage::PalwRetainedCourtProfileV1>>(body)?;
    }
    Ok(1)
}
