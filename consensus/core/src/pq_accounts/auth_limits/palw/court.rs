//! Direct Court carriers. Resolve ownership, windows and original claim
//! terms in palw_validate/court and the native fold, never in this quote.
use super::{
    Usage, collection, invalid,
    material::{signature, skip},
    seats, take,
};
use crate::{
    Hash64,
    palw_artifact::PalwArtifactOpeningV1,
    palw_attn_court_v1 as attn, palw_attn_dissect as rounds, palw_bisect as bisect,
    palw_court_v2::PalwCourtVerdictProofV2,
    palw_da_rcore_v1::PalwDaUnitV1,
    palw_held_da_v1::{PalwHeldDisclosureV1, PalwHeldMissingV1},
    palw_legacy_held_da_v2::{PalwLegacyHeldAnswerV2, PalwLegacyHeldUnitV2},
    palw_legacy_public_filer_v1 as dispute,
    palw_state_v2::{PalwBondKeyV2, PalwCourtSideV1, PalwCourtVerdictV2},
    palw_step_leg::PalwStepBindingV2,
    palw_tir_dissect_v1 as tir, palw_tir_position_terminal_v2 as position,
};
use std::io;

mod shared;
#[cfg(test)]
mod tests;

const BOND: usize = 64 + 4;
const ACCUSATION: usize = 2 + 3 * 64 + 2 * BOND;

// Parse exactly the fields *before* the final signature. Signature
// lengths are checked at their own offsets, never guessed from a tail.
fn statement(tag: u8, body: &mut &[u8]) -> io::Result<()> {
    match tag {
        7 => skip::<(Hash64, Hash64, PalwBondKeyV2, bisect::PalwBisectSpaceV1, u64)>(body)?,
        9 => skip::<(Hash64, bisect::PalwBisectDisclosureV1)>(body)?,
        10 => skip::<(Hash64, bisect::PalwBisectVerdictV1)>(body)?,
        17 => skip::<(Hash64, u32, PalwBondKeyV2)>(body)?,
        19 => {
            skip::<(Hash64, PalwCourtSideV1)>(body)?;
            let n = take(body, 1)?[0];
            if n == 0 || collection(body, 64)? != usize::from(n) {
                return Err(invalid());
            }
            skip::<(Hash64, PalwCourtVerdictV2)>(body)?;
        }
        21 | 42 | 57 => {
            skip::<(Hash64, rounds::PalwAttnRootClaimV1, u8, PalwStepBindingV2, attn::PalwAttnRowOpeningV1)>(body)?;
            if tag != 21 {
                skip::<attn::PalwAttnCheckpointAnchorV1>(body)?;
            }
            if tag == 57 {
                collection(body, 64)?;
            }
            skip::<Vec<PalwArtifactOpeningV1>>(body)?;
        }
        22 => skip::<(Hash64, rounds::PalwAttnDissectRoundV1)>(body)?,
        23 => skip::<(Hash64, attn::PalwAttnDissectChoiceV1)>(body)?,
        38 | 159 => {
            take(body, ACCUSATION + 8)?;
            skip::<crate::palw_step_refute::PalwExecutionStepRefutationV1>(body)?;
            skip::<Vec<PalwArtifactOpeningV1>>(body)?;
            skip::<Option<crate::palw_prompt_ids_v1::PalwPromptIdsOpeningV1>>(body)?;
        }
        43 => {
            take(body, ACCUSATION)?;
            skip::<(PalwStepBindingV2, attn::PalwAttnCheckpointAnchorV1, attn::PalwAttnChunkOpeningV1)>(body)?;
            skip::<(u8, u16, u32, Vec<attn::PalwAttnRowOpeningV1>)>(body)?;
        }
        44 => skip::<(u16, Hash64, PalwHeldMissingV1, PalwBondKeyV2, PalwStepBindingV2)>(body)?,
        45 => skip::<(u16, Hash64, PalwHeldMissingV1, PalwStepBindingV2, PalwHeldDisclosureV1)>(body)?,
        62 | 88 => {
            take(body, ACCUSATION)?;
            skip::<(PalwCourtVerdictV2, PalwCourtVerdictProofV2)>(body)?;
        }
        64 => skip::<(Hash64, tir::PalwTirRootClaimV1, u8)>(body)?,
        65 => skip::<(Hash64, tir::PalwTirDissectRoundV1)>(body)?,
        66 => skip::<(Hash64, tir::PalwTirDissectChoiceV1)>(body)?,
        67 | 83 => skip::<(Hash64, PalwDaUnitV1, PalwBondKeyV2)>(body)?,
        69 => skip::<(Hash64, crate::palw_gen_close_v1::PalwGenRootClaimV1, u8)>(body)?,
        89 => skip::<(Hash64, crate::palw_improve_eval_court_v1::PalwEvalRootClaimV1, u8)>(body)?,
        90 => {
            take(body, ACCUSATION + 8 + 1)?;
            collection(body, 64)?;
            take(body, 64)?;
        }
        91 => skip::<(Hash64, u16, u16)>(body)?,
        154 => skip::<dispute::PalwDisputeReservationV1>(body)?,
        155 => skip::<(Hash64, PalwBondKeyV2)>(body)?,
        156 => skip::<dispute::PalwDisputeReacquireV1>(body)?,
        157 => skip::<(u16, Hash64, PalwLegacyHeldUnitV2, PalwBondKeyV2, PalwStepBindingV2)>(body)?,
        158 => skip::<(u16, Hash64, PalwLegacyHeldUnitV2, PalwStepBindingV2, PalwLegacyHeldAnswerV2, PalwBondKeyV2)>(body)?,
        160 => {
            skip::<(u16, Hash64, PalwLegacyHeldUnitV2, PalwBondKeyV2, u32, u64)>(body)?;
            let n = collection(body, 64)?;
            if !(1..=usize::from(crate::palw_legacy_answer_chunks_v2::PALW_LEGACY_ANSWER_MAX_CHUNKS_V2)).contains(&n) {
                return Err(invalid());
            }
            take(body, 64)?;
        }
        162 => {
            take(body, 2 + 64 + BOND + 8)?;
            skip::<crate::palw_offence_v1::PalwOffenceKindV1>(body)?;
            take(body, BOND + 64 + 4 + 8 + 4)?;
            if !(1..=crate::palw_terminal_carriage_v1::PALW_TERMINAL_MAX_PARTS_V1).contains(&collection(body, 64)?) {
                return Err(invalid());
            }
        }
        201 => skip::<position::PalwTirPositionDissectionV2>(body)?,
        203 => skip::<(Hash64, tir::PalwTirLookaheadDisclosureV2)>(body)?,
        204 => skip::<(tir::PalwTirLookaheadDisclosureV2, tir::PalwTirChoicePathV2)>(body)?,
        230 => skip::<crate::palw_court_model_scope_routes_v1::readiness_root::SeatReadinessRootV1>(body)?,
        231 => skip::<crate::palw_court_model_scope_routes_v1::readiness_disclosure::PalwD2DisclosureDemandV1>(body)?,
        232 => skip::<crate::palw_court_model_scope_routes_v1::readiness_disclosure::PalwD2DisclosureAnswerV1>(body)?,
        243 => {
            take(body, ACCUSATION + 8)?;
            skip::<crate::palw_step_refute::memory_v2::PalwGdnStepRefutationV2>(body)?;
            skip::<Vec<PalwArtifactOpeningV1>>(body)?;
        }
        244 => match take(body, 1)?[0] {
            0 => skip::<crate::palw_router_binding_v2::PalwRouterBindingDeclarationV2>(body)?,
            1 => {
                take(body, ACCUSATION)?;
                skip::<crate::palw_memory_routing_v2::PalwMemoryRoutingEvidenceV2>(body)?;
                skip::<Vec<PalwArtifactOpeningV1>>(body)?;
            }
            _ => return Err(invalid()),
        },
        _ => return Err(invalid()),
    }
    Ok(())
}

pub(super) fn price(tag: u8, mut body: &[u8]) -> io::Result<Usage> {
    let checks = match tag {
        8 => {
            skip::<(Hash64, PalwCourtVerdictV2, PalwCourtVerdictProofV2)>(&mut body)?;
            0
        }
        20 => {
            // The signed declaration binds the chunks. Assembly runs
            // adjudication, not another signature check.
            skip::<(Hash64, PalwCourtSideV1, u8, Vec<u8>)>(&mut body)?;
            0
        }
        161 | 163 => {
            super::chunks::court::part(tag, &mut body)?;
            0 // only the completing carrier reopens an inner signature
        }
        165..=168 | 178 | 250 | 255 => shared::checks(tag, &mut body)?,
        202 => {
            // The responder dissection and challenger choice remain
            // separately signed even though the proof travels with both.
            skip::<(u16, Hash64, PalwCourtVerdictV2, position::PalwTirPositionDissectionV2)>(&mut body)?;
            signature(&mut body)?;
            skip::<position::PalwTirPositionChoiceV2>(&mut body)?;
            signature(&mut body)?;
            skip::<(PalwCourtVerdictProofV2, Option<position::PalwStepMultiproofV2>)>(&mut body)?;
            2
        }
        233 => {
            skip::<(Hash64, Vec<u32>)>(&mut body)?;
            0
        }
        245 => {
            skip::<crate::palw_tir_designated_answers_v1::PalwTirDesignatedEventV1>(&mut body)?;
            0
        }
        _ => {
            statement(tag, &mut body)?;
            signature(&mut body)?;
            1
        }
    };
    if !body.is_empty() {
        return Err(invalid());
    }
    if checks == 0 { Ok(Usage::default()) } else { seats(checks) }
}
