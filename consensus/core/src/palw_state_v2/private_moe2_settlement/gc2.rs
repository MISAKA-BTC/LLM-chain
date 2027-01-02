//! GC2 attempt ownership for the ordinary private settlement journal.
//! Legacy maps and settlement codecs are intentionally unchanged.
use super::*;
use crate::palw_state_v2::gc2_original_receipt::{CONSUMED_ATTEMPT, read_attempt_consumption};
use crate::palw_state_v2::qf1_terminal_court::TABLE;

fn mismatch() -> PalwStateV2Error {
    PalwStateV2Error::DeltaMismatch("GC2 private settlement differs from its immutable attempt consumption")
}

pub(super) fn attempt_consumed(state: &PalwChainStateV2, reference: Moe2AwardReference) -> Result<bool, PalwStateV2Error> {
    match state.gc2_final_attempt_for(reference).map_err(|_| mismatch())? {
        Some(attempt) => Ok(state.gc2_consumed_attempt_work(attempt).map_err(|_| mismatch())?.is_some()),
        None => Ok(state.private_moe2_attempt_work(&reference.attempt).is_some() || state.moe3_attempt_consumed(&reference.attempt)),
    }
}

pub(super) fn attempt_work(state: &PalwChainStateV2, reference: Moe2AwardReference) -> Result<Option<Hash64>, PalwStateV2Error> {
    match state.gc2_final_attempt_for(reference).map_err(|_| mismatch())? {
        Some(attempt) => state.gc2_consumed_attempt_work(attempt).map_err(|_| mismatch()),
        None => Ok(state.private_moe2_attempt_work(&reference.attempt).copied()),
    }
}

/// This check is valid immediately before both installation and removal of
/// the native receipt: the aux consumption precedes it in the forward journal.
pub(crate) fn check_gc2_settlement_record(
    state: &PalwChainStateV2,
    record: &Moe2NativeExecSettlement,
    work: Option<Hash64>,
    legacy_attempt: Option<&[u8; 32]>,
) -> Result<bool, PalwStateV2Error> {
    let Some(source) = state.gc2_original_source(record.claim).map_err(|_| mismatch())? else { return Ok(false) };
    let route = state.kernel_route.as_ref().ok_or_else(mismatch)?;
    if legacy_attempt.is_some()
        || work != Some(source.subject.work_key)
        || record.reservation != source.reservation
        || state.moe3_award_receipt(record.claim).is_some()
        || read_attempt_consumption(route, source.subject.attempt).map_err(|_| mismatch())?
            != Some((record.claim, source.subject.work_key))
    {
        return Err(mismatch());
    }
    Ok(true)
}

/// Cross-check both directions at the same state point. This prevents a
/// pruned import from keeping a receipt without consumption, an orphan
/// consumption without an award, or both award families for one source.
pub(crate) fn assert_gc2_settlement_consistency(state: &PalwChainStateV2) -> Result<(), PalwStateV2Error> {
    for record in state.private_moe2_exec_settlements.values() {
        let Some(source) = state.gc2_original_source(record.claim).map_err(|_| mismatch())? else { continue };
        if state.private_moe2_work_claim(&source.subject.work_key) != Some(&record.claim) {
            return Err(mismatch());
        }
        check_gc2_settlement_record(state, record, Some(source.subject.work_key), None)?;
    }
    for work in state.private_moe2_attempt_uses.values() {
        let Some(claim) = state.private_moe2_work_claim(work) else { continue }; // old checker rejects an orphan legacy map
        if state.gc2_original_source(*claim).map_err(|_| mismatch())?.is_some() {
            return Err(mismatch());
        }
    }
    let Some(route) = &state.kernel_route else { return Ok(()) };
    for ((_, row), _) in route
        .aux
        .range((TABLE, CONSUMED_ATTEMPT.to_vec())..)
        .take_while(|((table, row), _)| *table == TABLE && row.starts_with(CONSUMED_ATTEMPT))
    {
        let attempt = Hash64::from_bytes(row[CONSUMED_ATTEMPT.len()..].try_into().map_err(|_| mismatch())?);
        let (claim, work) = read_attempt_consumption(route, attempt).map_err(|_| mismatch())?.ok_or_else(mismatch)?;
        match (state.private_moe2_exec_settlement(&claim), state.moe3_award_receipt(claim)) {
            (Some(record), None) if state.private_moe2_work_claim(&work) == Some(&claim) => {
                check_gc2_settlement_record(state, record, Some(work), None)?;
            }
            (None, Some(receipt)) if receipt.work == work => {}
            _ => return Err(mismatch()),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::params::palw_t12_shipped_params;
    use crate::palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1};
    use crate::palw_model_market_v1::moe2::Moe2RewardAllocation;
    use crate::palw_state_v2::{apply_delta_v2, revert_delta_v2};

    fn fixture() -> (PalwChainStateV2, PalwStateDeltaV2, Moe2AwardReference, Hash64, Moe2NativeExecSettlement) {
        // A bounded index/receipt fixture, not a signed native award admission.
        let h = Hash64::from_u64_word;
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(41), h(42)), None, Default::default());
        let manifest = super::super::super::gc2_original_receipt::tests::forfeiture_manifest_fixture();
        let claim = super::super::super::gc2_original_receipt::tests::install_forfeiture_source(
            &mut route,
            &manifest,
            h(7),
            3,
            h(81),
            h(31),
            h(5),
            30,
        );
        let source = super::super::super::gc2_original_receipt::read_source(&route, claim).unwrap().unwrap();
        let label = crate::palw_gc2::container_attempt_label(source.subject.attempt);
        let reference = Moe2AwardReference { claim, attempt: label, close: h(7), slot: 3, reservation: h(81) };
        let mut parent = PalwChainStateV2::genesis();
        parent.kernel_route = Some(route);
        parent.private_moe2_attempt_uses.insert(label, h(90)); // unrelated legacy container label
        let params = palw_t12_shipped_params();
        let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { panic!("v2") };
        let extras = PalwTransitionExtrasV1::default();
        let mut builder = TransitionBuilder::new(&parent, &bundle.state, false, false, false, false, &extras);
        assert!(!attempt_consumed(&builder.state, reference).unwrap());
        assert!(
            super::super::super::gc2_original_receipt::retain_attempt_consumption(&mut builder, reference, source.subject.work_key)
                .unwrap()
        );
        let point = PalwBlockContextV2 { block: h(91), daa_score: 40, blue_score: 40, subsidy: 0 };
        let delta = PalwStateDeltaV2 { point, entries: builder.entries };
        let state = apply_delta_v2(&parent, &delta, &bundle.state).unwrap();
        let record = Moe2NativeExecSettlement {
            claim,
            position: Moe2Position { point, ordinal: 0 },
            model: h(92),
            artifact_root: source.work.model_artifact,
            reservation: reference.reservation,
            signed_slot: h(93),
            reward: Moe2SettledReward {
                allocation: Moe2RewardAllocation { miner: 100, panel_pool: 0, market: None },
                miner_now: 100,
                panel_now: 0,
                vest_until: None,
            },
            permanent_liquidity: None,
        };
        (state, delta, reference, source.subject.work_key, record)
    }

    fn install_record(state: &mut PalwChainStateV2, work: Hash64, record: &Moe2NativeExecSettlement) {
        state.private_moe2_work_uses.insert(work, record.claim);
        state.private_moe2_settled_reservations.insert(record.reservation);
        state.private_moe2_exec_settlements.insert(record.claim, record.clone());
    }

    #[test]
    fn gc2_private_attempt_ignores_legacy_label_and_requires_canonical_consumption_on_restore() {
        let (mut state, delta, reference, work, record) = fixture();
        assert!(attempt_consumed(&state, reference).unwrap());
        assert_eq!(attempt_work(&state, reference).unwrap(), Some(work));
        assert_ne!(state.private_moe2_attempt_work(&reference.attempt), Some(&work));
        install_record(&mut state, work, &record);
        assert_gc2_settlement_consistency(&state).unwrap();
        assert!(check_gc2_settlement_record(&state, &record, Some(work), Some(&reference.attempt)).is_err());
        let params = palw_t12_shipped_params();
        let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { panic!("v2") };
        // Removing only the aux half of this test fixture must be detected.
        let reverted = revert_delta_v2(&state, &delta, &bundle.state).unwrap();
        assert!(!attempt_consumed(&reverted, reference).unwrap());
        assert_eq!(attempt_work(&reverted, reference).unwrap(), None);
        assert!(assert_gc2_settlement_consistency(&reverted).is_err());
        let replayed = apply_delta_v2(&reverted, &delta, &bundle.state).unwrap();
        assert_gc2_settlement_consistency(&replayed).unwrap();
        assert_eq!(replayed.private_moe2_attempt_uses, state.private_moe2_attempt_uses);
    }

    #[test]
    fn gc2_private_import_rejects_orphan_wrong_owner_and_legacy_index_pollution() {
        let (mut state, _, reference, work, record) = fixture();
        assert!(assert_gc2_settlement_consistency(&state).is_err()); // orphan consumption
        install_record(&mut state, work, &record);
        assert_gc2_settlement_consistency(&state).unwrap();
        let mut wrong = record.clone();
        wrong.reservation = Hash64::from_u64_word(99);
        assert!(check_gc2_settlement_record(&state, &wrong, Some(work), None).is_err());
        assert!(check_gc2_settlement_record(&state, &record, Some(Hash64::from_u64_word(99)), None).is_err());
        state.private_moe2_work_uses.insert(work, Hash64::from_u64_word(99));
        assert!(assert_gc2_settlement_consistency(&state).is_err());
        state.private_moe2_work_uses.insert(work, reference.claim);
        state.private_moe2_attempt_uses.insert(reference.attempt, work);
        assert!(assert_gc2_settlement_consistency(&state).is_err());
        state.private_moe2_attempt_uses.remove(&reference.attempt);
        let competing = super::super::super::moe3_award::AwardReceipt {
            source: record.position.point.block,
            block: record.position.point.block,
            work,
            model: record.model,
            reservation: record.reservation,
            miner: PalwBondKeyV2(crate::tx::TransactionOutpoint::new(Hash64::from_u64_word(100), 0)),
            coinbase: 100,
            purchase: 0,
            lp_cash: 0,
            panel: 0,
            bft: 0,
            bft_authority: Hash64::default(),
            bft_paid: false,
            deadline: 100,
            market_terminal: None,
            unallocated_cash: 0,
            gross_atoms: 0,
            lp_atoms: 0,
            miner_atoms: 0,
        };
        state
            .kernel_route
            .as_mut()
            .unwrap()
            .aux
            .insert((TABLE, [b"MOE3r".as_slice(), reference.claim.as_byte_slice()].concat()), borsh::to_vec(&competing).unwrap());
        assert!(assert_gc2_settlement_consistency(&state).is_err()); // dual award ownership
    }
}
