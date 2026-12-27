//! Producer policy only. Move a validated, parent-bound T12 control across
//! adjacent routine renewals. Never separate a validation result from its tx.
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    palw_execution_lane_v1::palw_execution_span_v1,
    palw_model_registry_v1::{
        PalwModelRegistryFoldV1, PalwRegistryGlobalsV1, PalwSeatReadinessRowV1, palw_readiness_landing_spans_v1,
        palw_readiness_row_is_fresh_v1,
    },
    palw_readiness_escalation_v1::{palw_gated_carrier_object_of_tx_v1, palw_readiness_row_urgency_v1},
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{
        rebootstrap::RecoveryPurpose,
        vss_public::successor_ready::{CommonVssEpoch, resolve_common_ready_cut},
    },
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::Transaction,
};

// Only used for priority. Actual marker construction verifies both full
// histories again against the final candidate header.
pub(super) fn qualified(history: &dyn ConsensusApi, tip: Hash64, epoch: &CommonVssEpoch) -> bool {
    let ready = |purpose: RecoveryPurpose| -> Option<()> {
        let scores = epoch.plan.rounds[purpose.ordinal() as usize].vss_and_freeze_blue;
        let mut cut = tip;
        let mut blue = history.get_header_blue_score(cut).ok()?;
        if blue >= epoch.plan.rounds[0].vss_and_freeze_blue[5] {
            return None;
        }
        while blue > scores[4] {
            cut = history.get_selected_parent_hash(cut).ok()?;
            let prior = history.get_header_blue_score(cut).ok()?;
            if prior >= blue {
                return None;
            }
            blue = prior;
        }
        if blue != scores[4] {
            return None;
        }
        let proof = resolve_common_ready_cut(history, tip, cut, purpose, scores[4].checked_sub(scores[0])?, epoch).ok()?;
        (proof.qualified_dealers().count() >= 3).then_some(())
    };
    ready(RecoveryPurpose::Exec).is_some() && ready(RecoveryPurpose::Panel).is_some()
}

fn slack(row: &PalwSeatReadinessRowV1, proof_span: u64, now: u64, span_daa: u64, globals: &PalwRegistryGlobalsV1) -> bool {
    let Some(next) = now.checked_add(1) else { return false };
    if span_daa == 0 || row.proof_version != 2 || row.proved_daa > now {
        return false;
    }
    let current = palw_execution_span_v1(now, span_daa);
    row.proved_span < proof_span
        && proof_span <= current
        && palw_execution_span_v1(next, span_daa)
            .checked_sub(proof_span)
            .is_some_and(|age| age <= palw_readiness_landing_spans_v1(span_daa))
        && palw_readiness_row_is_fresh_v1(row, next, span_daa, globals, true)
        && palw_readiness_row_urgency_v1(Some(row), next, span_daa, globals, true).is_none()
}

pub(super) fn renewable(tx: &Transaction, state: &PalwChainStateV2, now: u64, fold: &PalwModelRegistryFoldV1) -> bool {
    if !fold.readiness_v2_active {
        return false;
    }
    use kaspa_consensus_core::{
        palw_artifact::reconstruct_artifact_multiproof_root_v1, palw_state_v2::PalwConsensusObjectV2::SeatReadinessProvedV2,
    };
    let Some(SeatReadinessProvedV2 { bond, class_id, span, proof, .. }) = palw_gated_carrier_object_of_tx_v1(tx) else { return false };
    // A proof for a separate model-line root can be its FIRST proof even
    // when the same seat has a fresh row for the registered artifact.
    let Some(class) = state.class(&class_id) else { return false };
    state.improvement_composite_class(&class_id).is_none()
        && state.seat_readiness(&bond, &class_id).is_some_and(|row| slack(row, span, now, fold.span_daa, &fold.globals))
        && reconstruct_artifact_multiproof_root_v1(&proof).is_ok_and(|root| root == class.artifact_root)
}

pub(super) fn prefer<E>(
    txs: &mut [Transaction],
    results: &mut [Result<u64, E>],
    due: impl Fn(&Transaction) -> bool,
    routine: impl Fn(&Transaction) -> bool,
) {
    if txs.len() < 2 || txs.len() != results.len() {
        return;
    }
    let Some(first) = txs.iter().position(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE) else { return };
    let Some(offset) = txs[first..].iter().position(due) else { return };
    if offset == 0 {
        return;
    }
    let end = first + offset;
    let control = &txs[end];
    if results[first..=end].iter().any(Result::is_err)
        || control.inputs.is_empty()
        || txs[first..end].iter().any(|tx| tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE || !routine(tx))
    {
        return;
    }
    let mut reads = std::collections::HashSet::new();
    let mut ids = std::collections::HashSet::new();
    for tx in &txs[first..=end] {
        if !ids.insert(tx.id()) || tx.inputs.iter().any(|input| !reads.insert(input.previous_outpoint)) {
            return;
        }
    }
    if txs.iter().flat_map(|tx| &tx.inputs).any(|input| ids.contains(&input.previous_outpoint.transaction_id)) {
        return;
    }
    txs[first..=end].rotate_right(1);
    results[first..=end].rotate_right(1);
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        palw_model_registry_v1::PALW_REGISTRY_GLOBALS_V1,
        tx::{TransactionInput, TransactionOutpoint},
    };

    fn tx(tag: u8, payer: u64) -> Transaction {
        let input = TransactionInput::new(TransactionOutpoint::new(Hash64::from_u64_word(payer), 0), vec![], 0, 0);
        Transaction::new(0, vec![input], vec![], tag.into(), SUBNETWORK_ID_PALW_LIFECYCLE, 0, vec![tag])
    }

    fn apply(rows: &mut [Transaction], checks: &mut [Result<u64, ()>]) {
        prefer(rows, checks, |t| t.payload == [9], |t| matches!(t.payload.as_slice(), [1 | 2]));
    }

    #[test]
    fn moves_one_candidate_with_fee_and_keeps_renewal_order() {
        let mut rows = [tx(1, 1), tx(2, 2), tx(9, 3), tx(9, 4)];
        let mut checks = [Ok(10), Ok(20), Ok(30), Ok(40)];
        apply(&mut rows, &mut checks);
        apply(&mut rows, &mut checks);
        assert_eq!(rows.map(|t| t.payload[0]), [9, 1, 2, 9]);
        assert_eq!(checks, [Ok(30), Ok(10), Ok(20), Ok(40)]);
    }

    #[test]
    fn no_priority_over_protected_rows_or_with_failed_validation() {
        for (mut rows, mut checks) in [
            ([tx(1, 1), tx(3, 2), tx(9, 3)], [Ok(1), Ok(2), Ok(3)]),
            ([tx(1, 1), tx(2, 2), tx(9, 3)], [Ok(1), Ok(2), Err(())]),
            ([tx(1, 1), tx(2, 2), tx(9, 3)], [Err(()), Ok(2), Ok(3)]),
            ([tx(1, 1), tx(2, 2), tx(9, 1)], [Ok(1), Ok(2), Ok(3)]),
        ] {
            let original = rows.clone().map(|t| t.id());
            let fees = checks;
            apply(&mut rows, &mut checks);
            assert_eq!(rows.map(|t| t.id()), original);
            assert_eq!(checks, fees);
        }
    }

    #[test]
    fn never_moves_a_parent_across_its_child() {
        let parent = tx(1, 1);
        let mut child = tx(9, 2);
        child.inputs[0].previous_outpoint.transaction_id = parent.id();
        child.finalize();
        let mut rows = [parent, child];
        let mut checks = [Ok(1), Ok(2)];
        apply(&mut rows, &mut checks);
        assert_eq!(checks, [Ok(1), Ok(2)]);
    }

    #[test]
    fn no_slack_for_stale_first_legacy_future_or_escalating_proofs() {
        let mut g = PALW_REGISTRY_GLOBALS_V1;
        g.readiness_v2_max_age_spans = 24;
        let r = PalwSeatReadinessRowV1 { proved_daa: 100, proved_span: 100, leaf_index: 0, proof_version: 2, chunks: 1 };
        assert!(slack(&r, 120, 120, 1, &g));
        assert!(!slack(&r, 121, 121, 1, &g));
        assert!(!slack(&r, 125, 125, 1, &g));
        assert!(!slack(&r, 100, 101, 1, &g));
        assert!(!slack(&r, 103, 102, 1, &g));
        assert!(!slack(&r, 99, 99, 1, &g));
        assert!(!slack(&r, 101, 101, 0, &g));
        assert!(!slack(&r, 110, u64::MAX, 1, &g));
        assert!(!slack(&PalwSeatReadinessRowV1 { proof_version: 1, ..r }, 110, 110, 1, &g));
    }
}
