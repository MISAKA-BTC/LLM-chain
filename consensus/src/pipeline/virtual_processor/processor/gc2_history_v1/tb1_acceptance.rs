//! A W12 carrier's own GC2 link authenticates the proposal. The very next
//! SecurityParent edge must actually accept all its paid transactions.
//! Only the current fold can supply that child and its selected clock.
use super::*;
use crate::pipeline::virtual_processor::private_tb1_close::CloseHistory;
use kaspa_consensus_core::{
    palw_native_resource_v1::NativeChainStateV1, palw_state_v2::PalwChainStateV2,
    pow_layer0::POW_ALGO_ID_TB1_CONTROL_V1,
};

fn unavailable(why: impl ToString) -> RuleError {
    RuleError::LocalNativeCapacityUnavailable(pending(why.to_string()))
}

fn check_clock(origin: u64, elapsed: Option<u64>, exclusive: u64) -> Result<(), RuleError> {
    let elapsed = elapsed.ok_or_else(|| unavailable("missing accepting TB1 RateClock"))?;
    if origin.checked_add(elapsed).is_none_or(|clock| clock >= exclusive) {
        return Err(RuleError::InvalidGc2Header("TB1 accepting child outside original consensus time".into()));
    }
    Ok(())
}

impl VirtualStateProcessor {
    pub(super) fn check_tb1_parent_acceptance_v1(
        &self,
        header: &Header,
        link: Gc2AcceptedLink,
        acceptance: &AcceptanceData,
        parent: &NativeChainStateV1,
        selected_utxos: &impl UtxoView,
        next: Option<&PalwChainStateV2>,
    ) -> Result<(), RuleError> {
        let carrier = link.parent();
        let control = self.headers_store.get_header(carrier).map_err(unavailable)?;
        super::super::gc2_history_checked_v1::check_history_header_v1(&control, carrier).map_err(unavailable)?;
        if control.pow_algo_id != POW_ALGO_ID_TB1_CONTROL_V1 {
            return Ok(());
        }

        // Never re-enter the virtual UTXO writer or run candidate acceptance
        // recursively. Undo exactly the already selected carrier on detached
        // views, using the same authenticated state step as a normal reorg.
        let capture = self.palw_historical_view_checked_v1().map_err(unavailable)?;
        let prior = self.gc2_accepted_link_inner_checked_v1(carrier).map_err(unavailable)?;
        let state_params = self.palw_state_params_v2.as_ref().ok_or_else(|| unavailable("missing TB1 state parameters"))?;
        let store = self.palw_state_v2_store.try_read().ok_or_else(|| unavailable("native store is changing"))?.clone();
        let before = self.checked_retained_step_v1(&store, state_params, parent, carrier, true).map_err(unavailable)?;
        if before.last_point().map(|point| point.block) != Some(prior.parent())
            || self.palw_committed_root_v1(&before) != prior.parent_palw_commitment()
        {
            return Err(unavailable("retained TB1 predecessor differs from accepted link"));
        }
        let diff = self.utxo_diffs_store.get(carrier).map_err(unavailable)?;
        let view = selected_utxos.compose(diff.as_reversed());
        let history = CloseHistory(self, Some(&before));
        let txs = self.block_transactions_store.get(carrier).map_err(unavailable)?;
        let params = &self.native_redemption_params_v33;
        // Failure to reconstruct a previously accepted proposal is a local
        // history fault. It says nothing about the validity of a new child.
        let candidate =
            self.prepare_tb1_carrier(&before, &history, &control, &txs, |point| view.get(point)).map_err(unavailable)?;
        let pending = candidate.restore(params, &control, prior).map_err(unavailable)?;
        self.check_palw_historical_view_v1(&capture).map_err(unavailable)?;

        // accepted_link verifies the actual ordered child fold, the direct
        // parent, unique paid positions (including disclosure) and DAA.
        let receipt = pending
            .accepted_link(header, link, acceptance)
            .map_err(|_| RuleError::InvalidGc2Header("unaccepted or expired TB1 control original".into()))?;
        let child = next
            .filter(|s| {
                s.last_point().is_some_and(|point| {
                    (point.block, point.blue_score, point.daa_score) == (header.hash, header.blue_score, header.daa_score)
                })
            })
            .ok_or_else(|| unavailable("missing exact TB1 accepting post-state"))?;
        if receipt.statement().original.purpose == kaspa_consensus_core::palw_tb1::carriage::Purpose::PaidOriginal {
            let missing = || RuleError::InvalidGc2Header("missing exact W13 Original debit in accepting child".into());
            let tx = parent.fast_job_pending_original_transaction(carrier).map_err(unavailable)?.ok_or_else(missing)?;
            let payment = child.fast_job_original_payment(tx).map_err(unavailable)?.ok_or_else(missing)?;
            if payment.accepted.block != header.hash || payment.source().block != carrier
                || !child.fast_job_original_payment_matches(payment.offer(), payment.claim()).map_err(unavailable)?
            {
                return Err(missing());
            }
        }
        let profile =
            params.palw_fast_final600_at(header.daa_score).ok_or_else(|| unavailable("missing TB1 consensus clock profile"))?;
        check_clock(profile.origin_ms, child.selected_rate_clock_ms().map_err(unavailable)?, receipt.statement().original.deadline_ms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepting_clock_uses_selected_absolute_time_and_the_exclusive_original_boundary() {
        assert!(check_clock(90, Some(9), 100).is_ok());
        for (origin, elapsed) in [(90, 10), (90, 11), (u64::MAX, 1)] {
            assert!(matches!(check_clock(origin, Some(elapsed), 100), Err(RuleError::InvalidGc2Header(_))));
        }
        assert!(matches!(check_clock(90, None, 100), Err(RuleError::LocalNativeCapacityUnavailable(_))));
    }
}
