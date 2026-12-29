//! Per-Original selection. A seat is neither an approval nor a network census.
use super::{Hash64, PalwChainStateV2, Value, json};
use crate::{
    palw_gc2::registration::MINIMAL_REVIEW_VERSION, palw_minimal_review_v1::ReviewRoleV1,
    palw_tb1::panel_reply_carrier::PanelReplayDuty,
};
use std::io;

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "G14 selection differs from the Original, assignment or excluded actors")
}

fn standard(claim: Hash64, receipt: (Hash64, u64), draw: &PanelReplayDuty, excluded: (Hash64, Option<Hash64>)) -> io::Result<Value> {
    let [actor] = draw.selected.as_slice() else { return Err(invalid()) };
    let (miner, producer) = excluded;
    if draw.original != claim
        || (draw.original_block, draw.deadline) != receipt
        || actor == &miner
        || Some(*actor) == producer
        || [*actor, miner, draw.certificate].contains(&Hash64::default())
        || producer == Some(Hash64::default())
    {
        return Err(invalid());
    }
    Ok(json!({"kind":"g14","assignment":draw.certificate,"selectedActor":actor,
        "excludedMiner":miner,"excludedProducer":producer}))
}

/// Read the seat from a single selected carriage. Older draws with no retained
/// exclusion set and unassigned current contracts have no observed count.
pub fn palw_selected_review_unit_v1(state: &PalwChainStateV2, claim: Hash64, parent: Hash64) -> io::Result<Option<Value>> {
    if state.last_point().map(|p| p.block) != Some(parent) {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    let Some(receipt) = state.qf1_original_receipt(claim) else { return Ok(None) };
    let mut seat = if state.fast_final_cycle_terms(claim)?.is_some_and(|(terms, _)| terms.version == MINIMAL_REVIEW_VERSION) {
        let Some(a) = state.minimal_review_allocation(claim, ReviewRoleV1::G14)? else { return Ok(None) };
        // The history read validates the independent TB1 draw, replacement,
        // order, role, original clocks and lot even before a reply arrives.
        if state.minimal_review_allocation_by_id(a.id())?.as_ref() != Some(&a) {
            return Err(invalid());
        }
        let set = state.minimal_review_candidate_set(claim)?.ok_or_else(invalid)?;
        let c = set.candidates.iter().find(|c| Some(c.panel_id) == a.selected()).ok_or_else(invalid)?;
        if set.source.original_block != receipt.0
            || c.operator_id == set.source.miner_operator
            || c.control_group == set.miner_control_group
            || a.responsibility_source != c.responsibility_source
        {
            return Err(invalid());
        }
        json!({"kind":"minimalG14","assignment":a.id(),"selectedPanel":c.panel_id,"selectedActor":c.operator_id,
            "selectedControl":c.control_group,"excludedMiner":set.source.miner_operator,"minerControl":set.miner_control_group})
    } else {
        let (Some(draw), Some(excluded)) = (state.qf1_panel_draw(claim), state.g14_excluded_actors(claim)) else { return Ok(None) };
        standard(claim, receipt, &draw, excluded)?
    };
    seat["claim"] = json!(claim);
    seat["originalBlock"] = json!(receipt.0);
    seat["stateParent"] = json!(parent);
    seat["selectedVerifierCount"] = json!(1);
    for field in ["activeWatcherCount", "independentNodeCount", "bftQuorumReached"] {
        seat[field] = Value::Null;
    }
    Ok(Some(seat))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_single_seat_needs_the_same_original_and_both_exclusions() {
        let h = Hash64::from_u64_word;
        let mut draw = PanelReplayDuty {
            chain: [0; 64],
            original: h(1),
            original_block: h(2),
            certificate: h(3),
            deadline: 4,
            duty: [0; 64],
            selected: vec![h(5)],
        };
        let read = |draw: &PanelReplayDuty| standard(h(1), (h(2), 4), draw, (h(6), Some(h(7))));
        assert_eq!(read(&draw).unwrap()["selectedActor"], json!(h(5)));
        for group in [vec![], vec![h(5), h(5)], vec![h(6)], vec![h(7)]] {
            draw.selected = group;
            assert!(read(&draw).is_err());
        }
        draw.selected = vec![h(5)];
        draw.original_block = h(8);
        assert!(read(&draw).is_err());
        draw.original_block = h(2);
        draw.deadline = 5;
        assert!(read(&draw).is_err());
    }
}
