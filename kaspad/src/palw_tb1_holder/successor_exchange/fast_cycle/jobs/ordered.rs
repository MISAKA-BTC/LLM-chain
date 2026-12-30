//! Optional local restriction on the existing three-owner template. Neither
//! this file nor a progress report grants spending or proves a Final.
use super::*;
use kaspa_consensus_core::{
    palw_minimal_review_v1::ReviewRoleV1,
    palw_state_v2::{fast_cycle::FastCycleLeaseReceipt, fast_jobs::JobPhaseV1},
};

const FILE: &str = "resident-job-order-v1.json";
const MARKER: &str = "resident-job-template-authority";

#[derive(serde::Deserialize, BorshSerialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(in crate::palw_tb1_holder::successor_exchange::fast_cycle) struct Order {
    version: u16,
    genesis: Hash64,
    template: Hash64,
    stop_after_pair: bool,
}

impl Order {
    pub(super) fn require_absent(root: &Path) -> io::Result<()> {
        if bounded_packet(&root.join(FILE), 1024)?.is_some() {
            return Err(bad("ordered resident Jobs have no signed Job template"));
        }
        Ok(())
    }

    // The order is installed before the template so no restart can
    // accidentally mount a parallel source. Staging is evidence for the
    // read-only preflight only, and only before a Job has ever been bound.
    pub(super) fn unpublished(root: &Path) -> io::Result<Option<SignedTemplate>> {
        if bounded_packet(&root.join(FILE), 1024)?.is_none() {
            return Ok(None);
        }
        if bounded_packet(&root.join(MARKER), 64)?.is_some() {
            return Err(bad("ordered Job lost its bound template"));
        }
        let stage = root.join("direct-resident");
        if !stage.symlink_metadata()?.is_dir() {
            return Err(bad("invalid direct Job staging directory"));
        }
        let raw = bounded_packet(&stage.join("job-template.signed"), MAX_TEMPLATE_BYTES)?
            .ok_or_else(|| bad("ordered Job lacks its signed source"))?;
        Ok(Some(borsh::from_slice(&raw)?))
    }

    pub(super) fn read(root: &Path, genesis: Hash64, template: Hash64, eligible: bool) -> io::Result<Option<Self>> {
        let order = bounded_packet(&root.join(FILE), 1024)?.map(|bytes| serde_json::from_slice::<Self>(&bytes)).transpose()?;
        if order.as_ref().is_some_and(|o| !eligible || o.version != 1 || o.genesis != genesis || o.template != template) {
            return Err(bad("ordered resident Jobs need one matching finite v2 template and two cycles"));
        }
        let expected = Self::binding(template, order.as_ref())?;
        if bounded_packet(&root.join(MARKER), 64)?.is_some_and(|old| old.as_slice() != expected.as_byte_slice()) {
            return Err(bad("ordered resident Job policy differs from the original signing authority"));
        }
        Ok(order)
    }

    fn binding(template: Hash64, order: Option<&Self>) -> io::Result<Hash64> {
        // Preserve the exact old marker. Never silently drop a restriction
        // on restart, or reinterpret a parallel template as an ordered one.
        let Some(order) = order else { return Ok(template) };
        Ok(digest(&borsh::to_vec(&(b"resident-job-order/v1".as_slice(), order))?))
    }

    pub(super) fn bind(root: &Path, template: Hash64, order: Option<&Self>) -> io::Result<()> {
        retain_once(root, MARKER, Self::binding(template, order)?.as_byte_slice())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    First,
    Second,
    Following,
    Hold,
}

// The two frozen ordinals can have gaps. Never move to another slot when a
// signed or pending offer is missing from the current branch. Replaying an
// intent must not require that same intent to be Final already.
fn stage(pair: &[(u64, u64)], retained: Option<u64>, sequence: u64, stop: bool) -> Stage {
    let Some(&(first, first_seq)) = pair.first() else { return Stage::First };
    if retained == Some(first) {
        return Stage::First;
    }
    if sequence <= first_seq {
        return Stage::Hold;
    }
    let Some(&(second, second_seq)) = pair.get(1) else { return Stage::Second };
    if retained == Some(second) {
        return Stage::Second;
    }
    if stop || sequence <= second_seq { Stage::Hold } else { Stage::Following }
}

fn distinct_rounds(first: [Hash64; 2], next: [Hash64; 2]) -> bool {
    let all = [first[0], first[1], next[0], next[1]];
    !all.contains(&Hash64::default()) && all.into_iter().collect::<BTreeSet<_>>().len() == 4
}

impl JobSource {
    pub(super) fn validate_order(&self) -> io::Result<()> {
        let Some(order) = &self.order else { return Ok(()) };
        let mut pair = self.trials.values().take(2);
        if order.stop_after_pair && self.trials.len() > 2 {
            return Err(bad("ordered resident Job count exceeds the original pair"));
        }
        let Some(first) = pair.next() else { return Ok(()) };
        if first.offer.lease != self.terms.lease
            || pair.next().is_some_and(|second| {
                second.offer.lease != self.terms.lease
                    || second.offer.cycle_sequence <= first.offer.cycle_sequence
                    || second.offer.job.id() == first.offer.job.id()
            })
        {
            return Err(bad("ordered resident Jobs changed the initial duty or reused a cycle"));
        }
        Ok(())
    }

    pub(super) fn order_permits(
        &self,
        state: &PalwChainStateV2,
        lease: &FastCycleLeaseReceipt,
        sequence: u64,
        retained: Option<u64>,
    ) -> io::Result<bool> {
        let Some(order) = &self.order else { return Ok(true) };
        let pair: Vec<_> = self.trials.iter().take(2).map(|(&k, t)| (k, t.offer.cycle_sequence)).collect();
        let initial = lease.id() == self.terms.lease
            && lease.lease.initial_resident()
            && state.tb1_common_direct_start()?.is_some_and(|start| {
                start.assignment == lease.lease.role_assignment
                    && start.block == lease.lease.source_anchor
                    && self.minimal.as_ref().is_some_and(|template| template.initial_authority == start.authority)
            });
        match stage(&pair, retained, sequence, order.stop_after_pair) {
            Stage::First => Ok(initial),
            Stage::Hold => Ok(false),
            Stage::Second if !initial => Ok(false),
            Stage::Second => {
                let Some(next) = state.fast_vss_ready(lease.id(), sequence)? else { return Ok(false) };
                let Some((_, previous)) = selected_final(state, &self.trials[&pair[0].0].offer)? else { return Ok(false) };
                Ok(next.lease == lease.id()
                    && next.cycle_sequence == sequence
                    && distinct_rounds(previous, next.rounds.map(|r| r.round)))
            }
            Stage::Following => {
                let Some((first, a)) = selected_final(state, &self.trials[&pair[0].0].offer)? else { return Ok(false) };
                let Some((second, b)) = selected_final(state, &self.trials[&pair[1].0].offer)? else { return Ok(false) };
                Ok(first != second && distinct_rounds(a, b))
            }
        }
    }
}

// Read only the same authenticated schedule as admission. A signed G14
// statement, a local completion record or a Claim by itself cannot unlock
// the successor. No dependency on natural award, maturity or Court closure.
fn selected_final(state: &PalwChainStateV2, offer: &JobOfferV1) -> io::Result<Option<(Hash64, [Hash64; 2])>> {
    let Some(row) = state.fast_cycle_offer(offer.id())? else { return Ok(None) };
    let Some(duty) = state.fast_cycle_lease(offer.lease)? else { return Ok(None) };
    let seq = offer.cycle_sequence;
    let limit = usize::try_from(duty.profile.max_jobs_per_cycle).map_err(|_| bad("ordered Job capacity overflow"))?;
    if row.offer != *offer
        || offer.version != 2
        || duty.id() != offer.lease
        || !duty.lease.initial_resident()
        || !state.fast_job_window_at_acceptance(&duty, &row)?
        || state.fast_cycle_profile_occupancy(&duty.profile, seq, limit)? != [(offer.id(), offer.lease)]
    {
        return Ok(None);
    }
    let Some(ready) = state.fast_vss_ready(offer.lease, seq)? else { return Ok(None) };
    if ready.lease != offer.lease
        || ready.cycle_sequence != seq
        || ready.accepted.block == row.accepted.block
        || !(offer.job.earliest_open_daa..=offer.job.latest_open_daa).contains(&ready.accepted.daa_score)
    {
        return Ok(None);
    }
    let JobPhaseV1::ExecBound { close, slot, .. } = row.phase else { return Ok(None) };
    let Some((claim, _)) = state.qf1_original_for_slot(close, slot)? else { return Ok(None) };
    if state.minimal_review_original_offer(claim)?.as_ref() != Some(&row)
        || state.minimal_failed_review(claim)?.is_some()
        || state.minimal_work_fault(claim)?.is_some()
    {
        return Ok(None);
    }
    let Some(finality) = state.minimal_native_final_receipt(claim)? else { return Ok(None) };
    let Some(approval) = state.verified_minimal_approval(claim)? else { return Ok(None) };
    let Some(g14) = state.minimal_review_allocation(claim, ReviewRoleV1::G14)? else { return Ok(None) };
    let receipt = approval.receipt();
    if receipt.claim != claim
        || receipt.model != offer.job.class_id
        || receipt.profile != offer.profile
        || g14.claim != claim
        || g14.role != ReviewRoleV1::G14
        || g14.selected().is_none()
        || receipt.allocations[0] != g14.id()
        || finality.claim() != claim
        || finality.work() != receipt.work_key
        || finality.block() == Hash64::default()
    {
        return Ok(None);
    }
    Ok(Some((claim, ready.rounds.map(|r| r.round))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    fn config(root: &Path, stop: bool) {
        let order = serde_json::json!({"version":1,"genesis":h(1),"template":h(2),"stopAfterPair":stop});
        fs::write(root.join(FILE), order.to_string()).unwrap();
    }

    #[test]
    fn preflight_rejects_an_order_without_a_cycle_worker() {
        let dir = tempfile::tempdir().unwrap();
        let params = kaspa_consensus_core::config::params::DEVNET_PARAMS;
        let preflight = || super::super::super::preflight(dir.path(), &params);
        preflight().unwrap();
        config(dir.path(), true);
        assert!(preflight().is_err());
        assert!(!dir.path().join(MARKER).exists());
    }

    #[test]
    fn interrupted_direct_order_only_exposes_unbound_staging_to_validation() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let stage = root.join("direct-resident");
        fs::create_dir(&stage).unwrap();
        let path = stage.join("job-template.signed");
        let staged = SignedTemplate { body: vec![0], keys: [[0; 2592]; 3], signatures: [[0; 4627]; 3] };
        assert!(Order::unpublished(root).unwrap().is_none());
        config(root, true);
        assert!(Order::unpublished(root).is_err());
        fs::write(&path, borsh::to_vec(&staged).unwrap()).unwrap();
        assert!(Order::unpublished(root).unwrap().unwrap().minimal().is_err());
        assert!(read_template(root).unwrap().is_none());
        let order = Order::read(root, h(1), h(2), true).unwrap();
        Order::bind(root, h(2), order.as_ref()).unwrap();
        assert!(Order::unpublished(root).is_err());
    }

    #[test]
    fn parallel_authority_keeps_original_marker_and_cannot_be_relabeled() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert!(Order::read(root, h(1), h(2), false).unwrap().is_none());
        assert!(!root.join(MARKER).exists());
        Order::bind(root, h(2), None).unwrap();
        assert_eq!(fs::read(root.join(MARKER)).unwrap(), h(2).as_byte_slice());
        config(root, true);
        assert!(Order::read(root, h(1), h(2), true).is_err());
    }

    #[test]
    fn preflight_is_read_only_and_rejects_missing_or_unrelated_authority() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        config(root, true);
        assert!(Order::require_absent(root).is_err());
        assert!(Order::read(root, h(1), h(2), false).is_err());
        assert!(Order::read(root, h(3), h(2), true).is_err());
        assert!(Order::read(root, h(1), h(3), true).is_err());
        assert!(Order::read(root, h(1), h(2), true).unwrap().unwrap().stop_after_pair);
        assert!(!root.join(MARKER).exists());
        fs::write(root.join(FILE), br#"{"version":1,"final":true}"#).unwrap();
        assert!(Order::read(root, h(1), h(2), true).is_err());
    }

    #[test]
    fn restart_preserves_the_two_job_cap_even_after_config_removal() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        config(root, true);
        let order = Order::read(root, h(1), h(2), true).unwrap();
        Order::bind(root, h(2), order.as_ref()).unwrap();
        let same = Order::read(root, h(1), h(2), true).unwrap();
        Order::bind(root, h(2), same.as_ref()).unwrap();
        config(root, false);
        assert!(Order::read(root, h(1), h(2), true).is_err());
        fs::remove_file(root.join(FILE)).unwrap();
        assert!(Order::read(root, h(1), h(2), true).is_err());
        assert!(Order::bind(root, h(2), None).is_err());
    }

    #[test]
    fn ordered_intents_keep_their_own_lane_and_skip_missed_cycles() {
        let pair = [(5, 3), (13, 7)];
        assert_eq!(stage(&[], None, 3, true), Stage::First);
        assert_eq!(stage(&pair, Some(5), 3, true), Stage::First);
        assert_eq!(stage(&pair[..1], None, 3, true), Stage::Hold);
        assert_eq!(stage(&pair[..1], None, 7, true), Stage::Second);
        assert_eq!(stage(&pair, Some(13), 7, true), Stage::Second);
        assert_eq!(stage(&pair, None, 7, false), Stage::Hold);
        assert_eq!(stage(&pair, None, 8, true), Stage::Hold);
        assert_eq!(stage(&pair, None, 8, false), Stage::Following);
    }

    #[test]
    fn all_four_rounds_must_be_distinct_even_across_purposes() {
        let first = [h(1), h(2)];
        assert!(distinct_rounds(first, [h(3), h(4)]));
        for second in [[h(1), h(4)], [h(3), h(1)], [h(2), h(4)], [h(3), h(2)], [h(3), h(3)], [h(3), Hash64::default()]] {
            assert!(!distinct_rounds(first, second));
        }
    }
}
