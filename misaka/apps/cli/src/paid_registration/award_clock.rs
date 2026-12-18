//! Snapshot for the immediate post-Final (v4) market path. Funding room
//! alone cannot establish what the selected parent will permit at award.
use kaspa_consensus_core::{
    config::params::Params,
    palw_state_v2::{PaidDevnetTransitionRulesV1, PalwChainStateV2, PalwStateParamsV2},
    palw_vesting_v1::palw_chain_vesting_halted_v1,
};
use serde_json::{Value, json};

/// The native payment rechecks both parent and current state at the actual
/// award. No future Final baseline or payment time exists at registration.
pub(super) fn immediate_award_clock(params: &Params, cfg: &PalwStateParamsV2, parent: &PalwChainStateV2, candidate: u64) -> Value {
    let depth = if params.palw_audit_2026_09_23_active_at(candidate) { params.palw_settled_anchor_depth } else { None };
    let halted = palw_chain_vesting_halted_v1(parent, depth, candidate, cfg.window_court());
    let ticks = params.paid_devnet_transition_rules_at(candidate) == PaidDevnetTransitionRulesV1::G14SettledAnchors;
    json!({
        "evaluatedAtDaa": candidate,
        "settledAnchors": parent.settled_attempt_finals(),
        "requiredDepth": depth,
        "halted": halted,
        "v4FinalTicksThisClockUnderCurrentRules": ticks,
        "currentHold": halted.then_some("FOW1 export awaits settled-anchor maturity"),
        "recheckAtAward": true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{config::params::palw_t12_shipped_params, palw_mode_v2::PalwConsensusMode};

    #[test]
    fn v4_quote_distinguishes_halt_from_unconfigured_depth() {
        let mut params = palw_t12_shipped_params();
        let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else { panic!() };
        let state = PalwChainStateV2::genesis();
        let cfg = &bundle.state;
        let now = 32_044;
        let at = immediate_award_clock(&params, cfg, &state, now);
        assert_eq!(at["requiredDepth"], 30);
        assert_eq!(at["halted"], true);
        assert_eq!(at["v4FinalTicksThisClockUnderCurrentRules"], false);
        assert_eq!(at["currentHold"], "FOW1 export awaits settled-anchor maturity");
        assert_eq!(at["recheckAtAward"], true);
        params.palw_settled_anchor_depth = None;
        let off = immediate_award_clock(&params, cfg, &state, now);
        assert_eq!(off["requiredDepth"], Value::Null);
        assert_eq!(off["halted"], false);
        assert_eq!(off["currentHold"], Value::Null);
        assert_eq!(off["recheckAtAward"], true);
    }
}
