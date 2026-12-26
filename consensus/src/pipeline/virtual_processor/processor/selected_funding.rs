//! Derive the protected native inputs from the same selected parent for
//! chain acceptance, signed template trials and the virtual tip.
use super::*;
use crate::pipeline::virtual_processor::utxo_validation::PalwEscrowSpendLocksV1;
use kaspa_consensus_core::{
    palw_native_resource_v1::NativeCoverageV1,
    palw_positive_assignment_funds_v2::{
        assignment_funding_locks_v2, assignment_prover_funding_locks_v2, positive_case_funding_locks_v2,
    },
    palw_state_v2::{PalwBlockContextV2, PalwChainStateV2, Tb1FeeGrants},
    tx::TransactionOutpoint,
};
use std::collections::HashSet;

#[derive(Clone, Copy)]
pub(super) enum Source {
    Virtual(u64),
    Template(PalwBlockContextV2),
    Chain(PalwBlockContextV2),
}

impl Source {
    fn daa(self) -> u64 {
        match self {
            Self::Virtual(daa) => daa,
            Self::Template(point) | Self::Chain(point) => point.daa_score,
        }
    }

    fn candidate(self) -> Option<PalwBlockContextV2> {
        match self {
            Self::Virtual(_) => None,
            Self::Template(point) | Self::Chain(point) => Some(point),
        }
    }
}

#[derive(Default)]
struct Scope {
    locked: HashSet<TransactionOutpoint>,
    principal: HashSet<TransactionOutpoint>,
    grants: Tb1FeeGrants,
    stage: Option<PalwBlockContextV2>,
    fast: Option<PalwBlockContextV2>,
}

impl Scope {
    fn resolve(
        source: Source,
        gc2_v2: bool,
        fast: bool,
        mut locked: HashSet<TransactionOutpoint>,
        tb1: Vec<TransactionOutpoint>,
        declared: HashSet<TransactionOutpoint>,
        mut grants: Tb1FeeGrants,
    ) -> Self {
        // A fresh declaration is never a TB1 fee exception. The virtual tip
        // has no original accepting point, including under Fast.
        grants.exclude(&declared);
        locked.extend(declared.iter().copied());
        let fast_point = source.candidate().filter(|_| fast);
        let needs_stage = gc2_v2 || fast_point.is_some();
        let mut principal = if needs_stage { declared } else { HashSet::new() };
        principal.extend(tb1);
        Self { locked, principal, grants, stage: source.candidate().filter(|_| needs_stage), fast: fast_point }
    }
}

impl VirtualStateProcessor {
    /// No partial projection escapes an unavailable history, obligation or
    /// grant. The per-body provisional escrow set belongs to the caller.
    pub(super) fn populate_selected_funding(
        &self,
        ctx: &mut UtxoProcessingContext<'_>,
        state: Option<&PalwChainStateV2>,
        source: Source,
    ) -> Result<(), PalwLocalTransitionFaultV1> {
        let daa = source.daa();
        let fault = |name, why: &str| {
            let stage = if matches!(source, Source::Virtual(_)) { name } else { "candidate funding locks" };
            NativeCoverageV1::unsupported::<Self>(stage, why)
        };
        let reserves = state
            .map(|s| s.moe3_due_reserve_debits())
            .transpose()
            .map_err(|why| fault("MOE3 reserve parent", why))?
            .unwrap_or_default();
        let service =
            state.map(|s| s.moe3_due_service_debit()).transpose().map_err(|why| fault("MOE3 service parent", why))?.flatten();
        let market = state.map(|s| s.moe3_due_market_burn(daa)).transpose().map_err(|why| fault("MOE3 expiry parent", why))?.flatten();

        let scope = if let Some(parent) = state {
            let (locked, tb1) = self.palw_v2_locks_and_tb1_inputs(parent, daa)?;
            let (declared, grants) = self.palw_v2_mergeset_spend_scope(ctx, parent, daa)?;
            let params = &self.native_redemption_params_v33;
            Scope::resolve(
                source,
                params.isolated_gc2_profile_at(daa).is_some_and(|p| p.manifest().version == 2),
                params.palw_fast_final600.is_some_and(|p| daa >= p.activation_daa),
                locked,
                tb1,
                declared,
                grants,
            )
        } else {
            Scope::default()
        };
        let burns = state.map(|s| self.palw_v2_bond_burn_obligations(s, daa)).transpose()?.unwrap_or_default();
        let locks = PalwEscrowSpendLocksV1 {
            rows: state.map(|s| self.palw_escrow_locked_rows_v1(s, daa)).unwrap_or_default(),
            protected_outpoints: state.map(|s| self.palw_protected_escrow_outpoints_v1(s)).unwrap_or_default(),
            assignment: state
                .map(assignment_funding_locks_v2)
                .transpose()
                .map_err(|why| fault("Assignment virtual funding lock projection", &format!("{why:?}")))?
                .unwrap_or_default(),
            positive_case: state
                .map(positive_case_funding_locks_v2)
                .transpose()
                .map_err(|why| fault("Positive virtual Case funding lock projection", &format!("{why:?}")))?
                .unwrap_or_default(),
            assignment_prover: state
                .map(assignment_prover_funding_locks_v2)
                .transpose()
                .map_err(|why| fault("Assignment virtual prover funding lock projection", &format!("{why:?}")))?
                .unwrap_or_default(),
            provisional: std::mem::take(&mut ctx.palw_escrow_locks.provisional),
            assignment_invalid: ctx.palw_escrow_locks.assignment_invalid,
        };
        ctx.moe3_reserve_debits = reserves;
        ctx.moe3_service_debit = service;
        ctx.moe3_market_burn = market;
        ctx.palw_v2_locked_bonds = scope.locked;
        ctx.tb1_fees = scope.grants;
        ctx.gc2_declared_principal = scope.principal;
        ctx.gc2_stage_accepting_point = scope.stage;
        ctx.fast_job_accepting_point = scope.fast;
        ctx.palw_v2_bond_burns = burns;
        ctx.palw_escrow_locks = locks;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_source_locks_new_bonds_without_inventing_a_virtual_acceptance() {
        let h = BlockHash::from_u64_word;
        let point = PalwBlockContextV2 { block: h(50), daa_score: 123, blue_score: 41, subsidy: 0 };
        let [parent, fresh, tb1] = [1, 2, 3].map(|id| TransactionOutpoint::new(h(id), 0));
        for gc2 in [false, true] {
            for fast in [false, true] {
                for source in [Source::Virtual(123), Source::Template(point), Source::Chain(point)] {
                    let scope = Scope::resolve(source, gc2, fast, [parent, tb1].into(), vec![tb1], [fresh].into(), Default::default());
                    assert_eq!(scope.locked, HashSet::from([parent, tb1, fresh]));
                    let candidate = !matches!(source, Source::Virtual(_));
                    assert_eq!(scope.stage, (candidate && (gc2 || fast)).then_some(point));
                    assert_eq!(scope.fast, (candidate && fast).then_some(point));
                    assert_eq!(
                        scope.principal,
                        if gc2 || (candidate && fast) { HashSet::from([tb1, fresh]) } else { HashSet::from([tb1]) }
                    );
                }
            }
        }
    }
}
