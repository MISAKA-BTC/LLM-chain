//! Fee witnesses are not permission to spend a reserved input. Replay
//! the lock clocks at registration, independently of the native PQ fence.
use super::*;
use kaspa_consensus_core::{
    config::params::{ForkActivation, palw_v2_bond_withdrawal_delay_at_v1},
    palw_mode_v2::PalwConsensusMode,
    palw_state_v2::{PalwBondKeyV2, PalwChainStateV2, palw_bond_burn_obligation_v2, palw_bond_collateral_is_locked_checked_v7},
};

fn key(p: &TransactionOutpoint) -> (Hash64, u32) {
    (p.transaction_id, p.index)
}

fn check_index(points: &[TransactionOutpoint], locked: io::Result<Vec<TransactionOutpoint>>) -> io::Result<()> {
    let locked = locked.map_err(|_| missing_history())?;
    if locked.iter().any(|p| points.binary_search_by_key(&key(p), key).is_ok()) {
        return Err(held());
    }
    Ok(())
}

// Keep only the nominated inputs. Read one obligation index at a time,
// using the same activation as populate_selected_funding. A registration
// or ordinary sponsor cannot exercise a dedicated TB1 fee grant.
pub(in crate::positive_source::candidate::relay) fn services(
    params: &Params,
    state: &PalwChainStateV2,
    daa: u64,
    inputs: impl ExactSizeIterator<Item = TransactionOutpoint>,
) -> io::Result<()> {
    if inputs.len() == 0 {
        return Ok(());
    }
    if inputs.len() > params.max_tx_inputs {
        return Err(held());
    }
    let mut points = Vec::new();
    points.try_reserve_exact(inputs.len()).map_err(|_| held())?;
    points.extend(inputs);
    points.sort_unstable_by_key(key);
    let overlaps = |locked| check_index(&points, locked);
    if params.isolated_gc2_dealer_active_at(daa) {
        overlaps(state.gc2_native_locked_fee_outpoints())?;
    }
    overlaps(state.fast_job_locked_fee_outpoints())?;
    overlaps(state.tb1_edge_locked_fee_outpoints())?;
    overlaps(state.minimal_review_fee_locked_outpoints())
}

pub(super) fn debit_services(params: &Params, before: &PalwStateCarriageVerifiedV1, daa: u64, tx: &Transaction) -> io::Result<()> {
    let (_, suffix) = tx.inputs.split_first().ok_or_else(held)?;
    services(params, &before.state, daa, suffix.iter().map(|input| input.previous_outpoint))
}

pub(super) fn registration_burn(params: &Params, state: &PalwChainStateV2, daa: u64, tx: &Transaction) -> io::Result<u64> {
    if tx.inputs.is_empty() || !tx.payload.starts_with(&[1, 0, 176, 2, 0, 1, 0, FUNDING_RELAY_OPERATION_V2]) {
        return Err(held());
    }
    if state.kernel_route_state_v1().is_none() {
        return Err(missing_history());
    }
    let points = tx.inputs.iter().map(|input| input.previous_outpoint);
    services(params, state, daa, points.clone())?;
    state.require_free_positive_points_v2(points.clone()).map_err(|_| held())?;
    // No op14 payload can also be an escrow settlement template.
    let legacy = params.palw_tir_public_conviction_v1_fence().is_some_and(|f| f.is_active(daa));
    if state.funded_escrows_v1().values().any(|row| {
        row.settled_by.is_none()
            && (legacy || state.public_tfp1_escrow_requires_native_settlement_v1(row.claim))
            && points.clone().any(|p| p == row.funding_outpoint)
    }) {
        return Err(held());
    }
    // A historical multi-sponsor transaction may spend a *released*
    // bond. Its mandatory burn competes with the relay fee for the same
    // gross amount. Mirror palw_v2_bond_is_locked at the accepting DAA.
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
        return Err(missing_history());
    };
    let audit = params.palw_audit_2026_09_23_fence().is_some_and(|f| f.is_active(daa));
    let depth = if audit { params.palw_settled_anchor_depth } else { None };
    let duties = audit || params.palw_panel_free_v1.as_ref().is_some_and(|f| f.activation != ForkActivation::never());
    let delay = palw_v2_bond_withdrawal_delay_at_v1(bundle, params.palw_da_court, daa);
    let mut owed = 0u64;
    for point in points {
        let key = PalwBondKeyV2(point);
        if let Some(bond) = state.bond(&key) {
            if palw_bond_collateral_is_locked_checked_v7(state, &bundle.state, &key, bond, daa, delay, depth, duties)
                .map_err(|_| missing_history())?
            {
                return Err(held());
            }
            owed = owed.checked_add(palw_bond_burn_obligation_v2(bond)).ok_or_else(held)?;
        }
    }
    Ok(owed)
}

pub(super) fn charge(gross: u64, burn: u64, quote: u64, archived: Option<Fees>) -> io::Result<()> {
    if gross.checked_sub(burn).is_none_or(|available| available < quote)
        || archived.is_some_and(|f| Fees::new(gross, burn, f.before_relay(), f.credited_tip()).ok() != Some(f))
    {
        return Err(held());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::config::params::SIMNET_PARAMS;

    #[test]
    fn fee_index_matches_exact_points_and_never_treats_missing_as_empty() {
        let p = |index| TransactionOutpoint::new(Hash64::from_u64_word(2), index);
        let points = [p(0), p(2)];
        check_index(&points, Ok(vec![p(1), p(3)])).unwrap();
        for locked in points {
            assert!(check_index(&points, Ok(vec![p(1), locked])).is_err());
        }
        let error = check_index(&points, Err(io::ErrorKind::InvalidData.into())).unwrap_err();
        assert!(source_history_unavailable(&error));
    }

    #[test]
    fn released_registration_burn_and_relay_quote_share_one_gross_fee() {
        let fees = Fees::new(21, 5, 13, 13).unwrap().plan_registration_charge(12).unwrap();
        charge(21, 5, 12, Some(fees)).unwrap();
        // Other rent is not a bond burn, even if the available fee suffices.
        assert!(charge(21, 6, 12, Some(fees)).is_err());
        assert!(charge(21, 4, 12, Some(fees)).is_err());
        charge(17, 5, 12, None).unwrap();
        assert!(charge(16, 5, 12, None).is_err());
        assert!(charge(4, 5, 1, None).is_err());
    }

    #[test]
    fn registration_before_native_pq_still_requires_the_positive_parent() {
        let mut params = SIMNET_PARAMS;
        params.native_pq_v1 = None;
        params.evm_pq_launch = None;
        let tx = Transaction::new(
            TX_VERSION,
            vec![TransactionInput::new(TransactionOutpoint::new(Hash64::from_u64_word(4), 2), vec![], 0, 1)],
            vec![],
            0,
            SUBNETWORK_ID_PALW_LIFECYCLE,
            0,
            vec![1, 0, 176, 2, 0, 1, 0, FUNDING_RELAY_OPERATION_V2],
        );
        let err = registration_burn(&params, &PalwChainStateV2::genesis(), 3, &tx).unwrap_err();
        assert!(source_history_unavailable(&err));
    }
}
