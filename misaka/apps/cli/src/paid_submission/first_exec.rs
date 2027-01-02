//! Review ordinary paid closes against one selected budget before signing a
//! shared carrier or handing a retained packet back to the submission path.
use super::{error, selected_carriage};
use crate::{CliError, CliResult, wallet};
use kaspa_consensus_core::{
    Hash64,
    config::params::Params,
    palw_bond_budget_v1::{PalwBondBudgetPolicyV1, PalwBondBudgetStateV1, PalwBudgetAskV1},
    palw_mode_v2::PalwConsensusMode,
    palw_model_market_v1::moe2::{Moe2WorkerPlan, settlement::Moe2ExecSlot},
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{
        exec_close_carrier::ExecCloseCarrier,
        mad2_admission::AdmissionDecision,
        exec_registration::{ExecRegistration, ExecRegistrationProfile},
        moe2_exec_close::{check_quote_window, check_registered_quote},
    },
};
use std::collections::BTreeMap;

pub(super) fn configured(params: &Params) -> bool {
    params.first_exec_schedule().is_some()
}

fn active(params: &Params, daa: u64) -> bool {
    params.first_exec_schedule().is_some_and(|fence| fence.active_at(daa))
}

pub(super) fn current_registered(params: &Params, daa: u64) -> bool {
    kaspa_consensus_core::palw_tb1::mad2_admission::registration::registered_hex64_active(params, daa)
}

// A live submission is distinct from reading historical receipts. Pin both
// the endpoint session and the publication even when the selected tip repeats.
pub(super) struct Publication {
    session: kaspa_wrpc_client::client::ReadSession,
    sample: kaspa_rpc_core::market_position::PositionPublication,
    tip: Hash64,
}

impl Publication {
    pub(super) async fn begin(node: &wallet::NodeView, tip: Hash64) -> Result<Self, CliError> {
        let session = node.client.read_session();
        let sample = misaka_palw_sdk::resident_job::live_publication(&node.client, &node.params, tip).await.map_err(error)?;
        if !node.client.same_read_session(&session) {
            return Err(error("EXEC endpoint changed while opening the selected publication"));
        }
        Ok(Self { session, sample, tip })
    }

    pub(super) fn connected(&self, node: &wallet::NodeView) -> bool {
        node.client.same_read_session(&self.session)
    }

    pub(super) async fn check(&self, node: &wallet::NodeView, head: &kaspa_rpc_core::RpcHeader) -> CliResult {
        let after = misaka_palw_sdk::resident_job::live_publication(&node.client, &node.params, self.tip).await.map_err(error)?;
        if head.hash != self.tip || self.sample != after || after.selected_daa().is_some_and(|daa| daa != head.daa_score)
            || !node.client.same_read_session(&self.session)
        {
            return Err(error("EXEC session or publication changed during review; preserve the signed group"));
        }
        Ok(())
    }
}

fn same_admission(
    accepted: Hash64, prepared: Option<(Hash64, AdmissionDecision)>, selected: Option<(Hash64, AdmissionDecision)>,
) -> bool {
    prepared.is_some_and(|(id, decision)| id == accepted && decision.yes) && prepared == selected
}

fn allows_close(open: u64, end: u64, valid_from: u64, deadline: u64, candidate: u64, current: bool) -> bool {
    (open..end).contains(&candidate) && deadline >= end && (!current || (valid_from..=deadline).contains(&candidate))
}

// The actual close hash does not exist yet. As in the single-registration
// quote, the pinned block identifies only this discarded scratch namespace.
fn reserve_group(
    selected: &PalwBondBudgetStateV1,
    policy: &PalwBondBudgetPolicyV1,
    anchor: Hash64,
    preparation_daa: u64,
    slots: &[(Moe2ExecSlot, u64, PalwBudgetAskV1)],
) -> CliResult {
    let mut scratch = selected.clone();
    let mut writes = Vec::new();
    for (slot, capital, ask) in slots {
        check_quote_window(&slot.quote, anchor, preparation_daa).map_err(error)?;
        slot.reserve_budget(&mut scratch, policy, *capital, *ask, &mut writes)
            .map_err(|why| error(format!("paid EXEC slot {} exceeds the selected group budget: {why:?}", slot.slot)))?;
    }
    Ok(())
}

pub(super) fn review_verified(
    params: &Params,
    selected: &PalwChainStateV2,
    prepared: &PalwChainStateV2,
    preparation_daa: u64,
    pinned: Hash64,
    close_daa: u64,
    rows: &BTreeMap<u64, ExecRegistration<'_>>,
    fresh: bool,
) -> CliResult {
    // A saved packet submitted under current registration rules needs the
    // same model and funding review as a fresh carrier, even without a T12 fence.
    let current = fresh || current_registered(params, close_daa);
    if !current && !active(params, close_daa) {
        return Ok(());
    }
    // Native FastJob transfers its existing offer via FFEXE002. The
    // conventional close cannot adopt one or charge it a second time.
    if rows.values().any(|row| row.fast_final.is_some()) {
        return Err(error("pre-funded FastJob requires its native EXEC close"));
    }
    if !rows.values().any(|row| matches!(row.profile, ExecRegistrationProfile::RegisteredPaidHex64 { .. })) {
        return Ok(());
    }
    let point = selected.last_point().ok_or_else(|| error("missing paid EXEC parent"))?;
    let anchor = prepared.last_point().ok_or_else(|| error("missing paid EXEC preparation parent"))?;
    if active(params, close_daa) {
        let fence = params.first_exec_schedule().ok_or_else(|| error("missing first EXEC fence"))?;
        misaka_cli::paid_registration::check_first_exec_parent(fence, selected.bond_budget(), point.daa_score, close_daa)
            .map_err(error)?;
    }
    let budget = selected.bond_budget().ok_or_else(|| error("missing paid EXEC budget"))?;
    let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
        return Err(error("missing paid EXEC rules"));
    };
    let policy = &bundle.state.bond_budget().ok_or_else(|| error("missing paid EXEC budget policy"))?.policy;
    let cut = params.palw_current_protocol_cut();
    let mut slots = Vec::new();
    for (&slot, row) in rows {
        let ExecRegistrationProfile::RegisteredPaidHex64 { accepted, descriptor, .. } = row.profile else { continue };
        let quote = row.quote.ok_or_else(|| error("paid EXEC registration has no quote"))?;
        let class = prepared.class(&quote.model).ok_or_else(|| error("missing paid EXEC class at preparation"))?;
        check_registered_quote(&quote, class.artifact_root, class.registered_daa).map_err(error)?;
        if (quote.model, quote.artifact_root, quote.plan) != (row.class_id, row.model_root, Moe2WorkerPlan::Moe3Atoms)
            || !allows_close(row.open_daa, row.deadline_exclusive_daa, quote.valid_from, quote.deadline, close_daa, current)
            || !row.ticket_qualified_panel
            || selected
                .bond(&quote.funding_bond)
                .is_none_or(|bond| prepared.bond(&quote.funding_bond).is_none_or(|prior| prior.pubkey != bond.pubkey))
        {
            return Err(error("paid EXEC differs from its signed funding, model or original deadline"));
        }
        let before = prepared.effective_admission_receipt_at_cut(quote.model, preparation_daa, cut);
        let after = selected.effective_admission_receipt_at_cut(quote.model, close_daa, cut);
        let initial = params.isolated_genesis_model(quote.model);
        if initial.is_none() && current && !same_admission(accepted, before, after) {
            return Err(error("paid EXEC admission receipt changed since preparation"));
        }
        for (state, daa, receipt) in [(prepared, preparation_daa, before), (selected, close_daa, after)] {
            if let Some(model) = initial.as_ref() {
                // Both selected points must resolve the same native Genesis opening.
                if receipt.is_some() || model.artifact != quote.artifact_root
                    || state.paid_model_input_at(params, quote.model, daa).map_err(error)? != Some((accepted, descriptor))
                {
                    return Err(error("paid EXEC Genesis authorization differs at preparation or close"));
                }
                continue;
            }
            if (current && !state.common_model_authorized(quote.model))
                || !state.model_mining_authorized_at_cut(quote.model, daa, cut)
                || state.moe3_market(quote.model).is_none()
                || !receipt.is_some_and(|(id, decision)| {
                    id == accepted
                        && decision.yes
                        && (!current || (decision.proposal.model == row.class_id
                            && kaspa_consensus_core::palw_tb1::mad2_admission::registration::active_kernel(params, daa)
                                == Some(decision.proposal.kernel_contract)))
                        && decision.proposal.descriptor == descriptor
                        && decision.proposal.artifact_root == quote.artifact_root
                })
            {
                return Err(error("paid EXEC model authorization differs at preparation or close"));
            }
        }
        let (capital, ask) = quote
            .budget_ask_at(params, selected, close_daa)
            .map_err(|why| error(format!("paid EXEC slot {slot} has invalid funding terms: {why:?}")))?;
        let post = params
            .palw_post_final_policy_at(close_daa)
            .ok_or_else(|| error("missing paid EXEC PostFinal policy"))?
            .terms(row.open_daa, row.court_policy.ok_or_else(|| error("missing paid EXEC Court clock"))?, ask.reward_sompi)
            .map_err(error)?;
        if row.post_final != Some(post)
            || close_daa > post.last_final_daa
            || ask.liability_sompi < u128::from(post.miner_liability_sompi)
        {
            return Err(error("paid EXEC lacks its original PostFinal liability or window"));
        }
        slots.push((Moe2ExecSlot { registration: row.key, slot, close: pinned, close_daa, quote }, capital, ask));
    }
    reserve_group(budget, policy, anchor.block, preparation_daa, &slots)
}

pub(super) async fn review_position(
    node: &wallet::NodeView,
    selected: &PalwChainStateV2,
    head: &kaspa_rpc_core::RpcHeader,
    close: &ExecCloseCarrier<'_>,
    blue: u64,
    daa: u64,
) -> CliResult {
    if !selected.tb1_common_prepared_epoch(close.preparation).map_err(error)?.is_some_and(|e| e.has_selected_joint()) {
        return close
            .closure
            .round
            .accepts_exec_close_at(blue, daa)
            .then_some(())
            .ok_or_else(|| error("EXEC outside the original fixed close window"));
    }
    let point = selected.last_point().ok_or_else(|| error("missing EXEC state point"))?;
    let pair = selected
        .tb1_prepared_mining_pair(close.preparation, point.block)
        .map_err(error)?
        .ok_or_else(|| error("missing EXEC qualification"))?;
    if close.qualified_rounds.as_bytes() != pair.commitment()
        || close.closure.round.id() != pair.exec().id()
        || close.closure.qual_root != pair.exec_qual()
        || misaka_cli::paid_registration::edge::review(&node.client, &node.params, selected, close.preparation, &pair, head, blue, daa)
            .await
            .map_err(error)?
            .is_none()
    {
        return Err(error("EXEC differs from selected candidate or original qualification"));
    }
    Ok(())
}

pub(super) async fn review_saved(
    node: &wallet::NodeView,
    selected: &PalwChainStateV2,
    head: &kaspa_rpc_core::RpcHeader,
    close: &ExecCloseCarrier<'_>,
    blue: u64,
    daa: u64,
) -> CliResult {
    review_position(node, selected, head, close, blue, daa).await?;
    let pinned = head.hash;
    if !current_registered(&node.params, daa) && !active(&node.params, daa) {
        return Ok(());
    }
    let (prepared, header) = selected_carriage(node, close.preparation).await?;
    let rows = close
        .verify_records(pinned, close.closure.commitment(pinned), |quote| {
            prepared.state.bond(&quote.funding_bond).map(|bond| bond.pubkey.as_slice())
        })
        .map_err(|why| error(format!("saved EXEC signature or funding differs: {why:?}")))?;
    if rows.values().any(|row| matches!(row.profile, ExecRegistrationProfile::RegisteredPaidHex64 { .. })) {
        let point = selected.last_point().ok_or_else(|| error("missing saved EXEC parent"))?;
        let rounds = selected
            .tb1_prepared_mining_pair(close.preparation, point.block)
            .map_err(error)?
            .ok_or_else(|| error("saved EXEC lost its selected PREPARED pair"))?;
        if close.qualified_rounds.as_bytes() != rounds.commitment()
            || close.closure.round.id() != rounds.exec().id()
            || close.closure.qual_root != rounds.exec_qual()
            || rows.values().any(|row| {
                rounds.panel().release_from_daa >= row.deadline_exclusive_daa
                    || row.post_final.is_some_and(|post| rounds.panel().release_from_daa > post.last_final_daa)
            })
        {
            return Err(error("saved EXEC differs from the selected rounds or original PANEL window"));
        }
    }
    review_verified(&node.params, selected, &prepared.state, header.daa_score, pinned, daa, &rows, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        palw_bond_budget_v1::{
            PalwAllocationEpochV1, PalwAllocationWeightV1, PalwModelBudgetRowV1,
            first_lead::{ExecHistory, Testnet12Fence},
        },
        palw_model_market_v1::moe2::{Moe2PriceLimits, Moe2QuantityLimits, settlement::Moe2PreDrawQuote},
        palw_state_v2::PalwBondKeyV2,
        tx::TransactionOutpoint,
    };

    #[test]
    fn retained_exec_requires_the_same_approved_model_on_both_cuts() {
        use kaspa_consensus_core::{palw_qf1::ReadoutMetadata, palw_tb1::mad2_admission::AdmissionProposal};
        let h = Hash64::from_u64_word;
        let decision = AdmissionDecision {
            anchor: h(1), yes: true, marker: [1; 64],
            proposal: AdmissionProposal {
                proposal_id: h(2), model: h(3), artifact_root: h(4), registration_ref: h(5),
                readout: ReadoutMetadata { manifest: h(6), final_norm: 1, scales: std::array::from_fn(|_| h(7)) },
                descriptor: h(8), kernel_contract: h(9), measurement_ref: None, policy: h(10),
                policy_version: 1, generation: 2, deadline_exclusive: 100,
            },
        };
        let old = Some((h(11), decision));
        assert!(same_admission(h(11), old, old));
        assert!(!same_admission(h(11), None, None));
        assert!(!same_admission(h(11), old, None));
        assert!(!same_admission(h(11), old, Some((h(12), decision))));
        let mut changed = decision;
        changed.proposal.generation += 1;
        assert!(!same_admission(h(11), old, Some((h(11), changed))));
        let revoked = Some((h(11), AdmissionDecision { yes: false, ..decision }));
        assert!(!same_admission(h(11), revoked, revoked));
    }

    #[test]
    fn retained_exec_preserves_quote_and_exclusive_registration_deadlines() {
        assert!(!allows_close(10, 20, 13, 20, 12, true));
        assert!(allows_close(10, 20, 13, 20, 13, true));
        assert!(allows_close(10, 20, 13, 20, 19, true));
        assert!(!allows_close(10, 20, 13, 20, 20, true));
        assert!(!allows_close(10, 20, 13, 19, 17, true));
        assert!(allows_close(10, 20, 13, 20, 12, false));
    }

    #[test]
    fn saved_exec_review_starts_only_at_the_v4_boundary() {
        let mut params = kaspa_consensus_core::config::params::palw_t12_shipped_params();
        let mut fence = Testnet12Fence {
            genesis: params.genesis.hash,
            prior_params: params.consensus_params_id(),
            prior_schedule: params.consensus_schedule_id(),
            activation_daa: 33_519,
            openings: [None; 7],
            exec_history: None,
        };
        params.palw_first_lead_t12 = Some(fence);
        assert!(!configured(&params));
        assert!(!active(&params, 33_520));
        fence.activation_daa = 33_520;
        fence.exec_history = Some(ExecHistory {
            through_daa: 33_519,
            selected_block: Hash64::from_u64_word(1),
            census: Hash64::from_u64_word(2),
            unused_mask: 1,
        });
        params.palw_first_lead_t12 = Some(fence);
        assert!(configured(&params));
        assert!(!active(&params, 33_519));
        assert!(active(&params, 33_520));
        let pending = misaka_cli::paid_registration::check_first_exec_parent(&fence, None, 33_519, 33_520).unwrap_err();
        assert!(pending.is::<misaka_cli::paid_registration::AllocationPending>());
    }

    #[test]
    fn shared_exec_quotes_cannot_each_spend_the_same_available_reward() {
        let id = Hash64::from_u64_word;
        let policy = PalwBondBudgetPolicyV1::unapproved_probe_v1();
        let weight = PalwAllocationWeightV1::from_u64(1);
        let model = id(1);
        let anchor = id(2);
        let mut selected = PalwBondBudgetStateV1::new(0, &policy);
        selected.header.allocation = Some(PalwAllocationEpochV1 { index: 2, start_daa: 2, sum_a: weight, accrued_sompi: 1_999 });
        selected.models.insert(model, PalwModelBudgetRowV1 { epoch: 2, capital: 10_000, weight, reserved_sompi: 0 });
        let entry = |slot| {
            let quote = Moe2PreDrawQuote {
                funding_bond: PalwBondKeyV2(TransactionOutpoint::new(id(slot), 0)),
                model,
                artifact_root: id(3),
                policy: policy.digest(),
                quote_anchor: anchor,
                valid_from: 2,
                deadline: 5,
                limits: Moe2QuantityLimits {
                    max_reward: 1000,
                    max_purchase_sompi: 300,
                    min_out: 1,
                    max_purchase_units: 300,
                    max_lp_sompi: 200,
                    max_lp_units: 200,
                },
                plan: Moe2WorkerPlan::Moe3Atoms,
                price_limits: Moe2PriceLimits { max_output_slippage_bps: 0, max_purchase_impact_bps: 10_000 },
            };
            let row = Moe2ExecSlot { registration: id(slot).as_bytes(), slot, close: id(4), close_daa: 3, quote };
            (row, 10_000, PalwBudgetAskV1 { reward_sompi: 1000, liability_sompi: 1200, ..Default::default() })
        };
        let rows = [entry(7), entry(8)];
        let before = selected.clone();
        for row in rows {
            reserve_group(&selected, &policy, anchor, 2, &[row]).unwrap();
        }
        assert!(reserve_group(&selected, &policy, anchor, 2, &rows).unwrap_err().msg.contains("slot 8"));
        assert_eq!(selected, before);
        selected.header.allocation.as_mut().unwrap().accrued_sompi = 2_000;
        reserve_group(&selected, &policy, anchor, 2, &rows).unwrap();
        assert!(reserve_group(&selected, &policy, id(9), 2, &rows).is_err());
        assert!(reserve_group(&selected, &policy, anchor, 1, &rows).is_err());
        assert!(selected.claims.is_empty());
        assert_eq!(selected.models[&model].reserved_sompi, 0);
    }
}
