//! Check the exact coinbase and the old-contract drain on a retained edge.
//! A pruning snapshot, a live balance and a later spend cannot prove the drain.
use super::*;
use kaspa_consensus_core::api::Gc2ReviewedPaymentEdgeV3;
use kaspa_consensus_core::palw_state_v2::{PALW_V2_MAX_PAYOUTS_PER_BLOCK, PalwDeltaEntryV2, PalwPayoutV2};

// Inspect all three authenticated views. A later root, even one with no
// outstanding payouts, cannot discharge a retained first Court fault.
fn unfaulted_edge(parent: bool, replayed: bool, selected: bool) -> io::Result<()> {
    if parent || replayed || selected {
        return Err(pending("independent payment review crosses a selected consensus fault"));
    }
    Ok(())
}

fn ordered_drain(entries: &[PalwDeltaEntryV2]) -> io::Result<Vec<(Hash64, PalwPayoutV2)>> {
    let paid = entries.iter().filter_map(|entry| match entry {
        PalwDeltaEntryV2::Payout { key, old: Some(row), new: None } => Some((*key, *row)),
        _ => None,
    });
    let count = paid.clone().count();
    if count > PALW_V2_MAX_PAYOUTS_PER_BLOCK {
        return Err(invalid("native payment drain exceeds the original block bound"));
    }
    let mut rows = Vec::new();
    rows.try_reserve_exact(count).map_err(|e| io::Error::new(io::ErrorKind::OutOfMemory, e))?;
    rows.extend(paid);
    Ok(rows)
}

impl VirtualStateProcessor {
    pub(crate) fn gc2_read_payment_edge_v3(&self, tip: Hash64, child: Hash64) -> io::Result<Gc2ReviewedPaymentEdgeV3> {
        let profile = self.native_redemption_params_v33.isolated_gc2_profile().ok_or(ErrorKind::Unsupported)?;
        let params = self.palw_state_params_v2.as_ref().ok_or_else(|| pending("missing native payment rules"))?;
        self.gc2_checked_history_read_v1(|| {
            let (generation, _, publication) = self.lkg_virtual_state.load_gc2_versioned();
            if publication.ok_or_else(|| pending("missing GC2 ledger"))?.ledger_tip != tip {
                return Err(pending("reviewed payment generation changed"));
            }
            if child != tip && !self.gc2_is_chain_ancestor_inner_checked_v1(child, tip)? {
                return Err(invalid("reviewed edge outside selected payment history"));
            }
            let link = self.gc2_accepted_link_inner_checked_v1(child)?;
            let parent = link.parent();
            if parent == child || link.record().block != child || link.record().profile != profile.id() {
                return Err(invalid("paid history skips or changes an accepted parent"));
            }
            self.gc2_review_execution_v3(child, Some(parent))?;
            let before = self.palw_historical_parent_checked_v1(&link)?;
            let after = self.palw_certificate_state_v1(child, None)?;
            let store = self.palw_state_v2_store.try_read().ok_or_else(|| pending("GC2 payment store changing"))?.clone();
            let (root, delta) = store.delta_of_retained_v1(child).map_err(reader_store_io_error)?;
            if root != after.state().state_root() || after.state().last_point() != Some(&delta.point) || delta.point.block != child {
                return Err(invalid("paid journal is not the selected child"));
            }
            let drain = ordered_drain(&delta.entries)?;
            // The original delta replay checks the parent queue and both sides
            // of each mutation. Compare its result to the independent child read.
            let replay = before.state_owner().try_delta_v1(&delta, params, false).map_err(|e| {
                super::super::super::palw_historical_state_v1::walk_error(crate::processes::palw_state_walk::PalwStateWalkError::from(
                    e,
                ))
            })?;
            if replay.state_root() != root || replay.last_point() != Some(&delta.point) {
                return Err(invalid("native payment replay did not reproduce the selected state"));
            }
            unfaulted_edge(
                before.state().gc2_consensus_fault_receipt(profile.id())?.is_some(),
                replay.gc2_consensus_fault_receipt(profile.id())?.is_some(),
                after.state().gc2_consensus_fault_receipt(profile.id())?.is_some(),
            )?;
            let coinbase = self.check_payout_body_v1(child, &replay, Some(&delta.entries))?;
            self.check_palw_historical_state_v1(&before)?;
            self.check_palw_historical_state_v1(&after)?;
            self.gc2_clean_generation_v1(profile, generation)?;
            Ok(Gc2ReviewedPaymentEdgeV3 { tip, generation, parent, block: delta.point.block, coinbase, drain })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_fault_on_either_original_or_replayed_payment_edge_vetoes_recovery() {
        unfaulted_edge(false, false, false).unwrap();
        for (before, replay, selected) in [(true, false, false), (false, true, false), (false, false, true), (true, true, true)] {
            assert!(unfaulted_edge(before, replay, selected).is_err());
        }
    }

    #[test]
    fn recovery_rechecks_paid_order_payload_and_amount_even_when_balance_reappears() {
        let h = Hash64::from_u64_word;
        let a = PalwPayoutV2 { payload: h(5), amount: 3 };
        let b = PalwPayoutV2 { payload: h(6), amount: 7 };
        let entries = [
            PalwDeltaEntryV2::Payout { key: h(1), old: Some(a), new: None },
            PalwDeltaEntryV2::Payout { key: h(2), old: Some(b), new: None },
            PalwDeltaEntryV2::Payout { key: h(1), old: None, new: Some(a) },
        ];
        let observed = ordered_drain(&entries).unwrap();
        assert_eq!(observed, [(h(1), a), (h(2), b)]);
        assert!(ordered_drain(&entries[2..]).unwrap().is_empty());
        assert_ne!(observed, [(h(2), b), (h(1), a)]);
        for wrong in [b, PalwPayoutV2 { payload: h(7), ..a }, PalwPayoutV2 { amount: 4, ..a }] {
            assert_ne!(observed, [(h(1), wrong), (h(2), b)]);
        }
    }
}
