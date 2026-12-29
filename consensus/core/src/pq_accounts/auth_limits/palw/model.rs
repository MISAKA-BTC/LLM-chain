//! Model-market lifecycle objects. Count only the additional bond check in
//! palw_validate_model_market_object_v1. The caller checks the exact end,
//! native inputs and combined limit. The immutable-model gate, active role,
//! sink binding and original acceptance rules still apply independently.
use super::{
    collection, count, invalid,
    material::{signature, skip},
    take,
};
use crate::{
    Hash64,
    palw_model_benefits_v1::{PALW_MODEL_BENEFIT_MAX_NOTE, PALW_MODEL_BENEFIT_MAX_TIERS},
    palw_model_lines_v1::PALW_MODEL_LINE_NAME_MAX_BYTES,
    palw_state_v2::PalwBondKeyV2,
};
use std::io;

pub(super) fn checks(tag: u8, body: &mut &[u8]) -> io::Result<u64> {
    take(body, 64)?; // line or class
    match tag {
        26 => {
            if !(1..=PALW_MODEL_LINE_NAME_MAX_BYTES).contains(&collection(body, 1)?) {
                return Err(invalid());
            }
            skip::<PalwBondKeyV2>(body)?;
            take(body, 64)?;
        }
        27 => {
            take(body, 4 + 64)?;
            skip::<Option<u32>>(body)?;
            for _ in 0..5 {
                skip::<Option<Hash64>>(body)?;
            }
            skip::<bool>(body)?;
        }
        28 | 29 => {
            take(body, 4)?;
        }
        30 => {
            skip::<Option<PalwBondKeyV2>>(body)?;
            skip::<Option<PalwBondKeyV2>>(body)?;
            take(body, 2)?;
        }
        31 => skip::<PalwBondKeyV2>(body)?,
        32 => {}
        33 | 35 => {
            // Evaluation additionally carries version and score.
            take(body, if tag == 35 { 4 + 64 + 4 + 64 } else { 64 + 64 })?;
            skip::<PalwBondKeyV2>(body)?;
        }
        34 => {
            take(body, 64)?;
        }
        36 | 58 => {
            // Seed includes the seeder ID, a pool top-up does not.
            take(body, if tag == 36 { 64 + 8 + 4 } else { 8 + 4 })?;
            return Ok(0);
        }
        37 => {
            let tiers = count(body, u32::from_le_bytes)?;
            if tiers > PALW_MODEL_BENEFIT_MAX_TIERS {
                return Err(invalid());
            }
            for _ in 0..tiers {
                take(body, 8 + 4 + 8 + 8)?;
                if collection(body, 1)? > PALW_MODEL_BENEFIT_MAX_NOTE {
                    return Err(invalid());
                }
            }
            take(body, 8 + 8)?;
        }
        _ => return Err(invalid()),
    }
    signature(body)?;
    Ok(1)
}

#[cfg(test)]
mod tests {
    use super::super::{SIG, Usage, price, seats};
    use super::*;
    use crate::{
        palw_lifecycle_objects_v2::{PALW_LIFECYCLE_TX_VERSION_V2, PalwLifecycleTxPayloadV2},
        palw_model_benefits_v1::PalwModelBenefitTierV1,
        palw_state_v2::PalwConsensusObjectV2 as Object,
        tx::TransactionOutpoint,
    };

    fn wire(object: Object) -> Vec<u8> {
        borsh::to_vec(&PalwLifecycleTxPayloadV2 { version: PALW_LIFECYCLE_TX_VERSION_V2, object }).unwrap()
    }

    fn check(object: Object, cost: Usage) {
        let mut bytes = wire(object);
        assert_eq!(price(&bytes).unwrap(), cost);
        assert!(price(&bytes[..bytes.len() - 1]).is_err());
        bytes.push(1);
        assert!(price(&bytes).is_err());
    }

    fn benefits(n: usize, width: usize) -> Object {
        let tier = PalwModelBenefitTierV1 { min_units: 1, grants: 1, lead_daa: 2, min_hold_daa: 3, note: vec![1; width] };
        Object::ModelLineBenefitsDeclared {
            line_id: Hash64::from_u64_word(1),
            tiers: vec![tier; n],
            cadence_daa: 1,
            expires_daa: 4,
            signature: vec![0; SIG],
        }
    }

    #[test]
    fn market_bond_frames_follow_the_typed_wire_even_before_the_immutable_fence() {
        let line_id = Hash64::from_u64_word(1);
        let root = Hash64::from_u64_word(2);
        let by = PalwBondKeyV2(TransactionOutpoint::new(root, 2));
        let sig = || vec![0; SIG];
        let cost = seats(1).unwrap();
        for object in [
            Object::ModelLineFounded {
                class_id: line_id,
                name: vec![7; PALW_MODEL_LINE_NAME_MAX_BYTES],
                founder: by,
                root,
                signature: sig(),
            },
            Object::ModelVersionPromoted { line_id, version: 2, signature: sig() },
            Object::ModelVersionWithdrawn { line_id, version: 2, signature: sig() },
            Object::ModelLineOwnerTransferred { line_id, new_owner: by, signature: sig() },
            Object::ModelLineRetired { line_id, signature: sig() },
            Object::ModelProposalPosted { line_id, root, note_hash: root, by, signature: sig() },
            Object::ModelProposalClosed { line_id, proposal_id: root, signature: sig() },
            Object::ModelEvaluationPosted {
                line_id,
                version: 2,
                evaluator_id: root,
                score_permille: 3,
                report_hash: root,
                by,
                signature: sig(),
            },
            benefits(PALW_MODEL_BENEFIT_MAX_TIERS, PALW_MODEL_BENEFIT_MAX_NOTE),
        ] {
            check(object, cost);
        }
        for opt in [Some(root), None] {
            check(
                Object::ModelVersionPublished {
                    line_id,
                    version: 3,
                    root,
                    parent: opt.map(|_| 1),
                    adopted_from: opt,
                    runtime_hash: opt,
                    dataset_commitment: opt,
                    training_config_hash: opt,
                    notes_hash: opt,
                    preview: true,
                    signature: sig(),
                },
                cost,
            );
            check(
                Object::ModelLineRolesSet {
                    line_id,
                    developer: opt.map(|_| by),
                    maintainer: opt.map(|_| by),
                    contributor_permille_of_leg: 2,
                    signature: sig(),
                },
                cost,
            );
        }
        assert!(price(&wire(benefits(PALW_MODEL_BENEFIT_MAX_TIERS + 1, 1))).is_err());
        assert!(price(&wire(benefits(1, PALW_MODEL_BENEFIT_MAX_NOTE + 1))).is_err());
        let mut roles = wire(Object::ModelLineRolesSet {
            line_id,
            developer: None,
            maintainer: None,
            contributor_permille_of_leg: 2,
            signature: sig(),
        });
        roles[PALW_LIFECYCLE_TX_VERSION_V2.to_le_bytes().len() + 1 + 64] = 2;
        assert!(price(&roles).is_err());
        assert!(price(&wire(Object::ModelLineRetired { line_id, signature: vec![0; SIG - 1] })).is_err());
    }

    #[test]
    fn seed_and_pool_top_up_have_distinct_exact_unsigned_bodies() {
        let line_id = Hash64::from_u64_word(1);
        check(Object::ModelSeed { line_id, seeder: line_id, msk_seed: 9, sink_index: 3 }, Usage::default());
        check(Object::ActivationPoolFunded { class_id: line_id, amount: 9, sink_index: 3 }, Usage::default());
    }
}
