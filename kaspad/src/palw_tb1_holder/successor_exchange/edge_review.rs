//! Observe an inactive, branch-local contract without opening a signing key.
//! The selected contract, not successful verification, controls dispatch.
//! Missing evidence, failed bookings and stale reads cannot select the old
//! signer. The observations below carry no signing or funding authority.

use super::{ConsensusApi, Hash64, RecoveryPurpose, handover_votes, io};
use kaspa_consensus_core::palw_tb1::{
    common_role::handover::generation::{
        edge_contract::{Progress, anchor::Projection, cuts::Cuts},
        selected_edges::Status,
    },
    vss_public::successor_ready::CommonVssEpoch,
};

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "selected TB1 edge contract differs from the current common duty")
}

/// The initial cohort activates on its last key, not on its recovery
/// carrier. Reopen both forms of evidence before selecting a live signer.
pub(super) fn live(native: &dyn ConsensusApi, tip: Hash64, import: u64, epoch: &CommonVssEpoch) -> io::Result<Option<Projection>> {
    handover_votes::current(native, tip, import)?;
    let projection = match native.palw_tb1_live_holder(tip, epoch.assignment)? {
        None => None, // Pre-activation duty from the native reader only.
        Some(selected) => selected.checked_schedule(native, epoch, tip, import)?,
    };
    handover_votes::current(native, tip, import)?;
    Ok(projection)
}

/// Only the native selected-state reader can indicate an original contract
/// with None. In particular, Err must not be converted to None.
pub(super) fn selected(native: &dyn ConsensusApi, tip: Hash64, import: u64, epoch: &CommonVssEpoch) -> io::Result<Option<Projection>> {
    let Some(projection) = native.palw_tb1_edge_projection(tip, epoch.assignment)? else { return Ok(None) };
    projection.check_view(native)?;
    handover_votes::current(native, tip, import)?;
    let s = projection.receipt().selected;
    if s.state_block != tip
        || s.assignment != epoch.assignment
        || s.generation != epoch.epoch_number
        || s.handover_block != epoch.activated_at
        || Some(s.authority) != epoch.authority_id
    {
        return Err(invalid());
    }
    Ok(Some(projection))
}

/// A retained original duty can outlive a different, current cohort.
pub(super) fn legacy(native: &dyn ConsensusApi, tip: Hash64, assignment: Hash64) -> io::Result<bool> {
    Ok(native.palw_tb1_edge_projection(tip, assignment)?.is_none())
}

/// Timing alone cannot authorize a successor. The original round indexes
/// the result, while the replayed booking owns the Ready transcript.
pub(super) fn successor_binding(
    native: &dyn ConsensusApi,
    tip: Hash64,
    import: u64,
    parent: Hash64,
    authority: Hash64,
    assignment: Hash64,
    selected_rules: Option<Hash64>,
) -> io::Result<bool> {
    let Some(projection) = native.palw_tb1_edge_projection(tip, parent)? else {
        // A decision read independently at this tip must not lose its
        // reservation and silently fall back to the original contract.
        return if selected_rules.is_none() { Ok(true) } else { Err(io::ErrorKind::WouldBlock.into()) };
    };
    let Some(rules) = selected_rules else { return Ok(false) };
    let selected = projection.receipt().selected;
    projection.check_view(native)?;
    handover_votes::current(native, tip, import)?;
    if selected.state_block != tip
        || selected.rules_id != rules
        || selected.assignment != parent
        || selected.authority != authority
        || native.is_consensus_in_transitional_ibd_state()
    {
        return Err(invalid());
    }
    let mut snapshot = None;
    native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
        if snapshot.is_some() || state.last_point().is_none_or(|p| p.block != tip) || state.state_root() != selected.state_root {
            return Err(invalid());
        }
        state.tb1_reopen_edge_booking(&projection)?;
        let epoch = CommonVssEpoch::from_state(state)?.ok_or_else(invalid)?;
        let round = epoch.round_ref(RecoveryPurpose::Role);
        let freeze = state.tb1_common_role_freeze(round)?.ok_or_else(invalid)?;
        let result = state.tb1_common_role_assignment(round)?.ok_or_else(invalid)?;
        check_result(round, assignment, freeze.round, freeze.id(), result.round, result.freeze)?;
        snapshot = Some((epoch, freeze, result.block));
        Ok(())
    })?;
    // Do not walk ancestry or open historic Ready data under a state read guard.
    let (epoch, freeze, result) = snapshot.ok_or_else(invalid)?;
    if result == freeze.block
        || !native.is_chain_ancestor_of(freeze.block, result).map_err(io::Error::other)?
        || (result != tip && !native.is_chain_ancestor_of(result, tip).map_err(io::Error::other)?)
    {
        return Err(invalid());
    }
    projection.exchange_windows(native, &epoch)?;
    projection.frozen_role_ready(native, &epoch, &freeze)?;
    projection.check_view(native)?;
    handover_votes::current(native, tip, import)?;
    Ok(true)
}

fn check_result(
    round: Hash64,
    assignment: Hash64,
    frozen_round: Hash64,
    freeze_id: Hash64,
    result_round: Hash64,
    elected: Hash64,
) -> io::Result<()> {
    if round == Hash64::default()
        || assignment == Hash64::default()
        || frozen_round != round
        || result_round != round
        || freeze_id != assignment
        || elected != assignment
    {
        return Err(invalid());
    }
    Ok(())
}

fn ready(cuts: &Cuts) -> bool {
    cuts.phase_positions().iter().all(Option::is_some)
}

/// Retain ROLE's outcome even when the paid pair has no reservation, is
/// missing a phase, or fails native qualification. A chosen freeze header
/// denotes timing only. It is never passed to the old release journal.
fn review(
    progress: &Progress,
    role: impl FnOnce() -> io::Result<Vec<usize>>,
    joint: impl FnOnce() -> io::Result<Hash64>,
) -> (io::Result<Option<u8>>, io::Result<Option<Hash64>>) {
    let role = if matches!(progress.role.status(), Status::Pending | Status::TimingOnly) && ready(&progress.role) {
        role().and_then(|dealers| {
            let mut mask = 0u8;
            for dealer in dealers {
                if dealer >= 4 {
                    return Err(invalid());
                }
                mask |= 1 << dealer;
            }
            Ok((mask.count_ones() >= 3).then_some(mask))
        })
    } else {
        Ok(None)
    };
    let joint = match &progress.paid {
        Ok(Some(pair)) if pair.iter().all(|lane| lane.status() == Status::Pending && ready(lane)) => joint().map(Some),
        _ => Ok(None),
    };
    (role, joint)
}

/// Reopen the actual selected transcript and ordinary ML-DSA-87 Ready
/// signatures in the new round domain. No forecast of the next Blue score.
pub(super) fn observe(native: &dyn ConsensusApi, projection: &Projection, import: u64) -> io::Result<()> {
    let s = projection.receipt().selected;
    let progress = projection.progress();
    let round = projection.round(RecoveryPurpose::Role)?;
    let next_service_clock = projection.next_service_clock(native)?;
    let (role, joint) = review(
        progress,
        || projection.ready_dealers(native, RecoveryPurpose::Role),
        || projection.observed_joint(native).map(|candidate| candidate.commitment()),
    );
    projection.check_view(native)?;
    handover_votes::current(native, s.state_block, import)?;
    let freeze = progress.role.positions().map(|positions| Hash64::from_bytes(positions[5].block));
    let paid = progress.paid.as_ref().map(|p| p.as_ref().map(|pair| pair.each_ref().map(Cuts::status)));
    kaspa_core::debug!(
        "[palw-tb1-holder] unsigned edge review assignment={} tip={} role_round={round} role={:?} dealers={role:?} freeze_header={freeze:?} next_service_clock={next_service_clock:?} paid={paid:?} joint={joint:?}",
        s.assignment,
        s.state_block,
        progress.role.status(),
    );
    role.and(joint).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::palw_tb1::common_role::handover::generation::selected_edges::{Header, Lane};

    #[test]
    fn unavailable_contract_cannot_select_the_legacy_signer() {
        struct Read;
        impl ConsensusApi for Read {
            fn palw_tb1_edge_projection(&self, tip: Hash64, assignment: Hash64) -> io::Result<Option<Projection>> {
                if tip == Hash64::from_u64_word(31) && assignment == Hash64::from_u64_word(4) {
                    Ok(None)
                } else {
                    Err(io::ErrorKind::WouldBlock.into())
                }
            }
        }
        let h = Hash64::from_u64_word;
        // A historical reader returning None is insufficient to authorize a new live duty.
        assert!(matches!(Read.palw_tb1_live_holder(h(31), h(4)), Err(e) if e.kind() == io::ErrorKind::Unsupported));
        assert!(legacy(&Read, h(31), h(4)).unwrap());
        assert!(successor_binding(&Read, h(31), 0, h(4), h(7), h(8), None).unwrap());
        assert_eq!(successor_binding(&Read, h(31), 0, h(4), h(7), h(8), Some(h(9))).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(successor_binding(&Read, h(31), 0, h(5), h(7), h(8), Some(h(9))).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(legacy(&Read, h(31), h(5)).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        assert_eq!(legacy(&Read, h(32), h(4)).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    }

    #[test]
    fn successor_needs_the_same_frozen_result_and_round() {
        let h = Hash64::from_u64_word;
        let check = |[a, b, c, d, e, f]: [Hash64; 6]| check_result(a, b, c, d, e, f);
        let expected = [h(1), h(2), h(1), h(2), h(1), h(2)];
        assert!(check(expected).is_ok());
        for i in 0..6 {
            let mut mixed = expected;
            mixed[i] = h(3);
            assert!(check(mixed).is_err());
        }
        assert!(check([Hash64::default(); 6]).is_err());
    }

    fn cuts(edges: u8, occupied: bool) -> Cuts {
        let h = |n: u8| Header { block: [n + 2; 64], parent: [n + 1; 64], blue: u64::from(n) * 7, daa: 11 };
        let lane = Lane {
            start_edges: 1,
            phase_edges: [1; 4],
            min_blue: [0; 6],
            freeze_from_daa: 11,
            release_daa: 12,
            end_daa: 15,
            max_edges: 8,
        };
        let mut result = Cuts::new(h(0), lane, [48, 16, 16, 16]).unwrap();
        for n in 1..=edges {
            result.advance(h(n), occupied).unwrap();
        }
        result
    }

    #[test]
    fn actual_edges_not_blue_deltas_trigger_readers() {
        let mut progress = Progress { role: cuts(4, false), paid: Ok(Some([cuts(5, false), cuts(4, false)])) };
        let (role, joint) = review(&progress, || panic!(), || panic!());
        assert_eq!(role.unwrap(), None);
        assert_eq!(joint.unwrap(), None);
        progress.role = cuts(5, false);
        progress.paid = Ok(Some([cuts(5, false), cuts(5, false)]));
        let id = Hash64::from_u64_word(73);
        let (role, joint) = review(&progress, || Ok(vec![0, 2, 3]), || Ok(id));
        assert_eq!(role.unwrap(), Some(13));
        assert_eq!(joint.unwrap(), Some(id));
    }

    #[test]
    fn paid_failure_does_not_erase_role_or_reopen_a_missed_freeze() {
        let mut progress = Progress { role: cuts(6, false), paid: Ok(Some([cuts(5, false), cuts(5, false)])) };
        let (role, joint) = review(&progress, || Ok(vec![0, 1, 2]), || Err(invalid()));
        assert_eq!(role.unwrap(), Some(7));
        assert!(joint.is_err());
        progress.paid = Ok(Some([cuts(6, true), cuts(5, false)]));
        let (role, joint) = review(&progress, || Ok(vec![0, 1, 2]), || panic!());
        assert_eq!(role.unwrap(), Some(7));
        assert_eq!(joint.unwrap(), None);
        progress.role = cuts(6, true);
        let (role, _) = review(&progress, || panic!(), || panic!());
        assert_eq!(role.unwrap(), None);
    }

    #[test]
    fn missing_paid_booking_never_qualifies_and_duplicate_dealers_do_not_count() {
        let progress = Progress { role: cuts(5, false), paid: Ok(None) };
        let (role, joint) = review(&progress, || Ok(vec![1, 1, 2]), || panic!());
        assert_eq!(role.unwrap(), None);
        assert_eq!(joint.unwrap(), None);
        assert!(review(&progress, || Ok(vec![0, 1, 4]), || panic!()).0.is_err());
    }
}
