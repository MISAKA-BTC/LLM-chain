//! Prospective system work owned by the same disposable PALW/UTXO candidate.
//! This is a separately pinned bounded sweep, not a synthetic transaction fee.
use super::*;
use kaspa_consensus_core::palw_state_v2::moe3_award::gc2_confirmation::{Gc2ConfirmationOutcomeV1, Gc2ConfirmationRequestV1};
use kaspa_consensus_core::{
    palw_gc2::profile::MaturityRules,
    palw_native_resource_v1::{NativeChainStateV1, NativeStateDeltaV1},
    palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1,
    palw_state_v2::{
        PalwBlockContextV2, PalwChainStateV2, PalwStateV2Error, PalwTransitionExtrasV1, apply_moe3_maturity_retained_v1,
        moe3_award::{DeferredMaturityBudget, DeferredMaturityCharge, MAX_DEFERRED_AUTHORITY_READ_BYTES},
    },
};

fn budget(rules: MaturityRules) -> Result<DeferredMaturityBudget, PalwStateV2Error> {
    let bad = PalwStateV2Error::DeltaMismatch;
    Ok(DeferredMaturityBudget {
        max_original_depth: rules.max_original_depth,
        max_custody_bytes: rules.max_custody_bytes.try_into().map_err(|_| bad("maturity custody limit does not fit this host"))?,
        max_progress_bytes: rules.max_progress_bytes.try_into().map_err(|_| bad("maturity progress limit does not fit this host"))?,
    })
}

fn public_authority_read_bytes(extras: &PalwTransitionExtrasV1) -> Result<u64, PalwStateV2Error> {
    let bad = PalwStateV2Error::DeltaMismatch;
    let bytes = extras
        .gc2_protocol_profile
        .and_then(|profile| profile.public_activation())
        .map(|activation| borsh::object_length(&activation))
        .transpose()
        .map_err(|_| bad("invalid public maturity authority size"))?
        .unwrap_or(0);
    if bytes > kaspa_consensus_core::palw_gc2::public_activation::MAX_BYTES {
        return Err(bad("public maturity authority exceeds its configured bound"));
    }
    u64::try_from(bytes).map_err(|_| bad("public maturity authority size overflows"))
}

fn check_charge(rules: MaturityRules, charge: DeferredMaturityCharge, public_authority_bytes: u64) -> Result<(), PalwStateV2Error> {
    let bad = PalwStateV2Error::DeltaMismatch;
    let visits =
        rules.max_original_depth.checked_mul(2).and_then(|n| n.checked_add(1)).ok_or(bad("maturity visit limit overflows"))?;
    // Per view, eleven custody rows are bounded by C, and the loss total is
    // a canonical 16-byte u128. GC2 adds one 128-byte (Claim, work) owner.
    // Since every admitted C >= 5,921, 11*C + 16 + 128 <= 12*C. Thus both
    // views and the six bounded authority rows fit the original ceiling.
    // Only an explicitly configured public contract adds its actual row bytes.
    let custody = rules
        .max_custody_bytes
        .checked_mul(24)
        .and_then(|n| n.checked_add(MAX_DEFERRED_AUTHORITY_READ_BYTES.checked_add(public_authority_bytes)?.checked_mul(2)?))
        .ok_or(bad("maturity read limit overflows"))?;
    let progress = rules.max_progress_bytes.checked_mul(2).ok_or(bad("maturity progress read limit overflows"))?;
    if u64::try_from(charge.anchor_visits).ok().is_none_or(|n| n > visits)
        || u64::try_from(charge.custody_bytes).ok().is_none_or(|n| n > custody)
        || u64::try_from(charge.progress_read_bytes).ok().is_none_or(|n| n > progress)
        || u64::try_from(charge.progress_write_bytes).ok().is_none_or(|n| n > rules.max_progress_bytes)
    {
        return Err(bad("maturity work exceeds its independently pinned system budget"));
    }
    Ok(())
}

impl VirtualStateProcessor {
    pub(super) fn selected_confirmation_v1(
        &self,
        request: &Gc2ConfirmationRequestV1<'_>,
        parent: &PalwChainStateV2,
    ) -> std::io::Result<Gc2ConfirmationOutcomeV1> {
        self.gc2_checked_history_read_v1(|| {
            let mut witness = request.begin_witness()?;
            let mut reads = request.manifest().history.max_parent_reads;
            for key in request.work_keys() {
                let Some(work) = request.selected_work(key)? else { continue };
                let Some(path) = self.gc2_checked_child_on_path_v1(work.execution_anchor(), request.selected_parent())? else {
                    continue;
                };
                let opening = self.gc2_maturity_anchor_opening_v1(request, &path, parent, &mut reads)?;
                witness.consider_opening(request, work, &path, &opening)?;
                if witness.threshold_satisfied() {
                    break;
                }
            }
            Ok(witness.finish(request))
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn apply_candidate_maturity_v1(
        &self,
        next: NativeChainStateV1,
        delta: NativeStateDeltaV1,
        parent: &PalwChainStateV2,
        point: &PalwBlockContextV2,
        extras: &PalwTransitionExtrasV1,
        ctx: &mut UtxoProcessingContext<'_>,
        base: &impl UtxoView,
    ) -> Result<(NativeChainStateV1, NativeStateDeltaV1), PalwStateV2Error> {
        let Some(rules) = self.native_redemption_params_v33.isolated_maturity_rules_at(point.daa_score) else {
            return Ok((next, delta));
        };
        if parent.last_point().map(|p| p.block) != Some(ctx.selected_parent()) {
            return Err(PalwStateV2Error::DeltaMismatch("maturity execution parent differs from UTXO parent"));
        }
        let state_params = self
            .palw_state_params_v2
            .as_ref()
            .ok_or(PalwStateV2Error::DeltaMismatch("maturity requires authenticated PALW state params"))?;
        let public_authority_bytes = public_authority_read_bytes(extras)?;
        let mut charged = None;
        let mut unavailable_ancestry = false;
        let result = apply_moe3_maturity_retained_v1(
            next,
            delta,
            parent,
            state_params,
            point,
            extras,
            self.palw_unavailable_abstains_at(point.daa_score),
            self.palw_capability_bound_at(point.daa_score),
            self.palw_uncertified_weightless_at(point.daa_score),
            self.palw_da_court_at(point.daa_score),
            rules.from_daa,
            self.genesis.hash,
            budget(rules)?,
            base,
            &mut ctx.mergeset_diff,
            &mut ctx.multiset_hash,
            |request| self.selected_confirmation_v1(request, parent),
            |charge| {
                if charged.is_some() {
                    return Err(PalwStateV2Error::DeltaMismatch("more than one maturity Claim selected in one block"));
                }
                check_charge(rules, charge, public_authority_bytes)?;
                charged = Some(charge);
                Ok(())
            },
            |ancestor, descendant| {
                if ancestor == descendant {
                    return Ok(true);
                }
                match self.reachability_service.try_is_dag_ancestor_of(ancestor, descendant) {
                    Ok(value) => Ok(value),
                    Err(_) => {
                        unavailable_ancestry = true;
                        Err("maturity ancestry data is unavailable")
                    }
                }
            },
        );
        if unavailable_ancestry {
            return Err(PalwStateV2Error::NativeContextUnavailable(PalwSourceBootstrapContextFaultV1::HistoryUnavailable));
        }
        if let Some(charge) = charged {
            trace!(
                "MOE3 maturity work block={} visits={} custody_read={} progress_read={} progress_write={} native_workspace={}",
                point.block,
                charge.anchor_visits,
                charge.custody_bytes,
                charge.progress_read_bytes,
                charge.progress_write_bytes,
                charge.keep_bytes
            );
        }
        result
    }

    pub(crate) fn check_maturity_checkpoint_profile_v1(&self, state: &PalwChainStateV2) -> Result<(), PalwStateV2Error> {
        let rules = self.native_redemption_params_v33.isolated_gc2_profile().and_then(|p| p.manifest().maturity);
        state.check_moe3_maturity_cut(rules.map(|r| r.from_daa))?;
        if let Some(rules) = rules {
            state.check_moe3_maturity_bounds(budget(rules)?)?;
        }
        Ok(())
    }
}
