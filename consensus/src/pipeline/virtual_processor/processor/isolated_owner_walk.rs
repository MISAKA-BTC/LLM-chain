//! Disposable direct replay for the isolated owner writer. Run the native
//! selected-parent walk. A private host cannot substitute its wallet balance,
//! a cached successful check, a template projection or a synthetic refusal.
use super::*;
use crate::consensus::isolated_owner::NativeView;
use crate::model::stores::isolated_recovery_v2::adapter::Link;
use kaspa_consensus_core::{
    palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1, palw_state_v2::PalwBlockContextV2,
    pq_accounts::native::recovery_fee::transport_v2::Selected,
};

fn unavailable() -> RuleError {
    RuleError::LocalNativeStateContextUnavailable(PalwSourceBootstrapContextFaultV1::HistoryUnavailable)
}
fn fault(e: PalwLocalTransitionFaultV1) -> RuleError {
    match e {
        PalwLocalTransitionFaultV1::Shutdown => unavailable(),
        PalwLocalTransitionFaultV1::Resource(e) => RuleError::LocalNativeCapacityUnavailable(e),
        PalwLocalTransitionFaultV1::Context(e) => RuleError::LocalNativeStateContextUnavailable(e),
    }
}

impl VirtualStateProcessor {
    pub(crate) fn walk_owner_funds(&self, link: &Link<'_>, original: &NativeView<'_>, median: u64) -> BlockProcessResult<()> {
        let header = link.header;
        let daa = header.daa_score;
        let parent = link.selected.parent();
        let state = link.selected.native;
        let coverage = RuleError::LocalNativeCapacityUnavailable;
        let profile = self.native_redemption_params_v33.isolated_gc2_profile_at(daa);
        if original.parent != parent
            || original.accepting != header.hash
            || header.blue_score != original.dag.blue_score
            || !link.body.first().is_some_and(Transaction::is_coinbase)
            || original.order.map(|o| o.profile()) != profile.map(|p| p.id())
            || original.order.is_some_and(|o| o.raw_parents() != header.direct_parents())
        {
            return Err(unavailable());
        }
        // The commitment and ordering readers assume retained native history.
        // A private archive alone cannot supply absent native parent headers.
        let native_parent = self.headers_store.get_header(parent).map_err(|_| unavailable())?;
        if native_parent.hash != parent
            || kaspa_consensus_core::hashing::header::hash(&native_parent) != parent
            || state.last_point().is_none_or(|p| p.block != parent || p.daa_score != native_parent.daa_score)
        {
            return Err(unavailable());
        }
        for block in original.dag.unordered_mergeset().chain(original.order.into_iter().flat_map(|o| o.blocks().iter().copied())) {
            let original = self.headers_store.get_header(block).map_err(|_| unavailable())?;
            if original.hash != block
                || kaspa_consensus_core::hashing::header::hash(&original) != block
                || !self.block_transactions_store.get(block).map_err(|_| unavailable())?.first().is_some_and(Transaction::is_coinbase)
            {
                return Err(unavailable());
            }
        }
        if self.window_manager.calc_past_median_time(original.dag).map_err(|_| unavailable())?.0 != median {
            return Err(unavailable());
        }
        // The parent's root authenticates even a coin spent before the
        // current header's commitment. At a mapping fork both roots matter.
        let inventory = |score| {
            let mut set = MuHash::new_with_scheme(self.utxo_commitment_scheme_at(score));
            for (point, coin) in original.coins {
                set.add_utxo(point, coin);
            }
            set
        };
        let parent_set = inventory(native_parent.daa_score);
        if parent_set.clone().finalize() != native_parent.utxo_commitment {
            return Err(unavailable());
        }
        let multiset = if parent_set.scheme() == self.utxo_commitment_scheme_at(daa) { parent_set } else { inventory(daa) };
        let mut ctx = match original.order {
            None => UtxoProcessingContext::new(original.dag.into(), multiset.clone()),
            Some(order) => UtxoProcessingContext::new_gc2(original.dag.into(), multiset.clone(), order.clone()),
        };
        if ctx.selected_parent() != parent {
            return Err(unavailable());
        }
        let excluded = self.palw_exec_v2_non_daa(original.non_daa, original.dag, daa);
        self.populate_palw_candidate_context_v3(&mut ctx, Some(state), header, &excluded).map_err(fault)?;
        self.check_selected_auth(&mut ctx, daa, Some(header), None, Some(link.body), Some(state))?;
        let point = PalwBlockContextV2 {
            block: header.hash,
            daa_score: daa,
            blue_score: header.blue_score,
            subsidy: self.coinbase_manager.calc_block_subsidy(daa),
        };
        if self.palw_lifecycle_kind_fences.positive_court_reserved_active_at_v2(daa) {
            ctx.positive_accepting_point = Some(point);
        }
        if self.palw_tir_public_conviction_v1.is_some_and(|f| f.is_active(daa)) {
            ctx.palw_tfp1_history_accepting_point_v1 = Some(point);
        }
        if self.palw_lifecycle_kind_fences.batch_court_in_force_at(daa) {
            ctx.palw_batch_accepting_point_v1 = Some(point);
        }
        let mut tokenizer = if self.preflight_tokenizer_candidate_v1(&ctx, state, daa)? {
            let policy = self.palw_lifecycle_kind_fences.tokenizer_registration_v1_at(daa).ok_or_else(unavailable)?;
            Some(
                tokenizer_registration_v1::TokenizerRegistrationFeePrefixV1::begin(
                    self,
                    state,
                    self.palw_state_params_v2.as_ref().ok_or_else(unavailable)?,
                    point,
                    *policy,
                )
                .map_err(fault)?,
            )
        } else {
            None
        };
        if let Some(policy) = self.palw_manifest_ingress_v3.filter(|p| p.active_at(daa)) {
            // Manifest reconciliation needs the original ordered replay driver.
            // Never present a partially priced prefix to the private writer.
            if self.preflight_manifest_candidate_v3(&ctx, state, point, policy)?.is_some() {
                return Err(unavailable());
            }
        }
        let coins = original.coins;
        let bonds = original.bonds;
        self.calculate_utxo_state_with_tokenizer_v1(&mut ctx, coins, bonds, daa, Some(state), tokenizer.as_mut()).map_err(coverage)?;
        let actions = self.take_assignment_actions_v2(&mut ctx, point, coins, Some(state)).map_err(coverage)?;
        if let Some(plan) = tokenizer_registration_v1::with_prefix_scope_v1(tokenizer.as_ref(), || {
            self.preview_candidate_relay_fees_v2(&ctx, state, &point, header, &actions)
        })
        .map_err(fault)?
        {
            drop(actions);
            self.replay_relay_utxo_fees_v2(&mut ctx, coins, bonds, point, state, multiset, plan, tokenizer.as_mut()).map_err(fault)?;
            self.take_assignment_actions_v2(&mut ctx, point, coins, Some(state)).map_err(coverage)?;
        }
        self.verify_expected_utxo_commitments_v3(&mut ctx, header)?;
        self.verify_expected_utxo_rules_from_body_v1(&mut ctx, coins, bonds, header, Some(state), link.body, &excluded)
    }
}
