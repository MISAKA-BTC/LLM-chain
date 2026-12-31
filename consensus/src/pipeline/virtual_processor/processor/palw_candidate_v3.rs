//! Rebuildable PALW preparation for one actual UTXO acceptance candidate.
//! The chain owner alone disqualifies or commits a block. This result owns
//! its next state, delta leases, retained materials and deferred court events;
//! dropping it publishes none of those outputs. Selection and canonical fold
//! still execute the same checks and in the same order as the original walk.

use super::*;
use kaspa_consensus_core::palw_court_observation_v1::WorkClassRefusalV1;
use kaspa_consensus_core::{subnets::SUBNETWORK_ID_PALW_LIFECYCLE, tx::PopulatedTransaction};

/// Check the pinned prefix on each branch's first crossing, before deriving
/// any EXEC reservation. Unavailable local history is not a block refusal.
fn first_exec_history_matches<E>(
    activation: u64,
    through: u64,
    anchor: BlockHash,
    parent: BlockHash,
    child_daa: u64,
    daa: impl Fn(BlockHash) -> Result<u64, E>,
    ancestor: impl FnOnce(BlockHash, BlockHash) -> Result<bool, E>,
) -> Result<bool, E> {
    if child_daa < activation {
        return Ok(true);
    }
    let parent_daa = daa(parent)?;
    if parent_daa >= activation {
        return Ok(true);
    }
    if anchor == parent {
        return Ok(through == parent_daa);
    }
    Ok(through <= parent_daa && daa(anchor)? == through && ancestor(anchor, parent)?)
}

#[test]
fn first_exec_history_checks_the_exact_crossing_parent_on_every_branch() {
    let h = BlockHash::from_u64_word;
    let check = |parent, child_daa, through, anchor| {
        first_exec_history_matches(
            100,
            through,
            h(anchor),
            h(parent),
            child_daa,
            |block| match block {
                b if b == h(1) || b == h(2) => Ok(97),
                b if b == h(3) => Ok(99),
                b if b == h(4) => Ok(100),
                _ => Err("missing header"),
            },
            |block, at| {
                if block == at {
                    panic!("the selected parent is its own ancestor");
                }
                Ok(block == h(1) && at == h(3))
            },
        )
    };
    assert_eq!(check(3, 100, 99, 3), Ok(true));
    assert_eq!(check(3, 102, 97, 1), Ok(true));
    assert_eq!(check(3, 100, 98, 1), Ok(false));
    assert_eq!(check(3, 100, 97, 2), Ok(false));
    assert_eq!(check(3, 100, 97, 5), Err("missing header"));
    assert_eq!(check(5, 99, 97, 5), Ok(true));
    assert_eq!(check(4, 101, 97, 5), Ok(true));
}

// Read the same semantic partition as the fold, including rounds rejected by policy.
fn merged_work_color(view: &kaspa_consensus_core::palw_mergeset_v1::ClassifiedMergesetV1, member: &BlockHash) -> &'static str {
    if view.genuine_reds().contains(member) {
        "genuine-red"
    } else if view.blues().contains(member) {
        "blue"
    } else if view.rounds().contains(member) {
        "round"
    } else {
        "unknown"
    }
}

// Even a strict fold can be a disposable producer template. None of these
// observations establishes that the target was committed or selected.
struct WorkRefusalLog<'a> {
    producer: bool,
    projecting: bool,
    parent: BlockHash,
    point: &'a kaspa_consensus_core::palw_state_v2::PalwBlockContextV2,
    view: &'a kaspa_consensus_core::palw_mergeset_v1::ClassifiedMergesetV1,
}

impl WorkRefusalLog<'_> {
    fn visit(
        &self,
        prepare: &[(BlockHash, String)],
        fold: &[(BlockHash, String)],
        refusals: &[WorkClassRefusalV1],
        mut emit: impl FnMut(std::fmt::Arguments<'_>),
    ) {
        let scope = match (self.producer, self.projecting) {
            (true, true) => "template-projection",
            (true, false) => "template",
            (false, true) => "projection",
            (false, false) => "candidate",
        };
        let (target, parent, daa) = (self.point.block, self.parent, self.point.daa_score);
        // Captured in fold order. Consume each observation at most once.
        let mut classes = refusals.iter().peekable();
        for (stage, skips) in [("prepare", prepare), ("fold", fold)] {
            for (source, why) in skips {
                // The fold also reports nonfatal own attempts and riders under ctx.block.
                let (kind, origin, color) = if *source == target {
                    ("own", "own-block", "self")
                } else {
                    ("merged", "merge", merged_work_color(self.view, source))
                };
                // Only the actual class gate can disambiguate FrozenClass.
                // A preparation failure has no corresponding fold observation.
                let legacy_class = why.strip_prefix("class ").and_then(|s| s.strip_suffix(" is frozen"));
                if stage == "fold"
                    && let Some(class) = legacy_class
                    && let Some(row) = classes.next_if(|r| r.source == *source && r.class.to_string() == class)
                {
                    let (authorization, basis) = if row.status == "frozen" {
                        ("not-evaluated", "explicit-freeze")
                    } else {
                        ("denied", "model_mining_authorized_at_cut")
                    };
                    emit(format_args!(
                        "PALW: {kind} work refused scope={scope} origin={origin} stage={stage} source={source} color={color} \
                         target={target} parent={parent} daa={daa} reason={basis} class={} class_status={} common_admission={} protocol_cut={:?} \
                         mining_authorization={authorization} consensus_error=FrozenClass",
                        row.class, row.status, row.common_admission, row.protocol_cut
                    ));
                    continue;
                }
                // An uncaptured FrozenClass is ambiguous. Never infer explicit
                // freezing when the bounded observation buffer has filled.
                let reason = if legacy_class.is_some() { "unknown consensus_error=FrozenClass" } else { why.as_str() };
                emit(format_args!(
                    "PALW: {kind} work refused scope={scope} origin={origin} stage={stage} source={source} color={color} \
                     target={target} parent={parent} daa={daa} reason={reason} class=unknown mining_authorization=unknown"
                ));
            }
        }
    }
}

#[test]
fn merge_diagnostics_never_default_to_blue() {
    let h = BlockHash::from_u64_word;
    let view = kaspa_consensus_core::palw_mergeset_v1::classify_palw_mergeset_v1([h(1)], [h(2), h(3)], |hash| hash == h(3));
    assert_eq!(merged_work_color(&view, &h(1)), "blue");
    assert_eq!(merged_work_color(&view, &h(2)), "genuine-red");
    assert_eq!(merged_work_color(&view, &h(3)), "round");
    assert_eq!(merged_work_color(&view, &h(4)), "unknown");
}

#[test]
fn work_class_diagnostics_bind_only_the_actual_fold_at_this_parent() {
    use kaspa_consensus_core::{palw_mergeset_v1::classify_palw_mergeset_v1, palw_state_v2::PalwBlockContextV2};

    let h = BlockHash::from_u64_word;
    let source = h(1);
    let class = h(2);
    let view = classify_palw_mergeset_v1([source], [], |_| false);
    for (status, id, expected, basis) in [
        ("active", 4, "mining_authorization=denied", "model_mining_authorized_at_cut"),
        ("frozen", 6, "mining_authorization=not-evaluated", "explicit-freeze"),
    ] {
        let point = PalwBlockContextV2 { block: h(id), daa_score: 30_757, blue_score: 1, subsidy: 0 };
        let row = WorkClassRefusalV1 { source, class, status, common_admission: true, protocol_cut: Some(24_618) };
        let mut lines = Vec::new();
        let skips = [
            (source, "other refusal".to_string()),
            (source, format!("class {} is frozen", h(3))),
            (source, format!("class {class} is frozen")),
        ];
        WorkRefusalLog { producer: false, projecting: false, parent: h(id - 1), point: &point, view: &view }.visit(
            &skips[2..],
            &skips,
            &[row],
            |line| lines.push(line.to_string()),
        );
        assert_eq!(lines.len(), 4);
        assert!(lines[0].contains("reason=unknown consensus_error=FrozenClass class=unknown mining_authorization=unknown"));
        assert!(lines[1].contains("reason=other refusal class=unknown mining_authorization=unknown"));
        assert!(lines[2].contains("reason=unknown consensus_error=FrozenClass class=unknown mining_authorization=unknown"));
        assert!(lines[3].contains(&format!("daa=30757 reason={basis}")));
        assert!(lines[3].contains(&format!("source={source} color=blue target={} parent={} daa=30757", h(id), h(id - 1))));
        assert!(lines[3].contains(&format!("class={class} class_status={status} common_admission=true protocol_cut=Some(24618)")));
        assert!(lines[3].contains(expected));
        assert!(lines[3].ends_with("consensus_error=FrozenClass"));
    }
}

#[test]
fn work_refusals_distinguish_template_projection_and_candidate_at_their_own_parent() {
    use kaspa_consensus_core::{palw_mergeset_v1::classify_palw_mergeset_v1, palw_state_v2::PalwBlockContextV2};

    let h = BlockHash::from_u64_word;
    let source = h(1);
    let unknown = h(2);
    let prepare = [(unknown, "missing".to_string())];
    let mut rows = Vec::new();
    // The same carrier at one DAA can be evaluated under distinct parents.
    for (producer, projecting, id) in [(true, false, 10), (false, true, 20), (false, false, 30)] {
        let point = PalwBlockContextV2 { block: h(id), daa_score: 30_547, blue_score: 1, subsidy: 0 };
        let view = if producer {
            classify_palw_mergeset_v1([source], [], |_| false)
        } else {
            classify_palw_mergeset_v1([], [source], |_| false)
        };
        let fold = [(source, "is frozen".to_string()), (point.block, "exposure".to_string())];
        WorkRefusalLog { producer, projecting, parent: h(id - 1), point: &point, view: &view }
            .visit(&prepare, &fold, &[], |line| rows.push(line.to_string()));
    }
    // Template projection can stop after preparation, before any fold.
    let point = PalwBlockContextV2 { block: h(40), daa_score: 30_547, blue_score: 1, subsidy: 0 };
    let view = classify_palw_mergeset_v1([], [source], |_| false);
    let mut projection = Vec::new();
    WorkRefusalLog { producer: true, projecting: true, parent: h(39), point: &point, view: &view }
        .visit(&prepare, &[], &[], |line| projection.push(line.to_string()));
    assert_eq!(projection.len(), 1);
    assert!(projection[0].contains("scope=template-projection origin=merge stage=prepare"));
    assert_eq!(rows.len(), 9);
    for (chunk, (scope, id, color)) in
        rows.chunks_exact(3).zip([("template", 10, "blue"), ("projection", 20, "genuine-red"), ("candidate", 30, "genuine-red")])
    {
        let target = h(id);
        let at = format!("target={target} parent={} daa=30547", h(id - 1));
        assert_eq!(
            chunk[0],
            format!(
                "PALW: merged work refused scope={scope} origin=merge stage=prepare source={unknown} color=unknown {at} reason=missing class=unknown mining_authorization=unknown"
            )
        );
        assert_eq!(
            chunk[1],
            format!(
                "PALW: merged work refused scope={scope} origin=merge stage=fold source={source} color={color} {at} reason=is frozen class=unknown mining_authorization=unknown"
            )
        );
        assert_eq!(
            chunk[2],
            format!(
                "PALW: own work refused scope={scope} origin=own-block stage=fold source={target} color=self {at} reason=exposure class=unknown mining_authorization=unknown"
            )
        );
    }
}

pub(super) struct PreparedPalwCandidateV3 {
    pub next: kaspa_consensus_core::palw_native_resource_v1::NativeChainStateV1,
    pub staged: PalwUtxoCommitV2,
    pub observation: Option<kaspa_consensus_core::palw_court_observation_v1::CommittedCourtObservationV1>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum NativeManifestCandidateModeV3 {
    ProjectFees,
    ProjectTemplateFees,
    Strict,
}

/// Immutable inputs that a signed, unsubmitted template cannot read from
/// stores under its new hash. Only construction from a matching virtual
/// generation is exposed; the final block's acceptance still resolves its
/// own GHOSTDAG/window/payload independently.
#[derive(Clone, Copy)]
pub(super) struct NativeManifestTemplateInputsV3<'a> {
    parent: BlockHash,
    pub(super) non_daa: &'a kaspa_consensus_core::BlockHashSet,
    pub(super) evm_payload: &'a kaspa_consensus_core::evm::EvmExecutionPayload,
}
impl<'a> NativeManifestTemplateInputsV3<'a> {
    pub(super) fn from_virtual_v3(
        virtual_state: &'a VirtualState,
        header: &Header,
        evm_payload: &'a kaspa_consensus_core::evm::EvmExecutionPayload,
    ) -> Result<Self, PalwLocalTransitionFaultV1> {
        if header.hash == BlockHash::default()
            || header.hash == kaspa_consensus_core::blockhash::ORIGIN
            || header.direct_parents() != virtual_state.parents.as_slice()
            || header.daa_score != virtual_state.daa_score
            || header.blue_score != virtual_state.ghostdag_data.blue_score
            || header.blue_work != virtual_state.ghostdag_data.blue_work
            || header.bits != virtual_state.bits
        {
            return Err(kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<Self>(
                "Manifest template projection",
                "signed header differs from its captured virtual generation",
            )
            .into());
        }
        Ok(Self { parent: virtual_state.ghostdag_data.selected_parent, non_daa: &virtual_state.mergeset_non_daa, evm_payload })
    }

    pub(super) fn from_gc2_virtual_v1(
        virtual_state: &'a VirtualState,
        header: &Header,
        evm_payload: &'a kaspa_consensus_core::evm::EvmExecutionPayload,
        order: &kaspa_consensus_core::palw_gc2::order::EffectiveAcceptanceOrder,
    ) -> Result<Self, PalwLocalTransitionFaultV1> {
        let mut inputs = Self::from_virtual_v3(virtual_state, header, evm_payload)?;
        if header.version != kaspa_consensus_core::header::GC2_HEADER_VERSION
            || header.gc2_extension.contract_id != order.profile()
            || header.gc2_extension.security_parent != order.security_parent()
            || header.direct_parents() != order.raw_parents()
        {
            return Err(kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<Self>(
                "GC2 template inputs",
                "header and computed SecurityParent order differ",
            )
            .into());
        }
        inputs.parent = order.security_parent();
        Ok(inputs)
    }
}

/// Supplied by the candidate driver, never a preset or wire input. The same
/// non-Clone replay budget survives selection changes; pricing includes native
/// archive preparation rather than an isolated request-payload tariff.
pub(super) struct NativeManifestCandidateInputV3<'a, 'parent> {
    pub mode: NativeManifestCandidateModeV3,
    pub template: Option<NativeManifestTemplateInputsV3<'a>>,
    /// Present only for a disposable fee projection; cannot supply a strict
    /// fold or an EVM stage. Strict candidates use validated ctx.evm_staged.
    pub projected_evm_actions: Option<evm::ManifestEvmProjection>,
    pub maximum_archive_heap: u64,
    pub maximum_archive_work: u64,
    pub replay_budget: &'a mut kaspa_consensus_core::palw_state_v2::PalwOrderedReplayBudgetV1<'parent>,
    pub quote: &'a mut dyn FnMut(
        kaspa_consensus_core::palw_court_service_v1::ServiceCost,
        u64,
        u64,
    ) -> Result<u64, misaka_palw_positive_contract::ContractError>,
}

/// Producer-owned data for a disposable full fold. It is never constructed
/// by ingress and cannot authorize a chain commit or fabricate own work.
pub(super) struct NativeTemplateStateInputsV1<'a> {
    pub candidate: &'a kaspa_consensus_core::block::Block,
    pub non_daa: &'a BlockHashSet,
    pub evm_actions: Option<evm::ManifestEvmProjection>,
}

pub(super) enum PalwCandidateResultV3 {
    Projected {
        fees: kaspa_consensus_core::palw_state_v2::PalwManifestRequestFeeProjectionV3,
        relay: palw_accept::NativeRelayFeePlanV2,
        fees_match_actual: bool,
    },
    /// Stable disposable acceptance/rewards only. It carries no canonical
    /// PALW next state, verified EVM stage or authority to commit a block.
    TemplateReady {
        actions: Vec<kaspa_consensus_core::palw_state_v2::PositiveAssignmentRawActionV2>,
    },
    /// The actual signed/body candidate passed the ordinary full fold and the
    /// post-Court system sweep. No state, delta or commit lease escapes.
    TemplateProjected,
    Prepared(PreparedPalwCandidateV3),
    Refused {
        stage: &'static str,
        why: String,
    },
}

impl VirtualStateProcessor {
    /// The chain and signed-template trial must start with identical locks,
    /// obligations and round authority from the same immutable parent.
    pub(super) fn populate_palw_candidate_context_v3(
        &self,
        ctx: &mut UtxoProcessingContext<'_>,
        state: Option<&kaspa_consensus_core::palw_state_v2::PalwChainStateV2>,
        header: &Header,
        non_daa: &BlockHashSet,
    ) -> Result<(), PalwLocalTransitionFaultV1> {
        self.populate_palw_candidate_context_from_source_v1(ctx, state, header, non_daa, false)
    }

    pub(super) fn populate_palw_template_context_v1(
        &self,
        ctx: &mut UtxoProcessingContext<'_>,
        state: Option<&kaspa_consensus_core::palw_state_v2::PalwChainStateV2>,
        header: &Header,
        non_daa: &BlockHashSet,
    ) -> Result<(), PalwLocalTransitionFaultV1> {
        self.populate_palw_candidate_context_from_source_v1(ctx, state, header, non_daa, true)
    }

    fn populate_palw_candidate_context_from_source_v1(
        &self,
        ctx: &mut UtxoProcessingContext<'_>,
        state: Option<&kaspa_consensus_core::palw_state_v2::PalwChainStateV2>,
        header: &Header,
        non_daa: &BlockHashSet,
        producer: bool,
    ) -> Result<(), PalwLocalTransitionFaultV1> {
        let daa = header.daa_score;
        let point = kaspa_consensus_core::palw_state_v2::PalwBlockContextV2 {
            block: header.hash,
            daa_score: daa,
            blue_score: header.blue_score,
            subsidy: self.coinbase_manager.calc_block_subsidy(daa),
        };
        let fault = |why: &str| {
            kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<Self>("candidate funding locks", why)
        };
        ctx.palw_v2_payout_outputs = state.map(|s| self.palw_v2_payout_outputs(s)).transpose()?.unwrap_or_default();
        ctx.moe3_reserve_debits = state
            .map(|s| s.moe3_due_reserve_debits())
            .transpose()
            .map_err(|why| PalwLocalTransitionFaultV1::Resource(fault(why)))?
            .unwrap_or_default();
        ctx.moe3_service_debit = state
            .map(|s| s.moe3_due_service_debit())
            .transpose()
            .map_err(|why| PalwLocalTransitionFaultV1::Resource(fault(why)))?
            .flatten();
        ctx.moe3_market_burn = state
            .map(|s| s.moe3_due_market_burn(daa))
            .transpose()
            .map_err(|why| PalwLocalTransitionFaultV1::Resource(fault(why)))?
            .flatten();
        let (locked, tb1_inputs) = state.map(|s| self.palw_v2_locks_and_tb1_inputs(s, daa)).transpose()?.unwrap_or_default();
        ctx.palw_v2_locked_bonds = locked;
        if let Some(parent_state) = state {
            let (declared, grants) = self.palw_v2_mergeset_spend_scope(ctx, parent_state, daa)?;
            ctx.tb1_fees = grants;
            ctx.tb1_fees.exclude(&declared);
            ctx.palw_v2_locked_bonds.extend(declared.iter().copied());
            let fast = self.native_redemption_params_v33.palw_fast_final600.is_some_and(|profile| daa >= profile.activation_daa);
            if self.native_redemption_params_v33.isolated_gc2_profile_at(daa).is_some_and(|p| p.manifest().version == 2) || fast {
                ctx.gc2_declared_principal = declared;
                ctx.gc2_stage_accepting_point = Some(point);
            }
            if fast {
                ctx.fast_job_accepting_point = Some(point);
            }
        }
        ctx.gc2_declared_principal.extend(tb1_inputs);
        ctx.palw_v2_escrow_withheld = state.map(|s| self.palw_v2_escrow_withheld_at(s, ctx.selected_parent(), daa)).unwrap_or(0);
        ctx.palw_v2_unentitled_blues = state
            .map(|s| self.palw_v2_unentitled_blues_checked_v1(s, &ctx.ghostdag_data, non_daa, &point))
            .transpose()?
            .unwrap_or_default();
        ctx.palw_v2_receipt_v4_payouts = state
            .map(|s| self.palw_v2_receipt_v4_payouts(s, &ctx.ghostdag_data, non_daa, &ctx.palw_v2_unentitled_blues))
            .unwrap_or_default();
        ctx.palw_v2_merged_escrow_withheld = state
            .map(|s| self.palw_v2_merged_escrow_withheld_checked_v1(s, &ctx.ghostdag_data, non_daa, &point))
            .transpose()?
            .unwrap_or_default();
        ctx.palw_v2_bond_burns = state.map(|s| self.palw_v2_bond_burn_obligations(s, daa)).transpose()?.unwrap_or_default();
        ctx.palw_escrow_locks.rows = state.map(|s| self.palw_escrow_locked_rows_v1(s, daa)).unwrap_or_default();
        ctx.palw_escrow_locks.protected_outpoints = state.map(|s| self.palw_protected_escrow_outpoints_v1(s)).unwrap_or_default();
        ctx.palw_escrow_locks.assignment = state
            .map(kaspa_consensus_core::palw_positive_assignment_funds_v2::assignment_funding_locks_v2)
            .transpose()
            .map_err(|why| fault(&format!("{why:?}")))?
            .unwrap_or_default();
        ctx.palw_escrow_locks.positive_case = state
            .map(kaspa_consensus_core::palw_positive_assignment_funds_v2::positive_case_funding_locks_v2)
            .transpose()
            .map_err(|why| fault(&format!("{why:?}")))?
            .unwrap_or_default();
        ctx.palw_escrow_locks.assignment_prover = state
            .map(kaspa_consensus_core::palw_positive_assignment_funds_v2::assignment_prover_funding_locks_v2)
            .transpose()
            .map_err(|why| fault(&format!("{why:?}")))?
            .unwrap_or_default();
        let permit_view = ctx.annex_fee_view();
        ctx.palw_round_verdicts = state
            .map(|s| {
                self.palw_round_verdicts_at_v1(
                    s,
                    permit_view.as_ref().unwrap_or(&ctx.ghostdag_data),
                    daa,
                    (!producer).then_some(header.hash),
                )
            })
            .transpose()?
            .flatten();
        Ok(())
    }
    #[allow(clippy::too_many_arguments)]
    pub(super) fn prepare_palw_candidate_v3<D: ImmutableUtxoDiff + Sync>(
        &self,
        current: BlockHash,
        header: &Arc<Header>,
        ctx: &mut UtxoProcessingContext<'_>,
        selected_parent_utxo_view: &pq_enrollment::SelectedUtxos<'_, D>,
        selected_parent_bond_view: &ActiveBondView,
        state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
        assignment_raw_actions: Vec<kaspa_consensus_core::palw_state_v2::PositiveAssignmentRawActionV2>,
        tokenizer_prefix: Option<&tokenizer_registration_v1::TokenizerRegistrationFeePrefixV1<'_>>,
        exec_resolved: Option<&PalwExecV2ResolvedV1>,
        mut manifest: Option<NativeManifestCandidateInputV3<'_, '_>>,
        mut template_state: Option<NativeTemplateStateInputsV1<'_>>,
    ) -> Result<PalwCandidateResultV3, PalwLocalTransitionFaultV1> {
        let producer = template_state.is_some();
        if let Some(input) = template_state.as_ref() {
            let candidate = input.candidate;
            if candidate.hash() != current
                || header.hash != current
                || kaspa_consensus_core::hashing::header::hash(&candidate.header) != current
                || candidate.header.hash_merkle_root != calc_hash_merkle_root(candidate.transactions.iter())
                || candidate.header.as_ref() != header.as_ref()
                || manifest.as_ref().is_some_and(|m| m.mode != NativeManifestCandidateModeV3::Strict)
            {
                return Err(kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<Self>(
                    "producer full fold",
                    "actual immutable candidate or strict inputs differ",
                )
                .into());
            }
        }
        if manifest.is_some() != ctx.palw_manifest_requests_v3.is_some() {
            return Err(kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<Self>(
                "PALW candidate Manifest owner",
                "actual UTXO pass and complete pricing owner must agree",
            )
            .into());
        }
        let projecting = manifest.as_ref().is_some_and(|input| input.mode != NativeManifestCandidateModeV3::Strict);
        if manifest.as_ref().is_some_and(|input| {
            (input.mode == NativeManifestCandidateModeV3::ProjectTemplateFees) != input.template.is_some()
                || input.template.is_some_and(|template| template.parent != ctx.selected_parent() || header.hash != current)
        }) {
            return Err(kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<Self>(
                "Manifest candidate mode",
                "template inputs and candidate context differ",
            )
            .into());
        }
        if !projecting && manifest.as_ref().is_some_and(|input| input.projected_evm_actions.is_some()) {
            return Err(kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<Self>(
                "PALW strict candidate",
                "projected EVM actions cannot supply a strict fold",
            )
            .into());
        }
        if projecting || producer {
            ctx.require_no_evm_stage_v3()?;
        }
        let pov_daa_score = header.daa_score;
        // One block's paid whole-root work survives the acceptance walk,
        // nested rehearsals and final fold, despite other threads' work.
        let _prompt_roots = kaspa_consensus_core::palw_attempt_rules_v1::PalwPromptRootBlockGuardV2::enter(current);
        let state_params = self.palw_state_params_v2.as_ref().expect("palw_state is Some only when the params are");
        // Unit C step 5: the header commits to the state this block's
        // transition STARTS from — the parent's root — so it is checked
        // BEFORE the transition runs, against the state this node's own
        // walk reached. Without it the root is something each node
        // computes privately and nobody can be held to.
        //
        // A mismatch disqualifies the block rather than the node: the
        // producer built on a state this chain does not have, and that is
        // a fact about the block.
        let parent_root = self.palw_committed_root_v1(state);
        if header.palw_state_root != parent_root {
            return Ok(PalwCandidateResultV3::Refused {
                stage: "state root",
                why: format!("committed {}, this chain is at {}", header.palw_state_root, parent_root),
            });
        }
        if let Some(fence) = self.native_redemption_params_v33.palw_first_lead_t12
            && let Some(pin) = fence.exec_history
        {
            let unavailable = || {
                PalwLocalTransitionFaultV1::Context(
                    kaspa_consensus_core::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable,
                )
            };
            if !first_exec_history_matches(
                fence.activation_daa,
                pin.through_daa,
                pin.selected_block,
                ctx.selected_parent(),
                header.daa_score,
                |hash| self.headers_store.get_daa_score(hash).map_err(|_| unavailable()),
                |anchor, parent| self.reachability_service.try_is_chain_ancestor_of(anchor, parent).map_err(|_| unavailable()),
            )? {
                return Ok(PalwCandidateResultV3::Refused {
                    stage: "Testnet12 first EXEC",
                    why: "history census is not anchored at the selected ancestor and DAA".into(),
                });
            }
        }
        let point = kaspa_consensus_core::palw_state_v2::PalwBlockContextV2 {
            block: current,
            daa_score: header.daa_score,
            blue_score: header.blue_score,
            // The pool this block's claims escrow from (ADR-0042
            // Decision 10), taken from the ONE emission schedule rather
            // than a second copy of it.
            subsidy: self.coinbase_manager.calc_block_subsidy(header.daa_score),
        };
        let pq_t12_step = self.prepare_t12_pq_candidate_step(ctx.selected_parent(), state, point)?;
        // Unit C step 3: the block's own objects, in its own acceptance
        // order. Read from the acceptance data this validation just
        // produced rather than from the store — the store row is written
        // by the commit below, so reading it here would be reading a fact
        // that does not exist yet.
        let (objects, batch_candidates, tokenizer_candidates) = self.palw_v2_objects_of_block(
            &ctx.mergeset_acceptance_data,
            state,
            current,
            header.daa_score,
            // ADR-0075 SA-1/SA-2: what each 0x4b carrier paid, collected
            // by the UTXO walk two frames up, where the fee is knowable.
            &ctx.palw_v2_accepted_tx_fees,
            &ctx.palw_v2_rent_available_fees,
            &ctx.palw_batch_handoffs_v1,
            &ctx.palw_tokenizer_handoffs_v1,
            &ctx.palw_tfp1_history_seeds_v1,
        )?;
        let history_custody_pledges =
            objects.iter().filter_map(|carried| carried.history_pledge.clone()).map(|pledge| (pledge.claim, pledge)).collect();
        let public_original_bindings = objects
            .iter()
            .filter_map(|carried| {
                carried
                    .history_pledge
                    .as_ref()
                    .zip(carried.original_binding.as_ref())
                    .map(|(pledge, header)| (pledge.claim, header.clone()))
            })
            .collect();
        let producer_custody_delegations = objects
            .iter()
            .filter_map(|carried| {
                carried
                    .history_pledge
                    .as_ref()
                    .zip(carried.custody_delegation.as_ref())
                    .map(|(pledge, delegation)| (pledge.claim, delegation.clone()))
            })
            .collect();
        // Decisions 7/8: every lifecycle object meets its own validator
        // before the transition folds it — and an object that FAILS is
        // dropped rather than fatal to the block that accepted it.
        //
        // **Audit M-01's other half.** This used to disqualify the block.
        // Admission on the 0x4b band is purely stateless (decode, version,
        // may-ride), so a transaction carrying a stateful lie — a bad
        // signature, a claim that does not exist — relays and mines freely;
        // the first honest block to accept it lost its candidacy, and the
        // transaction stayed in the acceptance set for the next candidate
        // to die on. One ~100-byte transaction, one ordinary fee, and the
        // chain stops. The module beside this one states the rule already:
        // "a walk that could panic or reject on a peer-supplied payload
        // would be a remote denial of service wearing a consensus rule's
        // clothes" — it just stopped at the malformed carrier and left
        // every stateful check fatal.
        //
        // Dropping is deterministic: the verdict is a pure function of
        // (state, params, point, object), so every node drops the same
        // ones. A dropped object simply does not fold, which is what "the
        // transaction was invalid" ought to mean.
        // The class of this block's own attempt, read off its header, for the
        // rehearsal's reservation (2026-09-24 DoS audit review of #11). An
        // undecodable commitment reserves nothing — admission refuses it below.
        let own_attempt_class = Self::palw_own_attempt_class_of_header_v1(&header);
        //
        // **Except that a dropped market move's carrier stays accepted with
        // its MSK in the sink** (the 2026-09-23 Position route matrix,
        // P-B1), so past `palw_audit_2026_09_23` the filter also names what
        // each such carrier is owed and the transition pays it back.
        // Only the recognized, newly signed archive profile needs this
        // measurement. Decode real own-work bytes without treating them
        // as admitted work; bootstrap admission remains in its old order.
        let wants_native_input_context_v19 = state_params.claim_local_settlement_active_at(point.daa_score)
            && objects.iter().any(|c| {
                c.funded_original.as_ref().is_some_and(|p| {
                    kaspa_consensus_core::palw_court_original_escrow_v1::original_archive_profile_kind_v2(&p.envelope().funding.terms)
                        .is_some()
                })
            });
        let stored_non_daa;
        let merged_non_daa = if let Some(template) = template_state.as_ref() {
            template.non_daa
        } else if let Some(template) = manifest.as_ref().and_then(|input| input.template) {
            template.non_daa
        } else {
            use crate::model::stores::daa::DaaStoreReader;
            let raw = self.daa_excluded_store.get_mergeset_non_daa(current).map_err(|_| {
                PalwLocalTransitionFaultV1::Context(
                    kaspa_consensus_core::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable,
                )
            })?;
            stored_non_daa = self.palw_exec_v2_non_daa(&raw, &ctx.ghostdag_data, pov_daa_score);
            &stored_non_daa
        };
        let mut native_original_merged_v19 = None;
        let mut native_original_receipt_v19 = None;
        let native_original_context_v19 = if wants_native_input_context_v19 {
            let (merged_owned, merged_preskips) =
                self.palw_v2_merged_works(&ctx.ghostdag_data, state, state_params, merged_non_daa, &point)?;
            let (context, receipt) = self.palw_native_original_input_context_for_header_v19(
                state,
                state_params,
                &point,
                header.as_ref(),
                ctx.selected_parent(),
                &objects,
                &merged_owned,
            )?;
            native_original_merged_v19 = Some((merged_owned, merged_preskips));
            native_original_receipt_v19 = Some(receipt);
            context
        } else {
            None
        };
        // Retain physical dispositions only for a candidate carrying the
        // new protected companion. Old profiles keep their existing walk.
        // The full-basis check below runs only if one survives admission.
        let record_protected_physical_v3 = manifest.is_some()
            || self.palw_lifecycle_kind_fences.tokenizer_registration_v1_at(point.daa_score).is_some()
                && objects
                    .iter()
                    .any(|carried| carried.funded_original.as_ref().is_some_and(|pair| pair.public_companion_v3().is_some()));
        let manifest_selection = manifest
            .as_mut()
            .map(|input| {
                palw_accept::NativeManifestRequestSelectionV3::new_v3(
                    ctx,
                    input.maximum_archive_heap,
                    input.maximum_archive_work,
                    &mut *input.quote,
                )
            })
            .transpose()?;
        let mut accepted_batch = Vec::new();
        let mut tokenizer = palw_accept::TokenizerRegistrationAcceptanceV1 { candidates: tokenizer_candidates, ..Default::default() };
        let (
            (
                objects,
                folded,
                carrier_refunds,
                tir_public_originals,
                tir_funded_originals,
                fp_answers,
                prefix_dependencies,
                carrier_input_spends,
            ),
            assignment_rehearsal,
            mut selected_manifest,
        ) = tokenizer_registration_v1::with_prefix_scope_v1(tokenizer_prefix, || {
            self.palw_v2_accepted_objects_and_raw_assignments_v3(
                state,
                state_params,
                &point,
                objects,
                current,
                own_attempt_class,
                &ctx.palw_round_fee_incomes,
                &ctx.palw_escrow_settlements,
                native_original_context_v19.as_deref(),
                assignment_raw_actions,
                &ctx.accepted_tx_ids,
                if projecting {
                    palw_accept::NativeAssignmentRehearsalModeV2::ProjectJointFees
                } else {
                    palw_accept::NativeAssignmentRehearsalModeV2::Observed
                },
                &batch_candidates,
                &mut accepted_batch,
                &mut tokenizer,
                record_protected_physical_v3,
                manifest_selection,
            )
        })?;
        if tokenizer.fees != ctx.palw_tokenizer_fees_v1 {
            return Err(kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<Self>(
                "tokenizer fee reconciliation",
                "ordered full rehearsal differs from credited UTXO fees",
            )
            .into());
        }
        let palw_accept::NativeAssignmentRehearsalResultV2::Observed(observed_schedule) = assignment_rehearsal else {
            return Err(kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<Self>(
                "Assignment final fold",
                "fee preview cannot supply the observed schedule",
            )
            .into());
        };
        let (assignment_raw_schedule, protected_physical_v3, projected_relay) =
            observed_schedule.into_canonical_with_physical_v3(&accepted_batch, &tokenizer.accepted)?;
        // The singleton filter has consumed the measured basis. The
        // authoritative fold below builds its own actual basis anew.
        drop(native_original_context_v19);
        // Unit C step 4: a receipt-lane block spends a quantum, and its
        // right to do so is a DRAW — so the beacon it draws against is
        // derived from this candidate's own chain, never read off the
        // spending block. A block that supplied its own beacon would be
        // choosing the randomness that decides whether it wins.
        // **ADR-0064, and it is off unless a fence says otherwise.** With
        // `palw_bootstrap_activation` unset — every shipped preset — this
        // is `None` and the behaviour is byte-identical to before the
        // field existed. Armed, the block's own attempt may name a bond
        // this block's own accepted objects register — one chain block
        // earlier than before, for a producer joining a LIVE chain. It
        // does NOT restart a stopped one: this block's own body is not in
        // this set (a block's transactions are accepted by a later block),
        // so the registration still has to arrive in somebody else's
        // block. See ADR-0064's correction.
        let bootstrap = self.palw_bootstrap_activation.filter(|fence| fence.is_active(point.daa_score)).map(|_| &*folded);
        use native_original_input_v19::PalwOwnAttemptAdmissionV2;
        let own_attempt_admission = self.palw_resolve_own_attempt_v2(&header, state, state_params, &point, bootstrap)?;
        let attempt = match &own_attempt_admission {
            PalwOwnAttemptAdmissionV2::Attempt(envelope) => Some(envelope),
            PalwOwnAttemptAdmissionV2::NoAttempt => None,
            PalwOwnAttemptAdmissionV2::CeilingBinder { envelope, refusal } => {
                if !projecting {
                    info!(
                        "Block {} anchors at its bond's exposure ceiling ({}): it binds the claims due at \
                     it and its own attempt carries no claim (palw_anchor_at_ceiling)",
                        current, refusal
                    );
                }
                Some(envelope)
            }
            PalwOwnAttemptAdmissionV2::BaseRecovery { refusal } => {
                // RFC-0041 keeps the declared worker share, with no
                // claim or bond for the placeholder outpoint.
                if !projecting {
                    info!(
                        "Block {} stands as BASE coinbase recovery ({refusal}): no claim, no bond, the existing idle-floor subsidy",
                        current
                    );
                }
                None
            }
            PalwOwnAttemptAdmissionV2::Rejected { refusal } => {
                return Ok(PalwCandidateResultV3::Refused { stage: "admission", why: refusal.to_string() });
            }
        };
        // Admission owns its envelope now. Release the legacy
        // rehearsal and its construction lease before a protected
        // full-prefix replay allocates another working state.
        drop(folded);
        let receipt_spend = match native_original_receipt_v19.take().unwrap_or_else(|| {
            self.palw_v2_check_receipt_spend_with_parent_v3(&header, state, state_params, &point, || Ok(ctx.selected_parent()))
        }) {
            Ok(spend) => spend,
            Err(fp_error) => {
                return Ok(PalwCandidateResultV3::Refused { stage: "receipt spend", why: fp_error.to_string() });
            }
        };
        // **The block's own work, carried into the fold.**
        //
        // This was `None`, unconditionally, and it is the reason a V2
        // network could not mint weight: the two checks above admitted an
        // attempt or a spend and then threw the object away, so the
        // transition folded a block that — as far as the state machine
        // could tell — had done no work at all. `apply_attempt` never ran,
        // so no claim was ever created; `apply_receipt_spend` never ran,
        // so no certified quantum was ever burned and `safe_weight` never
        // moved off zero. Every downstream mechanism (panel binding,
        // licensing, courts, payouts, the safe frontier, fork choice)
        // reads claims, and there were none.
        //
        // At most one arm can be `Some`: the lane is chosen by the
        // header's single declared `pow_algo_id`, and the two constants
        // differ. The match is written total anyway rather than asserted,
        // because a panic here would be a remote one.
        let mut paid_devnet_source = false;
        if self.native_redemption_params_v33.palw_fast_final600_at(point.daa_score).is_some() {
            use kaspa_consensus_core::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable;
            let body = if let Some(input) = template_state.as_ref() {
                input.candidate.transactions.clone()
            } else {
                self.block_transactions_store.get(current).map_err(|_| PalwLocalTransitionFaultV1::Context(HistoryUnavailable))?
            };
            match self.minimal_source_from_body_v1(state, point.daa_score, &body) {
                Ok(Some(_)) => {
                    if !projecting
                        && !matches!(&own_attempt_admission,PalwOwnAttemptAdmissionV2::Attempt(envelope)
                        if envelope.attempt.class_id==state_params.base_class_id())
                    {
                        return Ok(PalwCandidateResultV3::Refused {
                            stage: "minimal reward source",
                            why: "source has no admitted BASE carrier".into(),
                        });
                    }
                    // The authenticated Job earns this declaration. The carrier
                    // may not create a second ordinary BASE reward claim.
                    paid_devnet_source = true;
                }
                Ok(None) => {}
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::NotFound | std::io::ErrorKind::Other
                    ) =>
                {
                    return Err(PalwLocalTransitionFaultV1::Resource(
                        kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<Self>(
                            "minimal reward source",
                            &e.to_string(),
                        ),
                    ));
                }
                Err(e) => return Ok(PalwCandidateResultV3::Refused { stage: "minimal reward source", why: e.to_string() }),
            }
        }
        if self.native_redemption_params_v33.is_paid_devnet() && !projecting {
            use kaspa_consensus_core::{
                palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable,
                palw_state_v2::moe3_award::paid_devnet_source_claim,
            };
            let body = if let Some(input) = template_state.as_ref() {
                input.candidate.transactions.clone()
            } else {
                self.block_transactions_store.get(current).map_err(|_| PalwLocalTransitionFaultV1::Context(HistoryUnavailable))?
            };
            if body.first().is_some_and(|tx| tx.is_coinbase() && paid_devnet_source_claim(&tx.payload).is_some()) {
                if !matches!(&own_attempt_admission, PalwOwnAttemptAdmissionV2::Attempt(envelope)
                    if envelope.attempt.class_id == state_params.base_class_id())
                    || self.paid_devnet_moe3_source_reference(state, ctx.selected_parent(), point.daa_score, &body)?.is_none()
                {
                    return Ok(PalwCandidateResultV3::Refused {
                        stage: "MOE3 source",
                        why: "invalid dedicated source or BASE work".into(),
                    });
                }
                paid_devnet_source = true;
            }
        }
        let attempt = if paid_devnet_source { None } else { attempt };
        let (work, own_execution_key, own_job_anchor) = self.palw_native_own_work_v1(header.as_ref(), attempt, receipt_spend.as_ref());
        // ADR-0058: the anticone's work rides this block's transition.
        // Assembled against the walk state (the parent's); the transition
        // re-runs the stateful admission per work against its LIVE fold
        // state, so order inside the block cannot over-commit a budget.
        let (merged_owned, merged_preskips) = if let Some(prepared) = native_original_merged_v19.take() {
            prepared
        } else {
            let (merged_owned, merged_preskips) =
                self.palw_v2_merged_works(&ctx.ghostdag_data, state, state_params, merged_non_daa, &point)?;
            (merged_owned, merged_preskips)
        };
        let (merged_refs, _merged_refs_owner) = self.palw_native_merged_work_refs_v1(&merged_owned)?;
        use kaspa_consensus_core::{
            palw_native_resource_v1::{NativeCoverageV1, reserve_native_requests_v1},
            palw_positive_certification_v2::{
                ready_positive_certification_case_v2, ready_positive_certification_subjects_v2,
                undrawn_positive_certification_case_v2, undrawn_positive_certification_subjects_v2,
            },
            palw_state_v2::{NativeAssignedCaseBackingV2, NativePositiveDecisionHistoryV2},
        };
        let unavailable = |why| NativeCoverageV1::unsupported::<Self>("Gate C selected-parent history", why);
        let scheduled = || {
            undrawn_positive_certification_subjects_v2(state, point.daa_score)
                .map(|subject| (subject, true))
                .chain(ready_positive_certification_subjects_v2(state, point.daa_score).map(|subject| (subject, false)))
        };
        let count = scheduled().count();
        let mut histories = Vec::new();
        let _histories_owner = if count == 0 {
            None
        } else {
            let unit = size_of::<NativePositiveDecisionHistoryV2>()
                + size_of::<kaspa_consensus_core::palw_state_v2::NativeCommittedAssignedCaseV2>()
                + 2 * size_of::<usize>();
            let bytes = count.checked_mul(unit).ok_or_else(|| unavailable("history list size overflow"))?;
            let owner = reserve_native_requests_v1(bytes as u64)?.ok_or_else(|| unavailable("history list capacity unavailable"))?;
            histories.try_reserve_exact(count).map_err(|_| unavailable("history list allocation refused"))?;
            for (subject, needs_draw) in scheduled() {
                let Some((case, result)) = (if needs_draw {
                    undrawn_positive_certification_case_v2(state, subject)
                } else {
                    ready_positive_certification_case_v2(state, subject, point.daa_score)
                })
                .map_err(|error| match error {
                    kaspa_consensus_core::palw_state_v2::PalwStateV2Error::NativeResource(why) => why,
                    _ => unavailable("rooted certification subject unavailable"),
                })?
                else {
                    continue;
                };
                let Some(NativeAssignedCaseBackingV2::Committed(backing)) = self
                    .prepare_committed_case_history_v2(ctx.selected_parent(), state, (case, Some(result)))
                    .map_err(|_| unavailable("committed Case archive unavailable"))?
                else {
                    return Err(unavailable("committed Case archive absent").into());
                };
                histories.push(NativePositiveDecisionHistoryV2(std::sync::Arc::new(backing)));
            }
            Some(owner)
        };
        // Declared before the immutable overlays: they drop before the
        // Manifest construction lease on every normal/error return.
        let attached_manifest;
        let selected_parent = ctx.selected_parent();
        ctx.gc2_observed_frames.clear();
        let mut gc2_selected_frames = Vec::new();
        let mut gc2_panel_enrollments = Vec::new();
        if !projecting
            && self
                .native_redemption_params_v33
                .isolated_gc2_profile_at(point.daa_score)
                .is_some_and(|profile| profile.manifest().version == 2)
        {
            use kaspa_consensus_core::{
                palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1, palw_state_v2::gc2_panel_v2,
                subnets::SUBNETWORK_ID_PALW_LIFECYCLE, tx::PopulatedTransaction,
            };
            let missing = || PalwLocalTransitionFaultV1::Context(PalwSourceBootstrapContextFaultV1::HistoryUnavailable);
            let store = || PalwLocalTransitionFaultV1::Context(PalwSourceBootstrapContextFaultV1::StoreUnreadable);
            let after = selected_parent_utxo_view.compose(&ctx.mergeset_diff);
            for group in &ctx.mergeset_acceptance_data {
                if group.accepted_transactions.iter().all(|entry| entry.index_within_block == 0) {
                    continue;
                }
                let body = self.qf1_source_transactions(group.block_hash).map_err(|_| missing())?;
                for entry in group.accepted_transactions.iter().filter(|entry| entry.index_within_block != 0) {
                    let tx =
                        body.get(entry.index_within_block as usize).filter(|tx| tx.id() == entry.transaction_id).ok_or_else(store)?;
                    if tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE
                        && tx.payload.starts_with(kaspa_consensus_core::palw_gc2::certificate::MAGIC)
                    {
                        let profile = self.native_redemption_params_v33.isolated_gc2_profile_at(point.daa_score).ok_or_else(store)?;
                        if gc2_selected_frames.len() >= usize::from(profile.manifest().certification.max_certificates_per_block) {
                            return Ok(PalwCandidateResultV3::Refused {
                                stage: "GC2 selected C1",
                                why: "profile per-block capacity exceeded".into(),
                            });
                        }
                        let envelope =
                            match kaspa_consensus_core::palw_gc2::certificate::CertificateEnvelope::read(profile, &tx.payload) {
                                Ok(frame) => frame,
                                Err(why) => {
                                    return Ok(PalwCandidateResultV3::Refused { stage: "GC2 selected C1", why: format!("{why:?}") });
                                }
                            };
                        let receipt = self.with_carrier_history(state, |native| {
                            kaspa_consensus_core::palw_state_v2::gc2_dealer_publication::with_certificate_assignment(
                                &self.native_redemption_params_v33,
                                native,
                                state,
                                &envelope,
                                |freeze, assignment| {
                                    let (selected, evidence, global) = envelope
                                        .selected_publication_v1(profile, assignment, selected_parent, point.daa_score)
                                        .map_err(|why| {
                                            let kind = if matches!(
                                                why,
                                                kaspa_consensus_core::palw_gc2::certificate::CertificateError::Resource
                                            ) {
                                                std::io::ErrorKind::WouldBlock
                                            } else {
                                                std::io::ErrorKind::InvalidData
                                            };
                                            std::io::Error::new(kind, format!("selected C1: {why:?}"))
                                        })?;
                                    let archive = if producer {
                                        None
                                    } else {
                                        Some(crate::model::stores::gc2_certificates::PreparedSelectedGc2Frame::from_verified(
                                            profile,
                                            freeze.history().original,
                                            selected_parent,
                                            &global,
                                        )?)
                                    };
                                    Ok(((selected, evidence), archive))
                                },
                            )
                        });
                        match receipt {
                            Ok((frame, archive)) => {
                                gc2_selected_frames.try_reserve(1).map_err(|_| missing())?;
                                gc2_selected_frames.push(frame);
                                if let Some(archive) = archive {
                                    ctx.gc2_observed_frames.try_reserve(1).map_err(|_| missing())?;
                                    ctx.gc2_observed_frames.push(archive);
                                }
                            }
                            Err(why)
                                if matches!(
                                    why.kind(),
                                    std::io::ErrorKind::InvalidData | std::io::ErrorKind::InvalidInput | std::io::ErrorKind::TimedOut
                                ) =>
                            {
                                return Ok(PalwCandidateResultV3::Refused { stage: "GC2 selected C1", why: why.to_string() });
                            }
                            Err(_) => return Err(missing()),
                        }
                        continue;
                    }
                    if tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE || !gc2_panel_v2::is_panel_enrollment_v2(&tx.payload) {
                        continue;
                    }
                    let Some(inputs) = tx
                        .inputs
                        .iter()
                        .map(|input| selected_parent_utxo_view.get(&input.previous_outpoint))
                        .collect::<Option<Vec<_>>>()
                    else {
                        return Ok(PalwCandidateResultV3::Refused {
                            stage: "GC2 Panel enrollment",
                            why: "fee input absent at original parent".into(),
                        });
                    };
                    let populated = PopulatedTransaction::new(tx, inputs);
                    match gc2_panel_v2::verify_panel_enrollment_v2(
                        &self.native_redemption_params_v33,
                        state,
                        selected_parent,
                        &point,
                        group.block_hash,
                        entry.index_within_block,
                        &populated,
                        |outpoint| after.get(outpoint),
                        |low, high| self.gc2_is_chain_ancestor_checked_v1(low, high),
                    ) {
                        Ok(opening) => {
                            gc2_panel_enrollments.try_reserve(1).map_err(|_| missing())?;
                            gc2_panel_enrollments.push(opening);
                        }
                        Err(why) if gc2_panel_v2::is_panel_funding_owner_rejection_v2(&why) => {
                            // Ordinary acceptance, fee and UTXO effects remain in ctx.
                            // This carrier contributes no P2 enrollment, booking or lot.
                            info!("[gc2-panel-admission] carrier {} in {} rejected: {why}", tx.id(), group.block_hash);
                            continue;
                        }
                        Err(why) if why.kind() == std::io::ErrorKind::WouldBlock => return Err(missing()),
                        Err(why) => return Ok(PalwCandidateResultV3::Refused { stage: "GC2 Panel enrollment", why: why.to_string() }),
                    }
                }
            }
        }
        let (gc2_activation, gc2_funding, gc2_plan) = if !projecting
            && self.native_redemption_params_v33.isolated_gc2_dealer_active_at(point.daa_score)
        {
            use kaspa_consensus_core::{
                palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1,
                palw_state_v2::{gc2_dealer_fold, gc2_dealer_funding, gc2_dealer_lifecycle},
                subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
                tx::{PopulatedTransaction, UtxoEntry},
            };
            let params = &*self.native_redemption_params_v33;
            let missing = || PalwLocalTransitionFaultV1::Context(PalwSourceBootstrapContextFaultV1::HistoryUnavailable);
            let store = || PalwLocalTransitionFaultV1::Context(PalwSourceBootstrapContextFaultV1::StoreUnreadable);
            let refused =
                |error: std::io::Error| PalwCandidateResultV3::Refused { stage: "GC2 dealer funding", why: error.to_string() };
            let after = selected_parent_utxo_view.compose(&ctx.mergeset_diff);
            let mut accepted = None;
            let mut plan = None;
            for group in &ctx.mergeset_acceptance_data {
                if group.accepted_transactions.iter().all(|entry| entry.index_within_block == 0) {
                    continue;
                }
                let body = self.qf1_source_transactions(group.block_hash).map_err(|_| missing())?;
                for entry in group.accepted_transactions.iter().filter(|entry| entry.index_within_block != 0) {
                    let tx =
                        body.get(entry.index_within_block as usize).filter(|tx| tx.id() == entry.transaction_id).ok_or_else(store)?;
                    if tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE {
                        continue;
                    }
                    // Before adoption PLAN4 retains its original unrecognized-marker semantics.
                    match gc2_dealer_lifecycle::selected_history::recognizes(params, state, point.daa_score, &tx.payload) {
                        Ok(true) => {}
                        Ok(false) => continue,
                        Err(why) if why.kind() == std::io::ErrorKind::WouldBlock => return Err(missing()),
                        Err(why) => return Ok(refused(why)),
                    }
                    let is_plan = gc2_dealer_lifecycle::is_plan_payload(&tx.payload);
                    if !is_plan && !gc2_dealer_funding::is_funding_payload(&tx.payload) {
                        continue;
                    }
                    if accepted.is_some() || plan.is_some() {
                        return Ok(refused(std::io::Error::other("multiple GC2 dealer funding markers")));
                    }
                    if is_plan {
                        let Some(inputs) = tx
                            .inputs
                            .iter()
                            .map(|input| selected_parent_utxo_view.get(&input.previous_outpoint))
                            .collect::<Option<Vec<UtxoEntry>>>()
                        else {
                            return Ok(refused(std::io::Error::other("GC2 plan inputs lack selected-parent backing")));
                        };
                        let populated = PopulatedTransaction::new(tx, inputs);
                        match self.with_carrier_history(state, |history| {
                            gc2_dealer_lifecycle::verify_dealer_plan(
                                params,
                                history,
                                state,
                                selected_parent,
                                group.block_hash,
                                &point,
                                &populated,
                                |outpoint| after.get(outpoint),
                            )
                        }) {
                            Ok(verified) => plan = Some(verified),
                            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => return Err(missing()),
                            Err(error) => return Ok(refused(error)),
                        }
                        continue;
                    }
                    let terms = match gc2_dealer_funding::FundingTerms::from_payload(&tx.payload) {
                        Ok(terms) => terms,
                        Err(error) => return Ok(refused(error)),
                    };
                    let calendar = match state.gc2_native_calendar(params, selected_parent, &terms, |outpoint| after.get(outpoint)) {
                        Ok(calendar) => calendar,
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => return Err(missing()),
                        Err(error) => return Ok(refused(error)),
                    };
                    let Some(inputs) = tx
                        .inputs
                        .iter()
                        .map(|input| selected_parent_utxo_view.get(&input.previous_outpoint))
                        .collect::<Option<Vec<UtxoEntry>>>()
                    else {
                        return Ok(refused(std::io::Error::other("GC2 funding inputs lack selected-parent backing")));
                    };
                    let populated = PopulatedTransaction::new(tx, inputs);
                    match self.with_carrier_history(state, |history| {
                        gc2_dealer_funding::verify_dealer_funding(
                            params,
                            history,
                            state,
                            selected_parent,
                            group.block_hash,
                            &point,
                            &calendar.prepared.grant,
                            &calendar.prepared.policy,
                            &calendar.selected(),
                            &populated,
                            |outpoint| after.get(outpoint),
                        )
                    }) {
                        Ok(funding) => accepted = Some(funding),
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => return Err(missing()),
                        Err(error) => return Ok(refused(error)),
                    }
                }
            }
            let ready = state.gc2_dealer_grants_ready_to_activate(params, point.blue_score, point.daa_score).map_err(|_| store())?;
            let activation = self
                .with_carrier_history(state, |history| {
                    gc2_dealer_fold::authorize_dealer_fold(params, history, state, selected_parent, &point, ready)
                })
                .map_err(|_| store())?;
            (activation, accepted, plan)
        } else {
            (None, None, None)
        };
        // The source block proposes one exact paid action. No spend or release
        // authority exists until a later ordinary accepted entry pays it.
        let mut gc2_idle_source = None;
        let mut gc2_stage = None;
        let mut gc2_stage_transfer = None;
        if !projecting
            && self.native_redemption_params_v33.isolated_gc2_profile_at(point.daa_score).is_some_and(|p| p.manifest().version == 2)
        {
            use kaspa_consensus_core::{
                palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable,
                palw_state_v2::gc2_dealer_publication as publication, subnets::SUBNETWORK_ID_PALW_LIFECYCLE, tx::PopulatedTransaction,
            };
            let missing = || PalwLocalTransitionFaultV1::Context(HistoryUnavailable);
            let candidate = if let Some(input) = template_state.as_ref() {
                input.candidate.clone()
            } else {
                kaspa_consensus_core::block::Block::from_arcs(
                    header.clone(),
                    self.block_transactions_store.get(current).map_err(|_| missing())?,
                )
            };
            let inputs = selected_parent_utxo_view.compose(&ctx.mergeset_diff);
            gc2_idle_source = state.gc2_optional_opportunity(&self.native_redemption_params_v33, &candidate, |o| inputs.get(o))?;
            use kaspa_consensus_core::palw_tb1::{release_batch_carrier, split_contract};
            if split_contract::active(&self.native_redemption_params_v33, point.daa_score)
                && release_batch_carrier::has_timed_service(&candidate.transactions)
            {
                use kaspa_consensus_core::palw_native_carriage_v22::NativeCarriageMassParamsV22;
                let after = selected_parent_utxo_view.compose(&ctx.mergeset_diff);
                let mass = NativeCarriageMassParamsV22::from_consensus_params(&self.native_redemption_params_v33);
                let fits = release_batch_carrier::source_windows_permit(
                    &self.native_redemption_params_v33,
                    state,
                    &candidate.transactions,
                    point.blue_score,
                    point.daa_score,
                    |tx, envelope, assignment, purpose, service| {
                        if tx.inputs.is_empty() || tx.inputs.len() > envelope.max_inputs as usize {
                            return Ok(false);
                        }
                        let Some(entries) = tx.inputs.iter().map(|i| after.get(&i.previous_outpoint)).collect::<Option<Vec<_>>>()
                        else {
                            return Ok(false);
                        };
                        if mass.check_transaction(envelope, &PopulatedTransaction::new(tx, entries)).is_err() {
                            return Ok(false);
                        }
                        let Some(txs) = candidate.transactions.get(1..) else { return Ok(false) };
                        let Some([io, transport]) =
                            state.gc2_background_bandwidth(&self.native_redemption_params_v33, txs, Some(tx.id()), |p| after.get(p))
                        else {
                            return Ok(false);
                        };
                        state.tb1_service_permits_with_background(
                            assignment,
                            purpose,
                            service,
                            point.blue_score,
                            point.daa_score,
                            io,
                            transport,
                        )
                    },
                )
                .map_err(|_| missing())?;
                if !fits {
                    return Ok(PalwCandidateResultV3::Refused {
                        stage: "TB1 source",
                        why: "carrier exceeds its signed physical envelope, predecessor authority or source window".into(),
                    });
                }
            }
            for tx in candidate.transactions.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE) {
                match kaspa_consensus_core::palw_state_v2::gc2_dealer_lifecycle::selected_history::recognizes(
                    &self.native_redemption_params_v33,
                    state,
                    point.daa_score,
                    &tx.payload,
                ) {
                    Ok(true) => (),
                    Ok(false) => continue,
                    Err(why) if why.kind() == std::io::ErrorKind::WouldBlock => return Err(missing()),
                    Err(why) => return Ok(PalwCandidateResultV3::Refused { stage: "GC2 admission source", why: why.to_string() }),
                }
                match state.gc2_admission_source_parent(&tx.payload) {
                    Ok(Some(pin)) if pin != selected_parent => {
                        return Ok(PalwCandidateResultV3::Refused {
                            stage: "GC2 admission source",
                            why: "signed PLAN3/DEAL2 source parent differs".into(),
                        });
                    }
                    Err(why) if why.kind() == std::io::ErrorKind::WouldBlock => return Err(missing()),
                    Err(why) => return Ok(PalwCandidateResultV3::Refused { stage: "GC2 admission source", why: why.to_string() }),
                    _ => (),
                }
            }
            if candidate
                .transactions
                .iter()
                .any(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE && publication::may_contain_gc2_stage(&tx.payload))
            {
                let verified = self.with_carrier_history(state, |native| {
                    publication::prepare_candidate_gc2_stage(
                        &self.native_redemption_params_v33,
                        native,
                        state,
                        selected_parent,
                        &point,
                        &candidate,
                        true,
                    )
                });
                match verified {
                    Ok(Some(event)) => {
                        let tx = candidate.transactions.iter().find(|tx| tx.id() == event.transaction_id()).ok_or_else(missing)?;
                        let after = selected_parent_utxo_view.compose(&ctx.mergeset_diff);
                        let background = || {
                            state.gc2_background_bandwidth(
                                &self.native_redemption_params_v33,
                                &candidate.transactions[1..],
                                Some(tx.id()),
                                |p| after.get(p),
                            )
                        };
                        if state.gc2_selected_service_status(event.reservation()).map_err(|_| missing())?.is_some()
                            && !match background() {
                                Some(cost) => state
                                    .gc2_stage_with_background_at(
                                        event.reservation(),
                                        point.blue_score,
                                        point.daa_score,
                                        event.stage() as u8,
                                        cost,
                                    )
                                    .map_err(|_| missing())?,
                                None => false,
                            }
                        {
                            return Ok(PalwCandidateResultV3::Refused {
                                stage: "GC2 conditional source",
                                why: "ordinary group exceeds reserved shared capacity".into(),
                            });
                        }
                        let Some(inputs) =
                            tx.inputs.iter().map(|input| after.get(&input.previous_outpoint)).collect::<Option<Vec<_>>>()
                        else {
                            return Ok(PalwCandidateResultV3::Refused {
                                stage: "GC2 fee proposal",
                                why: "sponsor input unavailable after accepted mergeset".into(),
                            });
                        };
                        match publication::verify_stage_transfer(
                            &self.native_redemption_params_v33,
                            state,
                            &event,
                            &PopulatedTransaction::new(tx, inputs),
                        ) {
                            Ok(transfer) => {
                                gc2_stage_transfer = Some(transfer);
                                gc2_stage = Some(event);
                            }
                            Err(error)
                                if !matches!(
                                    error.kind(),
                                    std::io::ErrorKind::InvalidData | std::io::ErrorKind::InvalidInput | std::io::ErrorKind::TimedOut
                                ) =>
                            {
                                return Err(missing());
                            }
                            Err(error) => {
                                return Ok(PalwCandidateResultV3::Refused { stage: "GC2 fee proposal", why: error.to_string() });
                            }
                        }
                    }
                    Ok(None) => (),
                    Err(error)
                        if !matches!(
                            error.kind(),
                            std::io::ErrorKind::InvalidData | std::io::ErrorKind::InvalidInput | std::io::ErrorKind::TimedOut
                        ) =>
                    {
                        return Err(missing());
                    }
                    Err(error) => return Ok(PalwCandidateResultV3::Refused { stage: "GC2 public stage", why: error.to_string() }),
                }
            }
        }
        let (exec_close, exec_receipt) = if projecting {
            (None, None)
        } else {
            let close = if let Some(input) = template_state.as_ref() {
                self.resolve_private_exec_close_from_block_v1(&point, input.candidate, selected_parent, state)?
            } else {
                self.resolve_private_exec_close(&point, header, selected_parent, state)?
            };
            close.map_or((None, None), |mut close| {
                let receipt = (
                    close.receipt(),
                    (self.native_redemption_params_v33.private_retained_exec_roots()
                        || self.palw_current_protocol_active_at(header.daa_score))
                    .then(|| close.roots()),
                    close.take_hex64_decisions(),
                );
                (close.into_mining_reservation().ok(), Some(receipt))
            })
        };
        let mut bmr1_candidate_body = None;
        let merged_view;
        let mut transition_extras = prefix_dependencies.attach_v1(&fp_answers, {
            let mut extras = self.palw_transition_extras_for_objects(state, &point, &objects).into_legacy_extras();
            extras.pq_t12_step = pq_t12_step;
            {
                use kaspa_consensus_core::{
                    palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable,
                    palw_state_v2::tb1_booking_carrier as booking,
                    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
                };
                let params = &*self.native_redemption_params_v33;
                if !projecting && booking::enabled(params, point.daa_score) {
                    let missing = || PalwLocalTransitionFaultV1::Context(HistoryUnavailable);
                    let body = if let Some(input) = template_state.as_ref() {
                        input.candidate.transactions.clone()
                    } else {
                        self.block_transactions_store.get(header.hash).map_err(|_| missing())?
                    };
                    let mut markers = body.iter().filter(|tx| tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE);
                    if let Some(tx) = markers.clone().find(|tx| tx.payload.starts_with(booking::TAG)) {
                        let refused = |why: String| PalwCandidateResultV3::Refused { stage: "TB1 booking", why };
                        if markers.nth(1).is_some() || state.last_point().map(|p| p.block) != Some(selected_parent) {
                            return Ok(refused("nonexclusive or misplaced TB1 booking".into()));
                        }
                        let spent = body.iter().flat_map(|t| t.inputs.iter().map(|i| i.previous_outpoint))
                            .collect::<std::collections::HashSet<_>>();
                        let after = selected_parent_utxo_view.compose(&ctx.mergeset_diff);
                        let result = self.with_carrier_history(state, |history| {
                            booking::verify(params, history, state, &point, tx, |out| {
                                let bad = || std::io::Error::new(std::io::ErrorKind::InvalidData, "unavailable TB1 fee input");
                                if spent.contains(&out) { return Err(bad()); }
                                let entry = selected_parent_utxo_view.get(&out).ok_or_else(bad)?;
                                if after.get(&out).as_ref() != Some(&entry) { return Err(bad()); }
                                Ok(entry)
                            })
                        });
                        match result {
                            Ok(checked) => extras.tb1_booking = Some(checked),
                            Err(e) if e.kind() == std::io::ErrorKind::InvalidData => return Ok(refused(e.to_string())),
                            Err(_) => return Err(missing()),
                        }
                    }
                }
            }
            if let Some(policy) = extras.exec_schedule_policy {
                use kaspa_consensus_core::palw_state_v2::exec_carrier::control::is_control;
                use kaspa_consensus_core::palw_state_v2::exec_carrier::LookupError;
                let native = self.exec_carrier_source.get().ok_or(PalwLocalTransitionFaultV1::Context(
                    kaspa_consensus_core::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable))?;
                extras.exec_carrier = Some((|| {
                    let receipt = if let Some(input) = template_state.as_ref() {
                        native.candidate(selected_parent, selected_parent, input.candidate, &policy)?
                    } else {
                        native.resolve(&point, &policy)?
                    };
                    if receipt.inclusion_window().rate_clock_ms != self.exec_rate_clock_ms(selected_parent,&policy)? {
                        return Err(LookupError::Invalid("carrier clock differs from selected candidate parent"));
                    }
                    Ok(receipt)
                })());
                if let Some(Ok(carrier)) = extras.exec_carrier.as_mut() {
                    let funding = selected_parent_utxo_view.compose(&ctx.mergeset_diff);
                    let mut remaining = policy.max_plan_entries;
                    for group in &ctx.mergeset_acceptance_data {
                        if remaining == 0 { break; }
                        if group.accepted_transactions.iter().all(|e| e.index_within_block == 0) { continue; }
                        let body = self.qf1_source_transactions(group.block_hash).map_err(|_| PalwLocalTransitionFaultV1::Context(
                            kaspa_consensus_core::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable))?;
                        for entry in &group.accepted_transactions {
                            if remaining == 0 { break; }
                            let tx = body.get(entry.index_within_block as usize).filter(|tx| tx.id() == entry.transaction_id)
                                .ok_or(PalwLocalTransitionFaultV1::Context(kaspa_consensus_core::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::StoreUnreadable))?;
                            if !is_control(tx) {continue;}
                            let paid = ctx.palw_v2_rent_available_fees.get(&entry.transaction_id).copied().unwrap_or(0);
                            if paid == 0 {continue;}
                            remaining -= 1;
                            self.with_carrier_history(state, |history| carrier.admit_paid_control(history, &point, state, &policy,
                                tx, paid, extras.current_protocol_cut, |outpoint| funding.get(outpoint).map(|u| u.amount)))
                                .map_err(|_| PalwLocalTransitionFaultV1::Context(kaspa_consensus_core::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable))?;
                        }
                    }
                }
            }
            if let Some(policy) = extras.exec_schedule_policy
                && state.can_record_schedule_history(&policy).map_err(|_| PalwLocalTransitionFaultV1::Context(
                    kaspa_consensus_core::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable))? {
                let captured = kaspa_consensus_core::palw_state_v2::exec_carrier::history::capture(
                    &ctx.mergeset_acceptance_data, policy.history_bytes_per_block,
                    |hash| self.qf1_source_transactions(hash).map_err(std::io::Error::other),
                ).map_err(|_| PalwLocalTransitionFaultV1::Context(
                    kaspa_consensus_core::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable))?;
                extras.schedule_acceptance = Some(captured);
                extras.schedule_checkpoints = self.capture_schedule_checkpoints_with_candidate_v1(state, ctx.selected_parent(), current, header.blue_score,
                    &policy, extras.exec_carrier.as_ref().and_then(|r| r.as_ref().ok()),
                    template_state.as_ref().map(|input| (input.candidate, &*ctx.ghostdag_data)))
                    .map_err(|_| PalwLocalTransitionFaultV1::Context(
                        kaspa_consensus_core::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable))?;
                // The designated anchor may precede the first active carrier. Import its
                // original acceptance coordinates only on descendants of that anchor.
                if !state.has_schedule_anchor(policy.plan_anchor) {
                    let unavailable = || PalwLocalTransitionFaultV1::Context(
                        kaspa_consensus_core::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable);
                    let from_parent = policy.plan_anchor != current && self.headers_store.has(policy.plan_anchor).map_err(|_| unavailable())?
                        && self.reachability_service.try_is_chain_ancestor_of(policy.plan_anchor, ctx.selected_parent()).map_err(|_| unavailable())?;
                    if current == policy.plan_anchor || from_parent {
                        let historical;
                        let accepted = if current == policy.plan_anchor { &ctx.mergeset_acceptance_data } else {
                            historical = self.acceptance_data_store.get(policy.plan_anchor).map_err(|_| unavailable())?;
                            historical.as_ref()
                        };
                        let stock = policy.plan_history_limit().ok_or_else(unavailable)?;
                        extras.schedule_plan_acceptance = Some(kaspa_consensus_core::palw_state_v2::exec_carrier::history::capture_plan(
                            accepted, if policy.plan_anchor == current && producer { header.blue_score }
                                else { self.headers_store.get_blue_score(policy.plan_anchor).map_err(|_| unavailable())? },
                            stock, |hash| self.qf1_source_transactions(hash).map_err(std::io::Error::other),
                        ).map_err(|_| unavailable())?);
                    }
                }
            }
            if extras.bmr1_policy.is_some() && !projecting {
                let transactions = if let Some(input) = template_state.as_ref() {
                    input.candidate.transactions.clone()
                } else {
                    self.block_transactions_store.get(header.hash)
                        .map_err(|_| PalwLocalTransitionFaultV1::Context(kaspa_consensus_core::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable))?
                };
                bmr1_candidate_body = Some(transactions.clone());
                let block = kaspa_consensus_core::block::Block::from_arcs(header.clone(), transactions);
                if let Some((claim, coordinate)) = state.qf1_original_material_turn_at(point.daa_score)
                    && block.transactions.len() == 1 && block.transactions[0].is_coinbase()
                    && kaspa_consensus_core::coinbase::coinbase_payload_extra_data(&block.transactions[0].payload)
                        .is_some_and(|extra| extra.is_empty()) {
                    extras.qf1_empty_service_block = Some(block.hash());
                    if let Some(funding) = state.qf1_supplier_funding(claim)
                        && let Some((_, supplier, _)) = state.qf1_material_request_supplier(claim, coordinate)
                        && funding.total_fee().zip(state.qf1_supplier_remaining_fee(claim)).is_some_and(|(fee, left)| fee <= left) {
                        let view = selected_parent_utxo_view.compose(&ctx.mergeset_diff);
                        extras.qf1_service_input_values = funding.available(&self.native_redemption_params_v33, state, supplier, |input| view.get(input))
                            .map(|amounts| (block.hash(), amounts));
                    }
                }
                extras.bmr1_funding = kaspa_consensus_core::palw_bmr1_consent::original_funding(state, &block);
                extras.bmr1_finder = kaspa_consensus_core::palw_bmr1_consent::FinderOpening::from_block(&block);
                (extras.bmr1_execution, extras.g14_consent, extras.bmr1_evidence) =
                    kaspa_consensus_core::palw_bmr1_consent::candidate_inputs(state, &block);
            }
            extras.private_moe2_exec_close = exec_close;
            extras.gc2_dealer_activation = gc2_activation;
            extras.gc2_dealer_funding = gc2_funding;
            extras.gc2_dealer_plan = gc2_plan;
            extras.gc2_dealer_stage = gc2_stage;
            extras.gc2_dealer_stage_transfer = gc2_stage_transfer;
            extras.gc2_idle_source=gc2_idle_source;
            extras.gc2_dealer_stage_debits.clone_from(&ctx.gc2_stage_debits);
            extras.fast_job_original_debits.clone_from(&ctx.fast_job_debits);
            extras.minimal_review_fee_debits.clone_from(&ctx.review_fee_debits);
            extras.gc2_panel_enrollments = gc2_panel_enrollments;
            extras.gc2_selected_frames=gc2_selected_frames;
            extras.pq_authority_carriers.clone_from(&ctx.pq_authority_carriers);
            extras.external_locks.clone_from(&ctx.external_locks);
            extras.external_payouts.clone_from(&ctx.external_payouts);
            extras.batch_protected_before = ctx.batch_protected_before;
            extras.batch_auction = self.native_redemption_params_v33.palw_batch_auction.filter(|p|point.daa_score>=p.activation_daa);
            extras.private_moe3_orders.clone_from(&ctx.private_moe3_orders);
            extras.private_model_burns.clone_from(&ctx.private_model_burns);
            if kaspa_consensus_core::palw_state_v2::included_replay::protected_bound_panel_present_v1(state) {
                let draws = kaspa_consensus_core::palw_state_v2::included_replay::protected_draws_for_point_v1(state, &point);
                let mut approvals = Vec::new();
                let mut ordinal = 0u32;
                let replay_unavailable = |why| NativeCoverageV1::unsupported::<Self>("protected full-replay acceptance history", why);
                for mergeset in ctx.mergeset_acceptance_data.iter() {
                    if mergeset.accepted_transactions.is_empty() {
                        continue;
                    }
                    // An incomplete local store cannot turn an accepted
                    // approval into absence or renumber later carriers.
                    let block_txs = self
                        .block_transactions_store
                        .get(mergeset.block_hash)
                        .map_err(|_| replay_unavailable("accepted carrier block unavailable"))?;
                    for entry in &mergeset.accepted_transactions {
                        let tx = block_txs
                            .get(entry.index_within_block as usize)
                            .ok_or_else(|| replay_unavailable("accepted carrier index unavailable"))?;
                        if tx.id() != entry.transaction_id {
                            return Err(replay_unavailable("accepted carrier transaction id mismatch").into());
                        }
                        if let Some(approval) = kaspa_consensus_core::palw_state_v2::included_replay::included_replay_approval_v1(
                            state,
                            &point,
                            &draws,
                            mergeset.block_hash,
                            tx.id(),
                            ordinal,
                            &tx.payload,
                        ) {
                            approvals.push(approval);
                        }
                        ordinal = ordinal.checked_add(1).ok_or_else(|| replay_unavailable("accepted carrier ordinal overflow"))?;
                    }
                }
                if !draws.is_empty() {
                    extras.public_draws = draws;
                }
                if !approvals.is_empty() {
                    extras.public_replay_approvals = approvals;
                }
            }
            extras.history_custody_pledges = history_custody_pledges;
            extras.tir_public_originals = tir_public_originals;
            extras.tir_funded_originals = tir_funded_originals;
            extras.batch_court_carriers_v1 = accepted_batch;
            extras.tokenizer_registration_carriers_v1 = tokenizer.accepted;
            extras.tokenizer_registration_expected_fees_v1 = tokenizer.fees;
            extras.carrier_input_spends = carrier_input_spends;
            extras.public_original_bindings = public_original_bindings;
            extras.producer_custody_delegations = producer_custody_delegations;
            if state_params.exec_v2_active_at(point.daa_score) || state_params.monetary_material_at_v1(point.daa_score).is_some() {
                if attempt.is_some()
                    && let Ok(bytes) = borsh::to_vec(header.as_ref())
                {
                    extras.exec_v2_origin_headers.insert(current, bytes);
                }
                for owned in &merged_owned {
                    if let PalwMergedOwnedWorkV1::Attempt(source, _, _, _, _, origin_header) = owned
                        && let Ok(bytes) = borsh::to_vec(origin_header.as_ref())
                    {
                        extras.exec_v2_origin_headers.insert(*source, bytes);
                    }
                }
            }
            if projecting {
                let projection = manifest.as_mut().and_then(|input| input.projected_evm_actions.take()).ok_or_else(|| {
                    kaspa_consensus_core::palw_native_resource_v1::NativeCoverageV1::unsupported::<Self>(
                        "Manifest fee projection",
                        "disposable EVM market projection is absent",
                    )
                })?;
                extras.evm_actions = projection.actions;
                extras.pq_vacant_addresses = projection.vacant;
            } else if let Some(input) = template_state.as_mut() {
                let projection = input.evm_actions.take().ok_or_else(|| {
                    NativeCoverageV1::unsupported::<Self>("producer full fold", "complete EVM projection is absent")
                })?;
                extras.evm_actions = projection.actions;
                extras.pq_vacant_addresses = projection.vacant;
            } else if let Some(staged) = ctx.evm_staged.as_ref() {
                extras.evm_actions = staged.result.market_actions.clone();
                extras.pq_vacant_addresses = pq_enrollment::requested(ctx, state);
                if !extras.pq_vacant_addresses.is_empty() {
                    pq_enrollment::exclude_accounts(&mut extras.pq_vacant_addresses, &staged.snapshot);
                    for claim in &staged.result.applied_deposit_claims { extras.pq_vacant_addresses.remove(&claim.evm_address.as_bytes()); }
                    let diff = staged.state_diff.as_ref().filter(|d| d.block == current && d.parent == selected_parent)
                        .ok_or_else(|| NativeCoverageV1::unsupported::<Self>("PQ enrollment", "missing exact EVM account diff"))?;
                    for change in &diff.account_changes {
                        if change.before.is_some() { extras.pq_vacant_addresses.remove(&change.address.as_bytes()); }
                    }
                }
            }
            if !extras.pq_vacant_addresses.is_empty() {
                self.exclude_pq_deposits(&mut extras.pq_vacant_addresses, selected_parent_utxo_view, &ctx.mergeset_diff)?;
            }
            // P-B1: what the filter above refused and owes back. Empty
            // below `palw_audit_2026_09_23`, and the fold checks again.
            extras.carrier_market_refunds = carrier_refunds;
            // ADR-0125: the permits this block accepted, as decided above.
            if let Some(verdicts) = ctx.palw_round_verdicts.as_ref() {
                extras.round_permit_uses = verdicts.uses.clone();
                extras.merged_exec_carriers = verdicts.scheduled.clone();
            }
            extras.round_fee_incomes = ctx.palw_round_fee_incomes.clone();
            // G14 lane escrow-rfc08: the qualified escrow spends UTXO acceptance admitted, settled by the fold
            // in this block's rooted delta (committed with the UTXO diff in one WriteBatch).
            extras.funded_escrow_settlements = ctx.palw_escrow_settlements.clone();
            // Raw op12 still derives settlement at the executed prefix.
            // Compare that outcome with what UTXO acceptance debited.
            extras.assignment_settlements = std::mem::take(&mut ctx.palw_assignment_settlements);
            extras.positive_assignment_actions = assignment_raw_schedule;
            extras.positive_decision_histories = histories;
            // RFC-0008 v2: and the EXEC blocks this block's anchor covered — the slice carriers (each
            // re-judged by the fold against its own running state) and the covered set itself.
            if let Some(resolved) = exec_resolved {
                let (anchor, slices) = self.palw_exec_v2_fold_inputs(resolved, point.daa_score);
                extras.exec_v2_anchor = Some(anchor);
                extras.exec_v2_covered = if extras.exec_schedule_policy.is_some() {
                    let permitted: std::collections::BTreeSet<_> = extras.merged_exec_carriers.iter()
                        .filter(|c| c.spend().is_some_and(|s| s.purpose == kaspa_consensus_core::palw_unified_carrier_and_eligibility_v1::schedule::ExecPurpose::Slice))
                        .map(|c| c.block()).collect();
                    slices.into_iter().filter(|s| permitted.contains(&s.carrier)).collect()
                } else { slices };
            }
            // ADR-0152 v3.1 J-1: the anchor this block's own attempt answers.
            extras.own_job_anchor = own_job_anchor;
            // **ADR-0165 / ADR-0125 semantic amendment: the genuine reds of this block's mergeset** — the floor state machine reads a merged
            // attempt's colour from them (a RED REAL attempt never extends a Probe or Normal).
            merged_view = ctx.ghostdag_data.classify_palw_mergeset_v1(|member| self.ghostdag_manager.is_round_block(member));
            extras.merged_reds = merged_view.genuine_reds().iter().copied().collect();
            // **Lane PA (`palw_audit_1004_v1`, RF-3 / P-F5): the beacon** a draw reads in place of this block's own hash.
            extras.audit_1004_draw_seed_source =
                self.palw_audit_1004_draw_seed_source(ctx.selected_parent(), point.daa_score);
            attached_manifest = selected_manifest
                .take()
                .map(|selected| selected.attach_inputs_v3(state.state_root(), &point, &mut extras, !projecting))
                .transpose()?;
            extras
        })?;
        // A protected original must be rechecked against the complete
        // basis that the authoritative fold below will use: actual own
        // and merged work, all accepted objects and the rebuilt extras.
        // This single pass checks the selected list. It is not a fixed-
        // point selector: a mismatch must never silently become approval.
        if manifest.is_some() || transition_extras.tir_funded_originals.values().any(|pair| pair.public_companion_v3().is_some()) {
            use kaspa_consensus_core::palw_state_v2::{
                PalwOrderedReplayBudgetV1, PalwOrderedReplayLimitsV1, PalwOrderedReplayRulesV1,
            };
            let unavailable = |why| NativeCoverageV1::unsupported::<Self>("protected original ordered admission", why);
            let ledger =
                protected_physical_v3.ok_or_else(|| unavailable("accepted protected original has no physical candidate ledger"))?;
            let candidate_visits = ledger
                .event_count_v3()
                .checked_add(transition_extras.positive_assignment_actions.len())
                .and_then(|count| u64::try_from(count).ok())
                .ok_or_else(|| unavailable("physical replay visit count overflow"))?;
            // Only the legacy single-pass lane constructs a local budget.
            // Manifest callers retain one allowance across every candidate.
            let mut legacy_replay_budget = if manifest.is_none() {
                Some(
                    PalwOrderedReplayBudgetV1::new_v1(
                        state,
                        state_params,
                        point,
                        PalwOrderedReplayRulesV1 {
                            unavailable_abstains: self.palw_unavailable_abstains_at(point.daa_score),
                            capability_bound: self.palw_capability_bound_at(point.daa_score),
                            uncertified_weightless: self.palw_uncertified_weightless_at(point.daa_score),
                            da_court: self.palw_da_court_at(point.daa_score),
                        },
                        PalwOrderedReplayLimitsV1 { passes: 1, candidate_visits },
                    )
                    .map_err(|why| match why {
                        kaspa_consensus_core::palw_state_v2::PalwStateV2Error::NativeResource(why) => {
                            PalwLocalTransitionFaultV1::Resource(why)
                        }
                        kaspa_consensus_core::palw_state_v2::PalwStateV2Error::NativeContextUnavailable(why) => {
                            PalwLocalTransitionFaultV1::Context(why)
                        }
                        _ => unavailable("physical replay budget cannot bind the accepting point").into(),
                    })?,
                )
            } else {
                None
            };
            // Re-decode from the same verified acceptance data and real fee
            // handoffs. Leased answers/prefix dependencies are not cloned
            // without their native ownership or borrowed from another tx.
            let (replay_carried, _, _) = self.palw_v2_objects_of_block(
                &ctx.mergeset_acceptance_data,
                state,
                current,
                header.daa_score,
                &ctx.palw_v2_accepted_tx_fees,
                &ctx.palw_v2_rent_available_fees,
                &ctx.palw_batch_handoffs_v1,
                &ctx.palw_tokenizer_handoffs_v1,
                &ctx.palw_tfp1_history_seeds_v1,
            )?;
            let (replayed, projected) =
                tokenizer_registration_v1::with_prefix_scope_v1(tokenizer_prefix, || -> Result<_, PalwLocalTransitionFaultV1> {
                    if let Some(input) = manifest.as_mut() {
                        let selected = attached_manifest.as_ref().ok_or_else(|| unavailable("Manifest selection lost its owner"))?;
                        match input.mode {
                            NativeManifestCandidateModeV3::ProjectFees | NativeManifestCandidateModeV3::ProjectTemplateFees => {
                                let (next, fees) = self.palw_project_observed_manifest_fees_v3(
                                    input.replay_budget,
                                    state,
                                    state_params,
                                    &point,
                                    &objects,
                                    work,
                                    &merged_refs,
                                    own_execution_key,
                                    &transition_extras,
                                    selected,
                                    ledger,
                                    replay_carried,
                                    own_attempt_class,
                                    &mut *input.quote,
                                )?;
                                Ok((next, Some(fees)))
                            }
                            NativeManifestCandidateModeV3::Strict => {
                                selected.check_actual_projection_v3(
                                    ctx.palw_manifest_requests_v3
                                        .as_ref()
                                        .ok_or_else(|| unavailable("actual Manifest collection is absent"))?,
                                    &transition_extras,
                                )?;
                                let preparation = selected.replay_preparation_v3(&mut *input.quote);
                                let next = self.palw_recheck_observed_prefix_v3(
                                    input.replay_budget,
                                    state,
                                    state_params,
                                    &point,
                                    &objects,
                                    work,
                                    &merged_refs,
                                    own_execution_key,
                                    &transition_extras,
                                    ledger,
                                    replay_carried,
                                    own_attempt_class,
                                    Some(preparation),
                                )?;
                                Ok((next, None))
                            }
                        }
                    } else {
                        let next = self.palw_recheck_observed_prefix_v3(
                            legacy_replay_budget.as_mut().expect("legacy replay has its one-pass budget"),
                            state,
                            state_params,
                            &point,
                            &objects,
                            work,
                            &merged_refs,
                            own_execution_key,
                            &transition_extras,
                            ledger,
                            replay_carried,
                            own_attempt_class,
                            None,
                        )?;
                        Ok((next, None))
                    }
                })?;
            let replay_bootstrap = self.palw_bootstrap_activation.filter(|fence| fence.is_active(point.daa_score)).map(|_| &*replayed);
            let replay_admission = self.palw_resolve_own_attempt_v2(&header, state, state_params, &point, replay_bootstrap)?;
            if replay_admission != own_attempt_admission {
                return Err(unavailable("own work changed under the complete accepted prefix; reselection required").into());
            }
            if let Some(fees) = projected {
                // Projection consumes a disposable candidate. The driver
                // must rebuild actual UTXO acceptance before strict preparation;
                // it must not reuse the consumed raw settlement/handoff inputs.
                let relay = projected_relay.ok_or_else(|| unavailable("joint projection lost its selected relay plan"))?;
                if !relay.matches_projection_v3(&fees.relay) {
                    return Err(unavailable("complete prefix changed relay fees; fresh joint selection required").into());
                }
                let manifest_matches = ctx
                    .palw_manifest_requests_v3
                    .as_ref()
                    .ok_or_else(|| unavailable("projection lost actual Manifest collection"))?
                    .check_selected_projection_v3(&fees.manifest)
                    .is_ok();
                let relay_matches = transition_extras.positive_assignment_actions.iter().all(|scheduled| {
                    let observed = scheduled.action.relay_carrier_fees_v2();
                    match fees.relay.get(&scheduled.action.transaction().id()) {
                        Some(projected) => observed == Some(*projected),
                        None => observed.is_none_or(|fee| fee.relay_charge() == 0),
                    }
                });
                // Fee projection returns before the authoritative fold. Only
                // report actual preparation refusals, never a synthetic verdict.
                WorkRefusalLog { producer, projecting, parent: selected_parent, point: &point, view: &merged_view }.visit(
                    &merged_preskips,
                    &[],
                    &[],
                    |line| {
                        info!("{line}");
                    },
                );
                return Ok(PalwCandidateResultV3::Projected {
                    fees: fees.manifest,
                    relay,
                    fees_match_actual: manifest_matches && relay_matches,
                });
            }
            if let Some(selected) = attached_manifest.as_ref() {
                // The complete strict prefix above has checked the fresh map,
                // including current authority at every physical position.
                let pass = ctx
                    .palw_manifest_requests_v3
                    .as_mut()
                    .ok_or_else(|| unavailable("strict replay lost actual Manifest collection"))?;
                selected.reconcile_actual_fees_v3(pass, &transition_extras)?;
                // A mature source debit is part of this candidate's final UTXO set.
                // Validate transaction/coinbase rules now, then compare commitments
                // after the authoritative post-Court maturity transition below.
                let validation = if let Some(input) = template_state.as_ref() {
                    self.verify_expected_utxo_rules_from_body_v1(
                        ctx,
                        selected_parent_utxo_view,
                        selected_parent_bond_view,
                        header,
                        Some(state),
                        &input.candidate.transactions,
                        input.non_daa,
                    )
                } else if self.native_redemption_params_v33.isolated_maturity_rules_at(point.daa_score).is_some() {
                    self.verify_expected_utxo_rules_with_parent_v3(
                        ctx,
                        selected_parent_utxo_view,
                        selected_parent_bond_view,
                        header,
                        Some(state),
                    )
                } else {
                    self.verify_expected_utxo_state_with_parent_v3(
                        ctx,
                        selected_parent_utxo_view,
                        selected_parent_bond_view,
                        header,
                        Some(state),
                    )
                };
                match validation {
                    Ok(()) => {}
                    Err(RuleError::ConsensusExiting) => return Err(PalwLocalTransitionFaultV1::Shutdown),
                    Err(RuleError::LocalNativeCapacityUnavailable(why)) => return Err(why.into()),
                    Err(RuleError::LocalNativeStateContextUnavailable(why)) => return Err(PalwLocalTransitionFaultV1::Context(why)),
                    Err(why) => return Ok(PalwCandidateResultV3::Refused { stage: "UTXO", why: why.to_string() }),
                }
            }
            // Rehearsal owns no persistent delta. Only the successful
            // authoritative fold below may publish state and UTXO effects.
        }
        if transition_extras.batch_protected_before != ctx.batch_protected_before
            || transition_extras.pq_authority_carriers != ctx.pq_authority_carriers
            || transition_extras.private_model_burns != ctx.private_model_burns
            || transition_extras.external_locks != ctx.external_locks
            || transition_extras.external_payouts != ctx.external_payouts
            || transition_extras.private_moe3_orders != ctx.private_moe3_orders
        {
            return Err(NativeCoverageV1::unsupported::<Self>("model burn", "UTXO replay changed accepted governance charges").into());
        }
        let moe3 = if projecting {
            None
        } else {
            let award = if let Some(input) = template_state.as_ref() {
                self.prepare_moe3_award_from_body_v1(ctx, state, header, merged_non_daa, &input.candidate.transactions)
            } else {
                self.prepare_moe3_award(ctx, state, header, merged_non_daa)
            };
            match award {
                Ok(award) => award,
                Err(RuleError::ConsensusExiting) => return Err(PalwLocalTransitionFaultV1::Shutdown),
                Err(RuleError::LocalNativeCapacityUnavailable(e)) => return Err(e.into()),
                Err(RuleError::LocalNativeStateContextUnavailable(e)) => return Err(PalwLocalTransitionFaultV1::Context(e)),
                Err(e) => return Ok(PalwCandidateResultV3::Refused { stage: "MOE3", why: e.to_string() }),
            }
        };
        // This is the same strict pass for a producer's unsaved body and a
        // stored block. Fee projections must never authorize a ledger update.
        let t12_enrollment = if projecting {
            None
        } else if let Some(rule) =
            kaspa_consensus_core::palw_state_v2::t12_expired::native_enrollment(&self.native_redemption_params_v33, point.daa_score)
        {
            use kaspa_consensus_core::{
                block::Block, palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable,
                palw_state_v2::t12_expired::EnrollmentFault,
            };
            let stored;
            let candidate = if let Some(input) = template_state.as_ref() {
                input.candidate
            } else {
                let body = self
                    .block_transactions_store
                    .get(header.hash)
                    .map_err(|_| PalwLocalTransitionFaultV1::Context(HistoryUnavailable))?;
                stored = Block::from_arcs(header.clone(), body);
                &stored
            };
            let funding = selected_parent_utxo_view.compose(&ctx.mergeset_diff);
            match self.with_carrier_history(state, |history| {
                rule.verify(
                    history,
                    &self.native_redemption_params_v33,
                    state,
                    selected_parent,
                    &point,
                    candidate,
                    &transition_extras,
                    &funding,
                )
            }) {
                Ok(checked) => checked,
                Err(EnrollmentFault::Context(c)) => return Err(PalwLocalTransitionFaultV1::Context(c)),
                Err(EnrollmentFault::Resource(r)) => return Err(PalwLocalTransitionFaultV1::Resource(r)),
                Err(EnrollmentFault::Refused) => {
                    return Ok(PalwCandidateResultV3::Refused {
                        stage: "TB1 T12 enrollment",
                        why: "invalid recovery carrier or selected history".into(),
                    });
                }
            }
        } else {
            None
        };
        let private_qf1_court = if let Some(checked) = t12_enrollment {
            if moe3.is_some() || exec_receipt.is_some() {
                return Ok(PalwCandidateResultV3::Refused { stage: "TB1 T12 enrollment", why: "conflicting terminal update".into() });
            }
            Some(kaspa_consensus_core::palw_state_v2::Qf1TerminalUpdate::T12Enrollment(checked))
        } else if projecting {
            None
        } else if let Some(award) = moe3 {
            if exec_receipt.is_some() {
                return Ok(PalwCandidateResultV3::Refused { stage: "MOE3", why: "conflicting EXEC close".into() });
            }
            Some(kaspa_consensus_core::palw_state_v2::Qf1TerminalUpdate::Moe3Award(Box::new(award)))
        } else if let Some((receipt, roots, hex64)) = exec_receipt {
            let role_policy = self
                .native_redemption_params_v33
                .palw_t12_g14_roles
                .filter(|stage| header.daa_score >= stage.activation_daa)
                .map(|stage| stage.policy);
            Some(kaspa_consensus_core::palw_state_v2::Qf1TerminalUpdate::ExecClose(receipt, roots, hex64, role_policy))
        } else {
            let funding = selected_parent_utxo_view.compose(&ctx.mergeset_diff);
            if let Some(input) = template_state.as_ref() {
                self.prepare_private_qf1_court_from_block_v1(input.candidate, selected_parent, state, &funding)?
            } else {
                self.prepare_private_qf1_court(header, selected_parent, state, &funding)?
            }
        };
        if state.gc2_known_conditional_slots()
            && let Some(update) = private_qf1_court.as_ref()
            && matches!(
                update,
                kaspa_consensus_core::palw_state_v2::Qf1TerminalUpdate::Original(_)
                    | kaspa_consensus_core::palw_state_v2::Qf1TerminalUpdate::PanelApproval(_)
            )
        {
            let missing = || {
                PalwLocalTransitionFaultV1::Context(
                    kaspa_consensus_core::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable,
                )
            };
            let candidate = if let Some(input) = template_state.as_ref() {
                input.candidate.clone()
            } else {
                kaspa_consensus_core::block::Block::from_arcs(
                    header.clone(),
                    self.block_transactions_store.get(current).map_err(|_| missing())?,
                )
            };
            let input_view = selected_parent_utxo_view.compose(&ctx.mergeset_diff);
            match state.gc2_conditional_claim_proof(&self.native_redemption_params_v33, update, &candidate, |o| input_view.get(o)) {
                Ok(proof) => transition_extras.set_gc2_claim_quota(proof),
                Err(error) if matches!(error.kind(), std::io::ErrorKind::InvalidData | std::io::ErrorKind::InvalidInput) => {
                    return Ok(PalwCandidateResultV3::Refused { stage: "GC2 conditional Claim", why: error.to_string() });
                }
                Err(_) => return Err(missing()),
            }
        }
        if let Some(kaspa_consensus_core::palw_state_v2::Qf1TerminalUpdate::Original(admission)) = private_qf1_court.as_ref()
            && admission.has_fast_cycle_contract()
        {
            let missing = || {
                PalwLocalTransitionFaultV1::Context(
                    kaspa_consensus_core::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable,
                )
            };
            let candidate = if let Some(input) = template_state.as_ref() {
                input.candidate.clone()
            } else {
                kaspa_consensus_core::block::Block::from_arcs(
                    header.clone(),
                    self.block_transactions_store.get(current).map_err(|_| missing())?,
                )
            };
            let mut carriers = candidate.transactions.iter().skip(1).filter(|tx| {
                tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE
                    && tx.payload.starts_with(kaspa_consensus_core::palw_tb1::qf1_original_carrier::TAG)
            });
            let Some(tx) = carriers.next() else {
                return Ok(PalwCandidateResultV3::Refused {
                    stage: "Fast Original funding",
                    why: "missing native Original carrier".into(),
                });
            };
            if carriers.next().is_some() {
                return Ok(PalwCandidateResultV3::Refused {
                    stage: "Fast Original funding",
                    why: "ambiguous native Original carrier".into(),
                });
            }
            let view = selected_parent_utxo_view.compose(&ctx.mergeset_diff);
            let Some(inputs) = tx.inputs.iter().map(|input| view.get(&input.previous_outpoint)).collect::<Option<Vec<_>>>() else {
                return Ok(PalwCandidateResultV3::Refused {
                    stage: "Fast Original funding",
                    why: "reserved fee input unavailable".into(),
                });
            };
            let proof = self.with_carrier_history(state, |native| {
                kaspa_consensus_core::palw_state_v2::fast_jobs::funding::prepare_original_payment(
                    &self.native_redemption_params_v33,
                    native,
                    state,
                    &point,
                    &candidate,
                    admission,
                    &PopulatedTransaction::new(tx, inputs),
                )
            });
            match proof {
                Ok(Some(proof)) => transition_extras.set_fast_job_original_proposal(proof),
                Ok(None) => {
                    return Ok(PalwCandidateResultV3::Refused {
                        stage: "Fast Original funding",
                        why: "no accepted fee authority for Original".into(),
                    });
                }
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::InvalidInput | std::io::ErrorKind::InvalidData | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    return Ok(PalwCandidateResultV3::Refused { stage: "Fast Original funding", why: error.to_string() });
                }
                Err(_) => return Err(missing()),
            }
        }
        // The opening signs the parent's still-backed lots. A mergeset spend
        // accepted before this case leaves no matching funding to freeze.
        if let (Some(policy), Some(update)) = (transition_extras.bmr1_policy, private_qf1_court.as_ref()) {
            let view = selected_parent_utxo_view.compose(&ctx.mergeset_diff);
            if let kaspa_consensus_core::palw_state_v2::Qf1TerminalUpdate::Original(original) = update
                && !original.supplier_funding_available(&self.native_redemption_params_v33, state, |point| {
                    if bmr1_candidate_body.as_ref()?.iter().any(|tx| tx.inputs.iter().any(|i| i.previous_outpoint == *point)) {
                        return None;
                    }
                    view.get(point)
                })
            {
                return Ok(PalwCandidateResultV3::Refused { stage: "QF1", why: "signed response pair is not funded".into() });
            }
            if !update.bmr1_funding_available(state, policy, transition_extras.bmr1_funding, transition_extras.g14_consent, |point| {
                let transactions = bmr1_candidate_body.as_ref()?;
                if transactions.iter().any(|tx| tx.inputs.iter().any(|input| input.previous_outpoint == *point)) {
                    return None;
                }
                view.get(point).map(|entry| entry.amount)
            }) {
                return Ok(PalwCandidateResultV3::Refused {
                    stage: "BMR1",
                    why: "responsibility has no unspent consented principal".into(),
                });
            }
        }
        if transition_extras.gc2_dealer_stage.is_some()
            && (transition_extras.gc2_dealer_plan.is_some()
                || transition_extras.gc2_dealer_activation.is_some()
                || transition_extras.gc2_dealer_funding.is_some()
                || private_qf1_court.is_some())
        {
            return Ok(PalwCandidateResultV3::Refused {
                stage: "GC2 public stage",
                why: "candidate contains conflicting primary markers".into(),
            });
        }
        if (transition_extras.gc2_dealer_funding.is_some() || transition_extras.gc2_dealer_plan.is_some())
            && private_qf1_court.is_some()
        {
            return Ok(PalwCandidateResultV3::Refused {
                stage: "GC2 dealer funding",
                why: "GC2 and legacy Court/TB1 share one marker".into(),
            });
        }
        let private_qf1_court = private_qf1_court.filter(|update| {
            if let kaspa_consensus_core::palw_state_v2::Qf1TerminalUpdate::RetirementReview(review) = update
                && let Some(model) = review.opening_model()
            {
                return !ctx.mergeset_diff.remove.keys().any(|key| state.bmr1_review_targets_funding(model, *key));
            }
            true
        });
        let live_case_cap = self
            .palw_positive_assignment_params_v2
            .as_ref()
            .and_then(|params| params.palw_positive_assignment_v2_at(point.daa_score))
            .map_or(0, |fence| fence.policy.live.global as usize);
        let mut load_positive_case = |case, result| {
            use kaspa_consensus_core::{
                palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable, palw_state_v2::PalwStateV2Error,
            };
            self.prepare_committed_case_history_v2(selected_parent, state, (case, Some(result)))
                .map_err(|error| match error {
                    positive_assignment_archive::NativeAssignmentArchiveErrorV2::Resource(why) => {
                        PalwStateV2Error::NativeResource(why)
                    }
                    _ => PalwStateV2Error::NativeContextUnavailable(HistoryUnavailable),
                })?
                .ok_or(PalwStateV2Error::NativeContextUnavailable(HistoryUnavailable))
        };
        // Publish observations only from the authoritative fold,
        // after every provisional admission replay has been dropped.
        let court_observation_guard =
            kaspa_consensus_core::palw_court_observation_v1::CourtObservationGuardV1::enter_candidate(current);
        let mut run_fold = |extras: &kaspa_consensus_core::palw_state_v2::PalwTransitionExtrasV1| {
            tokenizer_registration_v1::with_prefix_scope_v1(tokenizer_prefix, || {
                kaspa_consensus_core::palw_state_v2::apply_palw_transition_retained_v8(
                    state,
                    state_params,
                    self.palw_admission_params_v2.as_ref(),
                    &point,
                    &objects,
                    work,
                    &merged_refs,
                    own_execution_key,
                    self.palw_unavailable_abstains_at(point.daa_score),
                    self.palw_capability_bound_at(point.daa_score),
                    // ADR-0069 Decision 7, at this BLOCK's DAA. `false` on every
                    // shipped preset, where the fold is byte-identical.
                    self.palw_uncertified_weightless_at(point.daa_score),
                    self.palw_da_court_at(point.daa_score),
                    // ADR-0088 Decision 11 and ADR-0089 Decision 6, at this BLOCK's
                    // DAA: the fences, and the actions this block's EVM step queued.
                    extras,
                    kaspa_consensus_core::palw_state_v2::PositiveCaseReplayInputV2 {
                        selected_parent,
                        live_case_cap,
                        load: &mut load_positive_case,
                    },
                    None,
                    private_qf1_court.clone(),
                )
            })
        };
        let folded = run_fold(&transition_extras);
        let class_refusals = court_observation_guard.take_work_refusals();
        let outcome = folded.and_then(|(next, delta, skips, materials)| {
            self.apply_candidate_maturity_v1(next, delta, state, &point, &transition_extras, ctx, selected_parent_utxo_view)
                .map(|(next, delta)| (next, delta, skips, materials))
        });
        match outcome {
            Ok((next, delta, merged_skips, assignment_materials)) => {
                // A migrated journal must account for every payable subsidy, including
                // non-parent blue and red sources. Fees, previously funded payouts and
                // round blocks do not create a new source. Never trim a signed output.
                if !projecting {
                    let journal = match next.mdc24_new_issuance(state) {
                        Ok(value) => value,
                        Err(e) => return Ok(PalwCandidateResultV3::Refused { stage: "MDC-24", why: e.to_string() }),
                    };
                    if let Some(issued) = journal {
                        let annex = ctx.annex_fee_view();
                        let dag = annex.as_ref().unwrap_or(&ctx.ghostdag_data);
                        let gross = crate::processes::coinbase::CoinbaseManager::mdc24_subsidy_bound(
                            dag,
                            &ctx.mergeset_rewards,
                            merged_non_daa,
                            &self.palw_round_blocks_of(dag),
                            &ctx.palw_v2_unentitled_blues,
                            ctx.palw_v2_escrow_withheld,
                            &ctx.palw_v2_merged_escrow_withheld,
                        )?;
                        if gross != Some(issued) {
                            return Ok(PalwCandidateResultV3::Refused {
                                stage: "MDC-24",
                                why: "mergeset subsidy is duplicated, missing or differs from journalled issuance".into(),
                            });
                        }
                    }
                }
                let log_refusals = || {
                    WorkRefusalLog { producer, projecting, parent: selected_parent, point: &point, view: &merged_view }.visit(
                        &merged_preskips,
                        &merged_skips,
                        &class_refusals,
                        |line| {
                            info!("{line}");
                        },
                    );
                };
                if producer {
                    log_refusals();
                    // The owner observes only its disposable UTXO accumulator.
                    // Dropping these values cannot publish a PALW state, delta,
                    // case material, class carriage or Court observation.
                    drop((next, delta, merged_skips, assignment_materials));
                    drop(court_observation_guard);
                    return Ok(PalwCandidateResultV3::TemplateProjected);
                }
                if manifest.is_some()
                    && !projecting
                    && self.native_redemption_params_v33.isolated_maturity_rules_at(point.daa_score).is_some()
                {
                    match self.verify_expected_utxo_commitments_v3(ctx, header) {
                        Ok(()) => {}
                        Err(RuleError::ConsensusExiting) => return Err(PalwLocalTransitionFaultV1::Shutdown),
                        Err(RuleError::LocalNativeCapacityUnavailable(why)) => return Err(why.into()),
                        Err(RuleError::LocalNativeStateContextUnavailable(why)) => {
                            return Err(PalwLocalTransitionFaultV1::Context(why));
                        }
                        Err(why) => {
                            return Ok(PalwCandidateResultV3::Refused { stage: "UTXO maturity commitment", why: why.to_string() });
                        }
                    }
                }
                if !projecting {
                    if let Some(profile) = self.native_redemption_params_v33.isolated_gc2_profile_at(point.daa_score) {
                        let capacity = |why| NativeCoverageV1::unsupported::<Self>("minimal confirmed credit archive", why);
                        for entry in &delta.entries {
                            let Some(confirmed) = next
                                .minimal_confirmed_credit_change(entry, delta.point)
                                .map_err(|_| capacity("native confirmation changed after successful fold"))?
                            else {
                                continue;
                            };
                            let bytes = confirmed.frame_bytes().map_err(|_| capacity("confirmed envelope encoding failed"))?;
                            let frame = kaspa_consensus_core::palw_gc2::certificate::minimal::MinimalCertificateEnvelopeV1::read(
                                profile, &bytes,
                            )
                            .map_err(|_| capacity("confirmed envelope exceeds signed transport profile"))?;
                            let verified = frame
                                .authenticate(confirmed)
                                .map_err(|_| capacity("confirmed locator differs from its native source"))?;
                            let prepared = crate::model::stores::gc2_certificates::PreparedSelectedGc2Frame::from_verified(
                                profile,
                                confirmed.original_block(),
                                current,
                                &verified,
                            )
                            .map_err(|_| capacity("confirmed frame reservation unavailable"))?;
                            ctx.gc2_observed_frames
                                .try_reserve(1)
                                .map_err(|_| capacity("confirmed archive allocation unavailable"))?;
                            ctx.gc2_observed_frames.push(prepared);
                        }
                    }
                }
                let observation = court_observation_guard.finish().map(|outcomes| {
                    kaspa_consensus_core::palw_court_observation_v1::CommittedCourtObservationV1 {
                        block: current,
                        post_state_root: next.state_root(),
                        daa: point.daa_score,
                        outcomes,
                    }
                });
                log_refusals();
                // `palw_model_court_window`: a class registered past the fence commits its own court
                // window — say which, once per registration, so an operator (and the flag-day drill)
                // can read what every node derived. Empty below the fence.
                for entry in &delta.entries {
                    if let kaspa_consensus_core::palw_state_v2::PalwDeltaEntryV2::ClassCourtWindow {
                        key,
                        old: None,
                        new: Some(window),
                    } = entry
                    {
                        info!(
                            "PALW model court window: class {key} registered at DAA {} commits a {window}-DAA court window (the network window is {})",
                            point.daa_score,
                            state_params.window_court()
                        );
                    }
                }
                // **ADR-0165: the floor state moved** — one `[palw-floor-state]` line per chain block whose
                // fold changed it (idle/probe/normal, with the DAA and the numbers it is made of), so the
                // drill and an operator read the machine without a debugger. Empty below the fence.
                if let Some((from, to)) = kaspa_consensus_core::palw_real_share_v1::palw_floor_state_change_v1(&delta.entries) {
                    info!(
                        "{}",
                        kaspa_consensus_core::palw_real_share_v1::palw_floor_state_log_line_v1(&current, point.daa_score, &from, &to)
                    );
                }
                // The construction ticket moves with the state; no
                // post-construction reservation can authorize its clone.
                let next_root = next.state_root();
                // Launch blockers §8: say it out loud. A voided claim's
                // escrow is burned by don't-mint (Decision 10), and a
                // network whose panels never bind burns the whole worker
                // carve of every block while looking exactly like one that
                // pays it.
                let destroyed = kaspa_consensus_core::palw_state_v2::palw_escrow_destroyed_by_delta_v2(&delta);
                if destroyed > 0 {
                    warn!(
                        "PALW: block {current} voided claims holding {destroyed} sompi of escrowed worker reward; that value is destroyed, not paid (ADR-0042 Decision 10)"
                    );
                }
                let (delta, delta_lease) = delta.into_parts_v1();
                // Persist only declarations supported by this successful
                // full fold, together with its UTXO and PALW delta.
                let class_carriages =
                    class_carriage_commit_v1::prepare_v1(&objects, &delta, transition_extras.model_immutable_active)?;
                // Keep observed fee evidence even when no rows were written.
                let relay_carriers = transition_extras.into_assignment_actions_v2();
                Ok(PalwCandidateResultV3::Prepared(PreparedPalwCandidateV3 {
                    next,
                    observation,
                    staged: PalwUtxoCommitV2 {
                        root: next_root,
                        delta,
                        _native_delta_lease: delta_lease,
                        assignment_materials,
                        relay_carriers,
                        class_carriages,
                        genesis: None,
                    },
                }))
            }
            Err(kaspa_consensus_core::palw_state_v2::PalwStateV2Error::NativeResource(why)) => {
                return Err(why.into());
            }
            Err(kaspa_consensus_core::palw_state_v2::PalwStateV2Error::NativeContextUnavailable(why)) => {
                return Err(PalwLocalTransitionFaultV1::Context(why));
            }
            Err(palw_error) => {
                // An own class refusal ends the fold instead of producing a skip.
                let why = palw_error.to_string();
                if let kaspa_consensus_core::palw_state_v2::PalwStateV2Error::FrozenClass(class) = &palw_error
                    && class_refusals.iter().any(|row| row.source == current && row.class == *class)
                {
                    WorkRefusalLog { producer, projecting, parent: selected_parent, point: &point, view: &merged_view }.visit(
                        &[],
                        &[(current, why.clone())],
                        &class_refusals,
                        |line| {
                            info!("{line}");
                        },
                    );
                }
                Ok(PalwCandidateResultV3::Refused { stage: "state", why })
            }
        }
    }
}
