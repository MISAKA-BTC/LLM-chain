//! Read-only status for the selected G14 sweep. No RPC cursor participates
//! in consensus. A committed hint is rechecked before contributing to depth.
use super::*;
use crate::palw_state_v2::moe3_award::{AwardReceipt, LockedAward};

pub(in crate::palw_state_v2::moe3_award) struct Observation {
    pub depth: Option<u64>,
    pub progress: serde_json::Value,
}

pub(in crate::palw_state_v2::moe3_award) fn observe_g14(
    state: &PalwChainStateV2,
    claim: Hash64,
    receipt: &AwardReceipt,
    locked: &LockedAward,
    required: u64,
    mut selected: impl FnMut(&EconomicAnchorRow) -> bool,
) -> Result<Option<Observation>, &'static str> {
    let tip = state.last_point().ok_or("missing selected maturity point")?;
    let route = state.kernel_route.as_ref().ok_or("missing G14 progress state")?;
    let raw = route.aux.get(&(TABLE, MaturitySearch::key(claim)));
    let rules = state.gc2_protocol_manifest().map_err(|_| "invalid G14 maturity profile")?.and_then(|p| p.maturity);
    // A G05 cursor may predate the GC2 profile. Never infer activation from
    // the current DAA alone, and preserve the pre-G05 observation contract.
    if raw.is_none() && !route.aux.contains_key(&(TABLE, CURSOR.to_vec())) && !rules.is_some_and(|r| tip.daa_score >= r.from_daa) {
        return Ok(None);
    }
    let (_, limit, bytes) = match rules {
        Some(r) if tip.daa_score >= r.from_daa => DeferredMaturityBudget {
            max_original_depth: r.max_original_depth,
            max_custody_bytes: usize::try_from(r.max_custody_bytes).map_err(|_| "invalid custody cap")?,
            max_progress_bytes: usize::try_from(r.max_progress_bytes).map_err(|_| "invalid progress cap")?,
        }
        .bounds(required)?,
        Some(_) => return Err("G14 progress before its maturity cut"),
        None => DeferredMaturityBudget::dimensions(required)?,
    };
    let search = raw.map(|row| MaturitySearch::decode(row, receipt.block, locked.policy, required, bytes)).transpose()?;
    let mut claims = BTreeSet::new();
    let mut blocks = BTreeSet::new();
    let mut keep = |row: &EconomicAnchorRow| -> Result<bool, &'static str> {
        if row.claim == claim
            || row.block == receipt.block
            || row.blue <= locked.award_blue
            || row.daa < locked.award_daa
            || row.daa > tip.daa_score
            || row.blue > tip.blue_score
            || !state.qf1_same_v5_anchor(row)?
            || !state.qf1_v5_release_court_ready(row.claim, tip.daa_score)?
            || !selected(row)
        {
            return Ok(false);
        }
        if !claims.insert(row.claim) || !blocks.insert(row.block) {
            return Err("repeated G14 confirmation identity");
        }
        Ok(true)
    };
    let mut visited = 0;
    let mut count = 0u64;
    let mut retained = BTreeSet::new();
    if let Some(saved) = &search {
        for row in &saved.anchors {
            visited += 1;
            if keep(row)? {
                retained.insert(row.ordinal);
                count += 1;
            }
        }
    }
    // Reopen newest first: history and Court outcomes can change between
    // a persisted pass and this RPC. Only a full scan can prove a deficit.
    let mut cursor = EconomicAnchorCursor::Newest;
    while count < required && visited < limit && cursor != EconomicAnchorCursor::Done {
        let allowance = (limit - visited).min(32).min(usize::try_from(required - count).map_err(|_| "invalid G14 depth")?);
        let page = state.qf1_filter_economic_anchor_page(locked.award_blue, cursor, allowance, |row| {
            if retained.contains(&row.ordinal) {
                return Ok(false);
            }
            keep(row)
        })?;
        visited += page.read;
        count += page.eligible.len() as u64;
        cursor = page.next;
    }
    let complete = count == required || cursor == EconomicAnchorCursor::Done;
    Ok(Some(Observation {
        depth: complete.then_some(count),
        progress: serde_json::json!({
            "selectedPoint":tip.block, "award":receipt.block,
            "passFinished":search.as_ref().map(|s| s.done),
            "beforeOrdinal":search.as_ref().filter(|s| !s.done && s.before != 0).map(|s| s.before.to_string()),
            "retainedHints":search.as_ref().map(|s| s.anchors.len()),
            "readLimit":limit,"readCount":visited,"scanComplete":complete
        }),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_state_v2::moe3_award::maturity_receipt::restore_tests::selected_status_fixture;

    fn save(state: &mut PalwChainStateV2, claim: Hash64, saved: &MaturitySearch) {
        let rows = &mut state.kernel_route.as_mut().unwrap().aux;
        rows.insert((TABLE, CURSOR.to_vec()), borsh::to_vec(&claim).unwrap());
        rows.insert((TABLE, MaturitySearch::key(claim)), borsh::to_vec(saved).unwrap());
    }

    fn search(state: &PalwChainStateV2, claim: Hash64) -> MaturitySearch {
        let rules = deferred_award_contract(state.kernel_route.as_ref().unwrap(), claim).unwrap();
        let award = state.moe3_award_receipt(claim).unwrap();
        MaturitySearch::new(award.block, rules.policy_digest, rules.economic_depth)
    }

    #[test]
    fn g14_status_never_reports_a_deficit_from_a_truncated_or_unavailable_pass() {
        let (mut state, claim) = selected_status_fixture();
        let mut saved = search(&state, claim);
        saved.before = 4;
        save(&mut state, claim, &saved);
        let initial = state.state_root();
        // Ordinals 5 and 4 are held. Ordinal 3 is not on this selected path.
        // Ordinal 2 could qualify, but is outside the 2d+1 read budget.
        let status = state
            .moe3_deferred_award_status_with_history(claim, |low, high| {
                low != Hash64::from_u64_word(403) && high != Hash64::from_u64_word(403)
            })
            .unwrap()
            .unwrap();
        let scan = &status["g14ConfirmationSearch"];
        assert_eq!(scan["readCount"], 3);
        assert_eq!(scan["readLimit"], 3);
        assert_eq!(scan["beforeOrdinal"], "4");
        assert_eq!(scan["scanComplete"], false);
        assert_eq!(status["economicPendingReason"], "g14-selected-search-incomplete");
        for key in ["confirmationQuantity", "confirmationContext", "economicConditionsMet", "eligibleLaterAnchorsUpToRequired"] {
            assert!(status[key].is_null());
        }
        let unavailable = state.moe3_deferred_award_status(claim).unwrap().unwrap();
        assert_eq!(unavailable["economicPendingReason"], "selected-ancestry-unavailable");
        assert_eq!(unavailable["g14ConfirmationSearch"]["scanComplete"], false);
        assert_eq!(state.state_root(), initial);
        let raw = &state.kernel_route.as_ref().unwrap().aux[&(TABLE, MaturitySearch::key(claim))];
        assert_eq!(raw, &borsh::to_vec(&saved).unwrap());
    }

    #[test]
    fn retained_g14_hints_are_rechecked_on_the_current_selected_history() {
        let (mut state, claim) = selected_status_fixture();
        let mut saved = search(&state, claim);
        let retained = EconomicAnchorRow::at(state.kernel_route.as_ref().unwrap(), 2).unwrap();
        saved.anchors.push(retained);
        saved.before = 2;
        save(&mut state, claim, &saved);
        let eligible = state.moe3_deferred_award_status_with_history(claim, |_, _| true).unwrap().unwrap();
        assert_eq!(eligible["g14ConfirmationSearch"]["readCount"], 1);
        assert_eq!(eligible["confirmationQuantity"]["certifiedDepth"], 1);
        assert_eq!(eligible["spendable"], false);
        let other = state.moe3_deferred_award_status_with_history(claim, |_, _| false).unwrap().unwrap();
        assert!(other["confirmationQuantity"].is_null());
        assert_eq!(other["g14ConfirmationSearch"]["readCount"], 3);
        assert_eq!(other["g14ConfirmationSearch"]["scanComplete"], false);
    }

    #[test]
    fn restore_binds_progress_to_the_exact_ordinal_and_preserves_held_rows() {
        let (state, claim) = selected_status_fixture();
        let route = state.kernel_route.as_ref().unwrap();
        let mut saved = search(&state, claim);
        // A Court hold affects qualification but cannot erase the original.
        saved.before = 4;
        saved.anchors.push(EconomicAnchorRow::at(route, 3).unwrap());
        assert!(saved.check_originals(route, claim, 21, 12).is_ok());
        for bad in [1, 6, u64::MAX] {
            let mut broken = saved.clone();
            broken.before = bad;
            assert!(broken.check_originals(route, claim, 21, 12).is_err());
        }
        saved.anchors[0].subject = Hash64::default();
        assert!(saved.check_originals(route, claim, 21, 12).is_err());
    }
}
