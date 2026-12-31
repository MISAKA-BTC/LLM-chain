//! A forecast from a template never expires a miner authorization. A selected
//! header binds its parent's state, so the caller must also inspect its body.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntakeEnd {
    Panel(u64),
    PostFinal(u64),
}

impl IntakeEnd {
    /// Blue strictly increases. DAA may stay flat, including on the last
    /// admissible DAA. Return the first excluded score for the worker report.
    pub fn selected(tip_blue: u64, tip_daa: u64, panel_close: u64, last_final: Option<u64>) -> Option<Self> {
        if tip_blue.saturating_add(1) >= panel_close {
            return Some(Self::Panel(panel_close));
        }
        last_final.filter(|last| tip_daa > *last).and_then(|last| last.checked_add(1)).map(Self::PostFinal)
    }

    pub fn limits(self) -> (Option<u64>, Option<u64>) {
        match self {
            Self::Panel(blue) => (Some(blue), None),
            Self::PostFinal(daa) => (None, Some(daa)),
        }
    }
}

#[derive(Debug)]
pub struct FinalClockWait;

impl FinalClockWait {
    pub fn needed(tip_daa: u64, candidate_daa: u64, last_final: Option<u64>) -> bool {
        last_final.is_some_and(|last| tip_daa <= last && candidate_daa > last)
    }
}

impl std::fmt::Display for FinalClockWait {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str("only the candidate has passed the signed Final deadline")
    }
}

impl std::error::Error for FinalClockWait {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candidate_can_reopen_at_the_same_selected_final_daa() {
        let last = Some(116);
        assert_eq!(IntakeEnd::selected(98, 116, 100, last), None);
        assert!(FinalClockWait::needed(116, 117, last));
        assert!(!FinalClockWait::needed(116, 116, last));
        assert!(!FinalClockWait::needed(117, 118, last));
        assert_eq!(IntakeEnd::selected(98, 117, 100, last).unwrap().limits(), (None, Some(117)));
    }

    #[test]
    fn panel_exclusion_and_legacy_no_final_deadline_are_preserved() {
        for last in [None, Some(116)] {
            assert_eq!(IntakeEnd::selected(99, 115, 100, last).unwrap().limits(), (Some(100), None));
            assert_eq!(IntakeEnd::selected(u64::MAX, 115, u64::MAX, last), Some(IntakeEnd::Panel(u64::MAX)));
        }
        assert_eq!(IntakeEnd::selected(98, 117, 100, None), None);
        assert!(!FinalClockWait::needed(116, 117, None));
        assert_eq!(IntakeEnd::selected(98, u64::MAX, 100, Some(u64::MAX)), None);
    }
}

use super::{Hash64, PalwChainStateV2};
use kaspa_consensus_core::palw_tb1::qf1_original_carrier::clock::Review;

pub fn selected_epoch(state: &PalwChainStateV2, preparation: Hash64) -> std::io::Result<bool> {
    Ok(state.tb1_common_prepared_epoch(preparation)?.is_some_and(|e| e.has_selected_joint()))
}

pub async fn review(
    client: &kaspa_wrpc_client::KaspaRpcClient,
    state: &PalwChainStateV2,
    tip: &kaspa_rpc_core::RpcHeader,
    close: Hash64,
    slot: u64,
    clock: Option<(u64, u64)>,
) -> Result<Review, Box<dyn std::error::Error>> {
    use kaspa_rpc_core::api::rpc::RpcApi;
    let result = super::read_with_transport_retry(|| {
        client.get_palw_fence_schedule(kaspa_rpc_core::GetPalwFenceScheduleRequest {
            view: "tb1-original-clock".into(),
            key: format!("{}/{close}/{slot}", tip.hash),
        })
    })
    .await?;
    if !result.available || !result.found || result.now_daa != tip.daa_score || result.view_json.len() > 4096 {
        return Err("Original reservation review unavailable".into());
    }
    let review: Review = serde_json::from_str(&result.view_json)?;
    if review.tip_daa != tip.daa_score
        || review.blue <= tip.blue_score
        || review.daa < tip.daa_score
        || clock.is_some_and(|expected| expected != (review.blue, review.daa))
    {
        return Err(super::CandidateTipChanged.into());
    }
    review.verify_hint(state, tip.hash, close, slot, review.blue, review.daa)?;
    Ok(review)
}

impl IntakeEnd {
    pub fn for_contract(selected: bool, blue: u64, daa: u64, panel: u64, last_final: Option<u64>) -> Option<Self> {
        if !selected {
            return Self::selected(blue, daa, panel, last_final);
        }
        last_final.filter(|last| daa > *last).and_then(|last| last.checked_add(1)).map(Self::PostFinal)
    }
}

#[test]
fn selected_reservation_preserves_signed_final_across_blue_jumps() {
    assert_eq!(IntakeEnd::for_contract(false, 100, 50, 99, Some(50)), Some(IntakeEnd::Panel(99)));
    assert_eq!(IntakeEnd::for_contract(true, 100, 50, 99, Some(50)), None);
    assert_eq!(IntakeEnd::for_contract(true, 100, 51, 99, Some(50)), Some(IntakeEnd::PostFinal(51)));
}

/// A remote answer may postpone a signature. It cannot admit a transaction.
/// Always check the local selected duty and the actual template clock as well.
pub async fn require_follow(
    state: &PalwChainStateV2,
    online: Option<(&kaspa_wrpc_client::KaspaRpcClient, &kaspa_rpc_core::RpcHeader)>,
    job: super::Moe2AwardReference,
    blue: u64,
    daa: u64,
    final_stage: bool,
) -> Result<bool, Box<dyn std::error::Error>> {
    use kaspa_consensus_core::palw_tb1::common_role::handover::generation::edge_contract::anchor::paid_close::FollowClock;
    use kaspa_rpc_core::api::rpc::RpcApi;
    let Some(row) = state.tb1_exec_close_receipt(job.close) else { return Ok(false) };
    if !selected_epoch(state, row.preparation)? {
        return Ok(false);
    }
    let (client, tip) = online.ok_or("selected paid follow-up requires live history")?;
    let stage = if final_stage { "final" } else { "g14" };
    let key = format!("{}/{}/{}/{}/{stage}", tip.hash, job.close, job.slot, job.claim);
    let result = super::read_with_transport_retry(|| {
        client
            .get_palw_fence_schedule(kaspa_rpc_core::GetPalwFenceScheduleRequest { view: "tb1-follow-clock".into(), key: key.clone() })
    })
    .await;
    if super::read_with_transport_retry(|| client.get_block_dag_info()).await?.sink != tip.hash {
        return Err(super::CandidateTipChanged.into());
    }
    let result = result?;
    if !result.available || !result.found || result.now_daa != tip.daa_score || result.view_json.len() > 4096 {
        return Err("unavailable paid follow-up reservation".into());
    }
    let hint: FollowClock = serde_json::from_str(&result.view_json)?;
    if hint.tip_daa != tip.daa_score
        || blue <= tip.blue_score
        || daa < tip.daa_score
        || !hint.matches(state, tip.hash, job, blue, daa, final_stage)
    {
        return Err(super::CandidateTipChanged.into());
    }
    if hint.edge.is_none() {
        if final_stage {
            return Err(super::FinalNotReady.into());
        }
        return Err(super::ApprovalClockWait.into());
    }
    Ok(true)
}
