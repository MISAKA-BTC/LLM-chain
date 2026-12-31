//! Detect a prepared duty at its signed close. Only private test mining can
//! wait for it. There is no on-chain reservation.
#[cfg(any(test, feature = "private-integration-clock"))]
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(any(test, feature = "private-integration-clock"))]
use std::time::Duration;

// The paid miner retained three directions and funded the group in 786 ms
// in the first round. The group was included 3.559 s after the parent.
// Return early on a better template or a change of virtual parents.
#[cfg(any(test, feature = "private-integration-clock"))]
pub(super) const MAX_WAIT: Duration = Duration::from_secs(4);

use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    palw_tb1::{
        common_role::{RoleSource, qualification_root},
        exec_close_carrier::EXEC_CLOSE_CARRIER_TAG,
        panel_policy::PANEL_CLOSE_TAG,
        rebootstrap::{RecoveryPurpose, RecoveryRound},
        vss_public::successor_ready::{SuccessorReadyCut, selected_role_ready_cut},
    },
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::Transaction,
};

/// Classify the non-coinbase part of an already adapted native template.
/// This is a scheduling hint only. The builder and adapter remain responsible
/// for the signed group, selected parent, cut and exact close eligibility.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Traffic {
    Transfers,
    Close(RecoveryPurpose),
    OtherService,
}

#[cfg(any(test, feature = "private-integration-clock"))]
impl Traffic {
    pub(super) fn ends_wait(self, purpose: RecoveryPurpose) -> bool {
        match self {
            Self::Transfers => false,
            Self::Close(found) => found == purpose,
            Self::OtherService => true,
        }
    }
}

pub(super) fn traffic(body: &[Transaction]) -> Traffic {
    let mut traffic = Traffic::Transfers;
    for tx in body {
        if tx.subnetwork_id.is_native() {
            continue;
        }
        // Preserve priority for Court, safety and any unknown service. A
        // companion member may precede the primary marker in an EXEC group.
        traffic = Traffic::OtherService;
        if tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE {
            continue;
        }
        match tx.payload.first_chunk::<8>() {
            Some(tag) if tag == EXEC_CLOSE_CARRIER_TAG => return Traffic::Close(RecoveryPurpose::Exec),
            Some(tag) if tag == PANEL_CLOSE_TAG => return Traffic::Close(RecoveryPurpose::Panel),
            // Native common ROLE freeze tag in resolve_common_tb1_role.
            Some(b"TB1CRF01") => return Traffic::Close(RecoveryPurpose::Role),
            _ => {}
        }
    }
    traffic
}

fn at_close(schedule: &RecoveryRound, blue: u64, daa: u64) -> bool {
    blue == schedule.vss_and_freeze_blue[5]
        && daa < schedule.release_from_daa
        && schedule.release_from_daa < schedule.deadline_exclusive_daa
}

// A merge can advance Blue by more than one. The selected parent must
// already cover Ready. The history reader still has to find that exact cut.
fn role_ready_span(schedule: &RecoveryRound, parent_blue: u64, blue: u64, daa: u64) -> Option<u64> {
    let cuts = &schedule.vss_and_freeze_blue;
    if !schedule.accepts_role_freeze_at(blue, daa) || !(cuts[4]..blue).contains(&parent_blue) {
        return None;
    }
    parent_blue.checked_sub(cuts[0])
}

fn role_ready(round: Hash64, ready: &SuccessorReadyCut) -> bool {
    ready.round == round && qualification_root(ready).is_ok()
}

/// The publisher can be another node. Only observe existing selected-chain inputs;
/// the responsible signer still constructs and funds its own carrier.
pub(super) fn prepared_close(api: &dyn ConsensusApi, tip: Hash64, blue: u64, daa: u64) -> Option<RecoveryPurpose> {
    let RoleSource::Common(epoch) = api.palw_tb1_role_source(tip).ok()?? else { return None };
    let role = RecoveryPurpose::Role;
    let schedule = &epoch.plan.rounds[role.ordinal() as usize];
    if let Some(projection) = api.palw_tb1_edge_projection(tip, epoch.assignment).ok()? {
        use kaspa_consensus_core::palw_tb1::common_role::handover::generation::selected_edges::Status;
        let (candidate_blue, candidate_daa, next) = projection.next_service_clock(api).ok()??;
        if (candidate_blue, candidate_daa) != (blue, daa) {
            return None;
        }
        if next[2] == Some(Status::TimingOnly) {
            return projection.ready_dealers(api, role).ok().filter(|dealers| dealers.len() >= 3).map(|_| role);
        }
        if !epoch.has_selected_joint() {
            return None;
        }
        let ready = api.palw_tb1_joint_ready(tip).ok()??;
        if !ready.matches_common(&epoch) {
            return None;
        }
        match next {
            [Some(Status::TimingOnly), Some(Status::Pending), _] => return Some(RecoveryPurpose::Exec),
            [None, Some(Status::TimingOnly), _] => {
                let [_, close, _] = api.palw_tb1_short_freeze(tip, epoch.round_ref(RecoveryPurpose::Exec)).ok()??;
                let intake = api.palw_tb1_common_panel_intake(tip, close, daa, &[]).ok()?;
                return (intake.tip == tip
                    && intake.close == close
                    && intake.target_blue == blue
                    && intake.edge.is_some_and(|e| e.due && e.daa == daa && e.blue == blue))
                .then_some(RecoveryPurpose::Panel);
            }
            _ => return None,
        }
    }
    if at_close(schedule, blue, daa) {
        let parent_blue = api.get_header_blue_score(tip).ok()?;
        let span = role_ready_span(schedule, parent_blue, blue, daa)?;
        let ready = selected_role_ready_cut(api, tip, span).ok()??;
        return role_ready(epoch.round_ref(role), &ready).then_some(role);
    }
    let purpose = [RecoveryPurpose::Exec, RecoveryPurpose::Panel]
        .into_iter()
        .find(|p| at_close(&epoch.plan.rounds[p.ordinal() as usize], blue, daa))?;
    let ready = api.palw_tb1_joint_ready(tip).ok()??;
    let prepared = api.palw_tb1_prepared_mining_epoch(tip, ready.plan).ok()??;
    if prepared.assignment != epoch.assignment || !ready.matches_common(&prepared) {
        return None;
    }
    if purpose == RecoveryPurpose::Panel {
        let [_, close, _] = api.palw_tb1_short_freeze(tip, epoch.round_ref(RecoveryPurpose::Exec)).ok()??;
        let intake = api.palw_tb1_common_panel_intake(tip, close, daa, &[]).ok()?;
        if intake.tip != tip || intake.target_blue != blue || intake.close != close {
            return None;
        }
    }
    Some(purpose)
}

#[cfg(any(test, feature = "private-integration-clock"))]
#[derive(Default)]
pub(super) struct CloseWait(AtomicU64);

#[cfg(any(test, feature = "private-integration-clock"))]
impl CloseWait {
    /// Never keep a position open across retries or a reorg. The high-water
    /// mark affects only whether this worker sleeps, never block eligibility.
    pub(super) fn take(&self, blue: u64) -> bool {
        self.0.fetch_max(blue, Ordering::Relaxed) < blue
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_admissions_cannot_end_a_close_wait_or_spoof_a_service_marker() {
        use kaspa_consensus_core::{constants::TX_VERSION, subnets::SUBNETWORK_ID_NATIVE};
        let tx = |subnet, payload: &[u8]| Transaction::new(TX_VERSION, vec![], vec![], 0, subnet, 0, payload.to_vec());
        let transfer = tx(SUBNETWORK_ID_NATIVE, &[]);
        assert!(traffic(&[]) == Traffic::Transfers);
        let court = tx(SUBNETWORK_ID_PALW_LIFECYCLE, kaspa_consensus_core::palw_tb1::panel_material::REQUEST_TAG);
        assert!(traffic(&[transfer.clone(), court]).ends_wait(RecoveryPurpose::Role));
        for (tag, purpose) in [
            (EXEC_CLOSE_CARRIER_TAG, RecoveryPurpose::Exec),
            (PANEL_CLOSE_TAG, RecoveryPurpose::Panel),
            (b"TB1CRF01", RecoveryPurpose::Role),
        ] {
            assert!(!traffic(&[transfer.clone(), tx(SUBNETWORK_ID_NATIVE, tag)]).ends_wait(purpose));
            let carrier = tx(SUBNETWORK_ID_PALW_LIFECYCLE, tag);
            let detected = traffic(&[transfer.clone(), carrier]);
            for expected in RecoveryPurpose::ORDERED {
                assert_eq!(detected.ends_wait(expected), expected == purpose);
            }
        }
    }

    fn schedule(close: u64, release: u64, end: u64) -> RecoveryRound {
        RecoveryRound {
            vss_and_freeze_blue: [1, 2, 3, 4, 5, close],
            release_from_daa: release,
            deadline_exclusive_daa: end,
            freeze_policy: Hash64::default(),
        }
    }

    #[test]
    fn role_merge_may_land_on_the_signed_close_but_cannot_skip_ready_or_the_close() {
        // Observed T12 parent and child clocks with a synthetic ROLE schedule.
        let mut role = schedule(131_037, 32_131, 32_145);
        role.vss_and_freeze_blue = [131_020, 131_022, 131_024, 131_026, 131_035, 131_037];
        assert_eq!(role_ready_span(&role, 131_035, 131_037, 32_130), Some(15));
        assert_eq!(role_ready_span(&role, 131_036, 131_037, 32_130), Some(16));
        for (parent, blue, daa) in [
            (131_034, 131_037, 32_130),
            (131_035, 131_036, 32_130),
            (131_036, 131_038, 32_130),
            (131_037, 131_037, 32_130),
            (131_038, 131_037, 32_130),
            (131_035, 131_037, 32_131),
        ] {
            assert_eq!(role_ready_span(&role, parent, blue, daa), None);
        }
    }

    #[test]
    fn only_at_the_prepared_exec_position_before_release() {
        let exec = schedule(3642, 1823, 1844);
        assert!(at_close(&exec, 3642, 1818));
        assert!(!at_close(&exec, 3641, 1818));
        assert!(!at_close(&exec, 3643, 1818));
        assert!(!at_close(&exec, 3642, 1823));
        assert!(!at_close(&schedule(3642, 1823, 1823), 3642, 1818));
    }

    #[test]
    fn role_and_panel_only_use_their_own_original_marker() {
        let role = schedule(3172, 1597, 1629);
        let panel = schedule(3010, 1509, 1533);
        assert!(at_close(&role, 3172, 1582));
        assert!(at_close(&panel, 3010, 1501));
        assert!(!at_close(&role, 3171, 1582));
        assert!(!at_close(&role, 3172, 1597));
        assert!(!at_close(&panel, 3172, 1582));
    }

    #[test]
    fn only_the_selected_role_round_with_qualified_dealers_can_yield() {
        use kaspa_consensus_core::palw_tb1::qualification::Tb1VssEnd;
        let role = Hash64::from_u64_word(31);
        let mut cut = SuccessorReadyCut {
            round: role,
            cut: Hash64::from_u64_word(32),
            ends: [Some(Tb1VssEnd { transcript_root: [1; 64], end_anchor: [2; 64] }); 4],
            holders: std::array::from_fn(|_| [0, 1, 2].into_iter().collect()),
        };
        assert!(role_ready(role, &cut));
        assert!(!role_ready(Hash64::from_u64_word(30), &cut));
        cut.holders[0].clear();
        cut.holders[1].clear();
        assert!(!role_ready(role, &cut));
    }

    #[test]
    fn bounded_once_across_rebuilds_and_forks() {
        let wait = CloseWait::default();
        for blue in [2962, 3010, 3172, 3642] {
            assert!(wait.take(blue));
            assert!(!wait.take(blue));
        }
        assert!(!wait.take(3172));
        assert!(MAX_WAIT > Duration::from_millis(1891));
    }
}
