//! Disposable full template projection. The actual body and signed header run
//! through ordinary admission/Court/maturity; no candidate state may commit.
use super::*;
use kaspa_consensus_core::palw_tb1::carriage_block::{self, Candidate as CarriageCandidate};
use super::template::template_parent_fault_v1;
use kaspa_consensus_core::{
    block::{PalwTemplateProjectionBudgetV1, PalwTemplateProjectionResultV1},
    palw_state_v2::{PalwBlockContextV2, PalwOrderedReplayBudgetV1, PalwOrderedReplayLimitsV1, PalwOrderedReplayRulesV1},
};
use palw_candidate_v3::{
    NativeManifestCandidateInputV3, NativeManifestCandidateModeV3, NativeManifestTemplateInputsV3,
    NativeTemplateStateInputsV1, PalwCandidateResultV3,
};

impl VirtualStateProcessor {
    /// One actual signed attempt. A changed pre-PoW field is returned as work
    /// to rebuild, never as a valid block under its previous signature.
    pub fn project_palw_signed_template_v1(
        &self,
        template: BlockTemplate,
        budget: &mut PalwTemplateProjectionBudgetV1,
    ) -> Result<PalwTemplateProjectionResultV1, RuleError> {
        self.project_template_inner_v1(template, budget, &mut None)
    }

    /// The holder may sign only an immutable fully projected template. A fee
    /// or root rebind needs another projection under the SAME retry budget.
    pub fn project_tb1_carriage_v1(
        &self, mut template: BlockTemplate, budget: &mut PalwTemplateProjectionBudgetV1,
    ) -> Result<(BlockTemplate, CarriageCandidate), RuleError> {
        if template.block.header.pow_algo_id != kaspa_consensus_core::pow_layer0::POW_ALGO_ID_TB1_CONTROL_V1
            || !template.block.header.palw_commitment.is_empty()
        {
            return Err(RuleError::InvalidGc2Header("expected unsigned control template".into()));
        }
        loop {
            let mut prepared = None;
            match self.project_template_inner_v1(template, budget, &mut prepared)? {
                PalwTemplateProjectionResultV1::NeedsSignedWork(next) => {
                    if let Some(candidate) = prepared {
                        if !candidate.matches_unsigned(&next.block.header, &next.block.transactions) {
                            return Err(RuleError::InvalidGc2Header("unstable control projection".into()));
                        }
                        return Ok((next, candidate));
                    }
                    template = next;
                }
                _ => return Err(RuleError::InvalidGc2Header("unsigned control marked ready".into())),
            }
        }
    }

    fn project_template_inner_v1(
        &self, mut template: BlockTemplate, budget: &mut PalwTemplateProjectionBudgetV1,
        prepared_control: &mut Option<CarriageCandidate>,
    ) -> Result<PalwTemplateProjectionResultV1, RuleError> {
        use PalwTemplateProjectionResultV1::{NeedsSignedWork, Ready};
        let daa = template.block.header.daa_score;
        let control = template.block.header.pow_algo_id == kaspa_consensus_core::pow_layer0::POW_ALGO_ID_TB1_CONTROL_V1;
        if control && (self.native_redemption_params_v33.palw_tb1_carriage.is_none()
            || self.native_redemption_params_v33.isolated_gc2_profile_at(daa).is_none()) {
            return Err(RuleError::InvalidGc2Header("TB1 control requires its Genesis and GC2 profile".into()));
        }
        if self.native_redemption_params_v33.isolated_gc2_profile_at(daa).is_none()
            && self.native_redemption_params_v33.isolated_maturity_rules_at(daa).is_none()
        {
            return Ok(Ready(template));
        }
        budget.begin_v1(template.selected_parent_hash, daa, template.block.header.blue_score)
            .map_err(RuleError::LocalNativeCapacityUnavailable)?;
        let unavailable = |why: &str| RuleError::LocalNativeCapacityUnavailable(
            kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<Self>(
                "producer full template projection", why,
            ),
        );
        let local = PalwLocalTransitionFaultV1::into_rule_error_v1;
        if kaspa_consensus_core::pow_layer0::is_palw_attempt_algo_id(template.block.header.pow_algo_id)
            && template.block.header.palw_commitment.is_empty()
        {
            return Ok(NeedsSignedWork(template));
        }
        let pruning = self.template_parent_pruning_guard_v1();
        let warm = self.virtual_stores.read().state.get().map_err(|why| unavailable(&why.to_string()))?;
        let gc2 = self.native_redemption_params_v33.isolated_gc2_profile_at(daa);
        // This owner checks the captured virtual sidecar, ledger tip, actual
        // parent PALW point and stored accumulator. The header is not authority.
        let gc2_parent = gc2.map(|_| self.gc2_template_security_parent(&warm))
            .transpose().map_err(RuleError::LocalNativeCapacityUnavailable)?;
        let prepared = if gc2.is_none() {
            Some(self.prepare_template_parent_v1(&warm).map_err(template_parent_fault_v1)?)
        } else { None };
        let gc2_state = gc2_parent.map(|parent| self.palw_template_parent_checked_v1(parent))
            .transpose().map_err(template_parent_fault_v1)?;
        let (parent_hash, parent) = if let (Some(hash), Some(state)) = (gc2_parent.as_ref(), gc2_state.as_ref()) {
            if state.last_point().is_none_or(|point| point.block != *hash) {
                return Err(unavailable("GC2 sidecar and PALW ledger point differ"));
            }
            (hash, state)
        } else {
            let prepared = prepared.as_ref().ok_or_else(|| unavailable("authenticated template parent absent"))?;
            self.check_prepared_template_parent_v1(prepared).map_err(template_parent_fault_v1)?;
            let (hash, state) = prepared.state.as_ref().ok_or_else(|| unavailable("authenticated PALW parent absent"))?;
            (hash, state)
        };
        if control {
            carriage_block::projected_control(&self.native_redemption_params_v33, parent,
                &template.block.header, &template.block.transactions).map_err(|e| RuleError::InvalidGc2Header(e.to_string()))?;
            if !template.block.header.palw_commitment.is_empty() {
                carriage_block::decode(&template.block.header.palw_commitment)
                    .map_err(|e| RuleError::InvalidGc2Header(e.to_string()))?;
            }
        }
        let virtual_read = self.virtual_stores.read();
        let observed = virtual_read.state.get().map_err(|why| unavailable(&why.to_string()))?;
        if !Arc::ptr_eq(&warm, &observed) || *parent_hash != template.selected_parent_hash {
            return Err(unavailable("virtual generation or execution parent changed; rebuild the template"));
        }
        drop(pruning);
        let params = self.palw_state_params_v2.as_ref().ok_or_else(|| unavailable("PALW parameters absent"))?;
        let bond_view = self.initial_active_bond_view();
        let mut attached = false;
        if let Some(profile) = gc2
            && let Some(coinbase) = template.block.transactions.first()
            && let Some(payload) = self.pick_annex_payload(
                profile, &template.block.header, &coinbase.payload, parent, &virtual_read, &warm, &bond_view,
            )
        {
            template.reserve_current_coinbase_change_v2().map_err(RuleError::LocalNativeCapacityUnavailable)?;
            let tx = &mut template.block.transactions[0];
            tx.payload = payload;
            tx.finalize();
            template.block.header.hash_merkle_root = calc_hash_merkle_root(template.block.transactions.iter());
            template.block.header.finalize();
            attached = true;
        }
        // The existing admitted template copy/export keeps the coinbase's
        // allocation owner with the immutable candidate for this entire pass.
        let candidate = template.try_clone_v2().and_then(BlockTemplate::into_immutable_v3)
            .map_err(RuleError::LocalNativeCapacityUnavailable)?;
        let header = candidate.header.clone();
        let (gc2_order, gc2_resolved) = if let Some(profile) = gc2 {
            kaspa_consensus_core::palw_gc2::header::PinnedGc2Header::read(profile, &header, header.hash)
                .map_err(|why| unavailable(&format!("GC2 candidate identity: {why:?}")))?;
            let raw = self.gc2_effective_order(profile, *parent_hash, header.direct_parents())
                .map_err(RuleError::LocalNativeCapacityUnavailable)?;
            let coinbase = candidate.transactions.first().ok_or_else(|| unavailable("GC2 coinbase absent"))?;
            let (order, resolved) = self.annex_plan(profile, &header, &coinbase.payload, raw,
                Some((parent, &virtual_read, &warm.utxo_diff.clone().to_reversed(), &bond_view)))
                .map_err(|e| unavailable(&e.to_string()))?;
            (Some(order), resolved)
        } else { (None, None) };
        let inputs = match gc2_order.as_ref() {
            Some(order) => NativeManifestTemplateInputsV3::from_gc2_virtual_v1(&warm, &header, &candidate.evm_payload, order),
            None => NativeManifestTemplateInputsV3::from_virtual_v3(&warm, &header, &candidate.evm_payload),
        }.map_err(local)?;
        let parent_multiset = self.utxo_multisets_store.get(*parent_hash).map_err(|why| unavailable(&why.to_string()))?;
        let reverse_virtual = warm.utxo_diff.as_reversed();
        let parent_multiset = self.multiset_for_utxo_view_v2(parent_multiset, &virtual_read.utxo_set, &reverse_virtual, daa)
            .map_err(RuleError::LocalNativeCapacityUnavailable)?;
        let selected_parent_utxo_view = (&virtual_read.utxo_set).compose(&reverse_virtual);
        let mut ghostdag = self.ghostdag_manager.ghostdag(header.direct_parents());
        let exec_resolved = if gc2.is_some() { gc2_resolved } else if self.palw_exec_v2_active_at(daa) {
            use kaspa_consensus_core::palw_exec_v2_anchor::{palw_exec_v2_anchor_split, palw_exec_v2_anchor_verify};
            let coinbase = candidate.transactions.first().ok_or_else(|| unavailable("coinbase absent"))?;
            match palw_exec_v2_anchor_split(&coinbase.payload).map_err(|why| unavailable(&why.to_string()))?.1 {
                Some(anchor) => {
                    let closure = self.palw_exec_v2_closure(parent, *parent_hash, daa, &anchor.heads)
                        .map_err(|why| unavailable(&why.to_string()))?;
                    palw_exec_v2_anchor_verify(&anchor, &closure).map_err(|why| unavailable(&why.to_string()))?;
                    kaspa_consensus_core::blockhash::BlockHashes::make_mut(&mut ghostdag.mergeset_reds)
                        .extend(closure.members.iter().map(|member| member.hash));
                    Some(PalwExecV2ResolvedV1 { closure, anchor })
                }
                None => None,
            }
        } else { None };
        if ghostdag.selected_parent != warm.ghostdag_data.selected_parent
            || (gc2.is_none() && ghostdag.selected_parent != *parent_hash)
            || ghostdag.mergeset_blues.as_ref() != warm.ghostdag_data.mergeset_blues.as_ref()
            || ghostdag.mergeset_reds.as_ref() != warm.ghostdag_data.mergeset_reds.as_ref()
        {
            return Err(unavailable("literal EXEC anchor differs from the captured virtual mergeset"));
        }
        let point = PalwBlockContextV2 {
            block: header.hash, daa_score: daa, blue_score: header.blue_score,
            subsidy: self.coinbase_manager.calc_block_subsidy(daa),
        };
        let mut ctx = match gc2_order {
            Some(order) => UtxoProcessingContext::new_gc2((&ghostdag).into(), parent_multiset.clone(), order),
            None => UtxoProcessingContext::new((&ghostdag).into(), parent_multiset.clone()),
        };
        let policy = self.palw_manifest_ingress_v3.filter(|policy| policy.active_at(daa));
        if let Some(policy) = policy {
            ctx.palw_manifest_requests_v3 = self.preflight_manifest_candidate_v3(&ctx, parent, point, policy)?;
        }
        self.populate_palw_template_context_v1(&mut ctx, Some(parent), &header, &warm.mergeset_non_daa).map_err(local)?;
        self.check_selected_auth(&mut ctx, daa, Some(&header), Some(&candidate.evm_payload),
            Some(&candidate.transactions), Some(parent))?;
        if gc2.is_some() && exec_resolved.as_ref().is_some_and(|r| !Self::annex_permitted(&ctx, r)) {
            return Err(unavailable("ungranted EXEC in GC2 template"));
        }
        ctx.positive_accepting_point = Some(point);
        if self.palw_tir_public_conviction_v1.is_some_and(|f| f.is_active(daa)) {
            ctx.palw_tfp1_history_accepting_point_v1 = Some(point);
        }
        if self.palw_lifecycle_kind_fences.batch_court_in_force_at(daa) {
            ctx.palw_batch_accepting_point_v1 = Some(point);
        }
        let mut tokenizer = if self.preflight_tokenizer_candidate_v1(&ctx, parent, daa)? {
            Some(tokenizer_registration_v1::TokenizerRegistrationFeePrefixV1::begin(
                self, parent, params, point,
                *self.palw_lifecycle_kind_fences.tokenizer_registration_v1_at(daa)
                    .ok_or_else(|| unavailable("tokenizer scanner without policy"))?,
            ).map_err(local)?)
        } else { None };
        let initial_utxo = match policy {
            Some(policy) => usize::try_from(policy.replay_passes).map_err(|_| unavailable("UTXO retry bound overflow"))?,
            None => 4,
        };
        let mut utxo_budget = manifest_requests_v3::NativeManifestReplayBudgetV3::new_v3(budget.utxo_allowance_v1(initial_utxo));
        utxo_budget.charge_v3().map_err(RuleError::LocalNativeCapacityUnavailable)?;
        self.calculate_utxo_state_with_tokenizer_v1(
            &mut ctx, &selected_parent_utxo_view, &bond_view, daa, Some(parent), tokenizer.as_mut(),
        ).map_err(RuleError::LocalNativeCapacityUnavailable)?;
        let mut actions = self.take_assignment_actions_v2(&mut ctx, point, &selected_parent_utxo_view, Some(parent))
            .map_err(RuleError::LocalNativeCapacityUnavailable)?;
        let mut replay = if ctx.palw_manifest_requests_v3.is_some() {
            let policy = policy.ok_or_else(|| unavailable("Manifest collection without policy"))?;
            Some(PalwOrderedReplayBudgetV1::new_v1(
                parent, params, point,
                PalwOrderedReplayRulesV1 {
                    unavailable_abstains: self.palw_unavailable_abstains_at(daa),
                    capability_bound: self.palw_capability_bound_at(daa),
                    uncertified_weightless: self.palw_uncertified_weightless_at(daa),
                    da_court: self.palw_da_court_at(daa),
                },
                budget.replay_allowance_v1(PalwOrderedReplayLimitsV1 {
                    passes: policy.replay_passes, candidate_visits: policy.replay_visits,
                }),
            ).map_err(|why| unavailable(&why.to_string()))?)
        } else { None };
        if let (Some(policy), Some(replay)) = (policy, replay.as_mut()) {
            let mut quote = |cost, retained, archive| policy.charge_v3(cost, retained, archive);
            let result = self.converge_manifest_candidate_v3(
                header.hash, &header, &mut ctx, &selected_parent_utxo_view, &bond_view,
                parent, &parent_multiset, actions, tokenizer.as_mut(), exec_resolved.as_ref(), None,
                &mut utxo_budget,
                NativeManifestCandidateInputV3 {
                    mode: NativeManifestCandidateModeV3::ProjectTemplateFees,
                    template: Some(inputs), projected_evm_actions: None,
                    maximum_archive_heap: policy.maximum_archive_heap,
                    maximum_archive_work: policy.maximum_archive_work,
                    replay_budget: replay, quote: &mut quote,
                },
            );
            budget.retain_replay_v1(replay.remaining_v1()).map_err(RuleError::LocalNativeCapacityUnavailable)?;
            budget.retain_utxo_v1(utxo_budget.remaining_v3()).map_err(RuleError::LocalNativeCapacityUnavailable)?;
            actions = match result.map_err(local)? {
                PalwCandidateResultV3::TemplateReady { actions } => actions,
                PalwCandidateResultV3::Refused { stage, why } => return Err(unavailable(&format!("{stage}: {why}"))),
                _ => return Err(unavailable("fee convergence returned a full or commit-ready state")),
            };
        } else {
            budget.retain_utxo_v1(utxo_budget.remaining_v3()).map_err(RuleError::LocalNativeCapacityUnavailable)?;
        }
        let (evm_actions, evm_roots) = self.project_template_evm_state_v1(
            &header, &mut ctx, &selected_parent_utxo_view, parent, &candidate.evm_payload,
        ).map_err(|why| match why {
            evm::EvmChainContextFaultV2::Local(why) => local(why),
            evm::EvmChainContextFaultV2::Invalid(why) => RuleError::EvmTemplateExecutionFailed(why),
        })?;

        // Native fee convergence may change the literal coinbase. It must be
        // rebound before it can be the actual body of the full Court fold.
        self.render_projected_coinbase_v1(&mut template, &header, &mut ctx, &bond_view, parent, &warm.mergeset_non_daa)?;
        let body_changed = template.block.header.hash_merkle_root != header.hash_merkle_root;
        if body_changed || attached {
            if control && !header.palw_commitment.is_empty() {
                return Err(RuleError::InvalidGc2Header("signed control body changed".into()));
            }
            template.block.header.accepted_id_merkle_root =
                self.calc_accepted_id_merkle_root(ctx.accepted_tx_ids.iter().copied(), *parent_hash);
            template.block.header.utxo_commitment = ctx.multiset_hash.clone().finalize();
            if let Some((payload, root)) = evm_roots {
                template.block.header.evm_payload_hash = payload;
                template.block.header.evm_commitment_root = root;
            }
            if gc2.is_some() && exec_resolved.is_some() {
                self.finalize_projected_header_v1(&mut template.block.header, &ctx, parent)?;
                return Ok(NeedsSignedWork(template));
            }
            // This is only a fee/body rebind request. Its old GC2 order
            // declaration is not sealed as an executed full fold. The next
            // actual signature and Court/maturity pass must recompute it.
            template.block.header.try_finalize().map_err(|why| RuleError::BadPalwCommitmentShape(why.to_string()))?;
            return Ok(NeedsSignedWork(template));
        }

        // Own transactions are checked before system maturity creates any
        // output; a guessed same-block system outpoint cannot fund a carrier.
        if ctx.palw_manifest_requests_v3.is_none() {
            self.verify_expected_utxo_rules_from_body_v1(
                &mut ctx, &selected_parent_utxo_view, &bond_view, &header, Some(parent),
                &candidate.transactions, &warm.mergeset_non_daa,
            )?;
        }
        let template_input = NativeTemplateStateInputsV1 {
            candidate: &candidate, non_daa: &warm.mergeset_non_daa, evm_actions: Some(evm_actions),
        };
        let result = if let (Some(policy), Some(replay)) = (policy, replay.as_mut()) {
            let mut quote = |cost, retained, archive| policy.charge_v3(cost, retained, archive);
            let result = self.prepare_palw_candidate_v3(
                header.hash, &header, &mut ctx, &selected_parent_utxo_view, &bond_view, parent,
                actions, tokenizer.as_ref(), exec_resolved.as_ref(),
                Some(NativeManifestCandidateInputV3 {
                    mode: NativeManifestCandidateModeV3::Strict, template: None, projected_evm_actions: None,
                    maximum_archive_heap: policy.maximum_archive_heap, maximum_archive_work: policy.maximum_archive_work,
                    replay_budget: replay, quote: &mut quote,
                }),
                Some(template_input),
            );
            budget.retain_replay_v1(replay.remaining_v1()).map_err(RuleError::LocalNativeCapacityUnavailable)?;
            result
        } else {
            self.prepare_palw_candidate_v3(
                header.hash, &header, &mut ctx, &selected_parent_utxo_view, &bond_view, parent,
                actions, tokenizer.as_ref(), exec_resolved.as_ref(), None, Some(template_input),
            )
        };
        match result.map_err(local)? {
            PalwCandidateResultV3::TemplateProjected => (),
            PalwCandidateResultV3::Refused { stage, why } => return Err(unavailable(&format!("{stage}: {why}"))),
            _ => return Err(unavailable("producer projection returned a commit-ready or incomplete state")),
        }
        template.block.header.accepted_id_merkle_root =
            self.calc_accepted_id_merkle_root(ctx.accepted_tx_ids.iter().copied(), *parent_hash);
        template.block.header.utxo_commitment = ctx.multiset_hash.clone().finalize();
        if let Some((payload, root)) = evm_roots {
            template.block.header.evm_payload_hash = payload;
            template.block.header.evm_commitment_root = root;
        }
        self.finalize_projected_header_v1(&mut template.block.header, &ctx, parent)?;
        if template.block.header.hash != header.hash {
            if control && !header.palw_commitment.is_empty() {
                return Err(RuleError::InvalidGc2Header("signed control fold changed".into()));
            }
            return Ok(NeedsSignedWork(template));
        }
        self.verify_expected_utxo_commitments_v3(&mut ctx, &header)?;
        if control {
            let history = super::super::private_tb1_close::CloseHistory(self, Some(parent));
            let params = &self.native_redemption_params_v33;
            let invalid = |e: std::io::Error| match e.kind() {
                std::io::ErrorKind::InvalidData => RuleError::InvalidGc2Header(e.to_string()),
                _ => unavailable(&e.to_string()),
            };
            let proposal = carriage_block::prepare(params, parent, &history, &header,
                &candidate.transactions, |p| selected_parent_utxo_view.get(p)).map_err(invalid)?;
            if header.palw_commitment.is_empty() {
                *prepared_control = Some(proposal);
            } else {
                proposal.verify_fold(params, proposal.authority(), &header,
                    &kaspa_consensus_core::palw_gc2::header::SecurityParentFold {
                        order: ctx.gc2_order().ok_or_else(|| unavailable("control order absent"))?,
                        parent_palw_commitment: self.palw_committed_root_v1(parent),
                        utxo_commitment: ctx.multiset_hash.clone().finalize(),
                        acceptance: &ctx.mergeset_acceptance_data,
                    }).map_err(invalid)?;
            }
        }
        drop(virtual_read);
        if let Some(prepared) = prepared.as_ref() {
            self.check_prepared_template_parent_v1(prepared).map_err(template_parent_fault_v1)?;
        } else if self.gc2_template_security_parent(&warm).map_err(RuleError::LocalNativeCapacityUnavailable)? != *parent_hash {
            return Err(unavailable("GC2 virtual ledger point changed during projection"));
        }
        if prepared_control.is_some() {
            return Ok(NeedsSignedWork(template));
        }
        Ok(Ready(template))
    }

    fn finalize_projected_header_v1(
        &self, header: &mut Header, ctx: &UtxoProcessingContext<'_>,
        parent: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
    ) -> Result<(), RuleError> {
        if let Some(profile) = self.native_redemption_params_v33.isolated_gc2_profile_at(header.daa_score) {
            use kaspa_consensus_core::palw_gc2::header::{SecurityParentFold, finalize_template};
            let missing = |why: &str| RuleError::LocalNativeCapacityUnavailable(
                kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<Self>("GC2 producer projection", why),
            );
            let order = ctx.gc2_order().ok_or_else(|| missing("actual SecurityParent execution order is absent"))?;
            let root = kaspa_consensus_core::palw_fork_choice_rule_e_leaf_v3::PalwCommittedOpeningV2::of(
                parent, &self.native_redemption_params_v33,
            ).ok_or_else(|| missing("authenticated parent commitment is absent"))?.committed_root();
            finalize_template(profile, header, &SecurityParentFold {
                order, parent_palw_commitment: root, utxo_commitment: ctx.multiset_hash.clone().finalize(),
                acceptance: &ctx.mergeset_acceptance_data,
            }).map_err(|why| missing(&format!("actual fold cannot finalize this header: {why:?}")))?;
        } else {
            header.try_finalize().map_err(|why| RuleError::BadPalwCommitmentShape(why.to_string()))?;
        }
        Ok(())
    }

    fn render_projected_coinbase_v1(
        &self, template: &mut BlockTemplate, header: &Header, ctx: &mut UtxoProcessingContext<'_>,
        bond_view: &ActiveBondView, parent: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2, non_daa: &BlockHashSet,
    ) -> Result<(), RuleError> {
        let reward = self.coinbase_inputs_for_candidate_v3(ctx, bond_view, header, &template.block.transactions, non_daa, Some(parent))?;
        ctx.palw_v2_escrow_withheld = self.moe3_award_withheld_checked_v1(
            parent, ctx.selected_parent(), header.daa_score, &template.block.transactions, ctx.palw_v2_escrow_withheld,
        ).map_err(Self::minimal_reward_error_v1)?;
        let old_coinbase = template.block.transactions.first().ok_or_else(|| RuleError::BadPalwCommitmentShape("coinbase absent".into()))?;
        let _decode_lease = self.coinbase_manager.reserve_coinbase_payload_decode_v2(&old_coinbase.payload)
            .map_err(|why| RuleError::BadPalwCommitmentShape(format!("coinbase decode: {why:?}")))?;
        let miner = self.coinbase_manager.deserialize_coinbase_payload(&old_coinbase.payload)
            .map_err(RuleError::BadCoinbasePayload)?.miner_data;
        let fee_view = ctx.annex_fee_view();
        let fee_view = fee_view.as_ref().unwrap_or(&ctx.ghostdag_data);
        let coinbase = self.coinbase_manager.expected_coinbase_transaction_with_minimal_sources_v1(
            header.daa_score, reward.own_subsidy, miner,
            fee_view, &ctx.mergeset_rewards, non_daa,
            reward.validator_reward_outputs.iter().chain(ctx.palw_v2_payout_outputs.iter()),
            reward.carve.as_ref(), reward.inclusion, ctx.palw_v2_escrow_withheld, &ctx.palw_v2_unentitled_blues, true,
            &ctx.palw_v2_merged_escrow_withheld, &self.palw_round_blocks_of(fee_view), &ctx.palw_v2_receipt_v4_payouts,
            &reward.minimal_sources,
        ).map_err(|why| match why {
            kaspa_consensus_core::errors::coinbase::CoinbaseError::LocalNativeCapacityUnavailable(why) =>
                RuleError::LocalNativeCapacityUnavailable(why),
            why => RuleError::BadCoinbasePayload(why),
        })?;
        template.block.transactions[0] = coinbase.tx;
        template.coinbase_has_red_reward = coinbase.has_red_reward;
        template.coinbase_miner_script_output_indices = coinbase.miner_script_output_indices;
        template.set_coinbase_allocation_v2(coinbase.allocation_v2);
        template.block.header.hash_merkle_root = calc_hash_merkle_root(template.block.transactions.iter());
        Ok(())
    }

    pub(super) fn finalize_maturity_signed_template_v1(
        &self, mut template: BlockTemplate, sign: &mut dyn FnMut(&mut Header),
    ) -> Result<BlockTemplate, RuleError> {
        let mut budget = PalwTemplateProjectionBudgetV1::default();
        loop {
            sign(&mut template.block.header);
            template.block.header.finalize();
            match self.project_palw_signed_template_v1(template, &mut budget)? {
                PalwTemplateProjectionResultV1::Ready(ready) => return Ok(ready),
                PalwTemplateProjectionResultV1::NeedsSignedWork(next) => template = next,
            }
        }
    }
}
