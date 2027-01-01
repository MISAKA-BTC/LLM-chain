//! Derive the protected native inputs from the same selected parent for
//! chain acceptance, signed template trials and the virtual tip.
use super::*;
use crate::pipeline::virtual_processor::utxo_validation::PalwEscrowSpendLocksV1;
use kaspa_consensus_core::{
    palw_native_resource_v1::{NativeCoverageV1, NativeDemandLeaseV1, reserve_native_pending_requests_v1},
    palw_positive_assignment_funds_v2::SelectedFundingV2,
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
    supplier: HashSet<TransactionOutpoint>,
    owner: Option<NativeDemandLeaseV1>,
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
        Self {
            locked,
            supplier: HashSet::new(),
            owner: None,
            principal,
            grants,
            stage: source.candidate().filter(|_| needs_stage),
            fast: fast_point,
        }
    }

    // Existing buckets may have to move when exclusions are merged.
    // Reserve for the complete resized sets before allocating any of them.
    fn supplier_bytes(&self, count: usize) -> Option<u64> {
        if count == 0 {
            return Some(0);
        }
        let deferred = self.grants.deferred_exclusions();
        let slots = count
            .checked_mul(if deferred.is_some() { 4 } else { 3 })?
            .checked_add(self.locked.len())?
            .checked_add(self.principal.len())?
            .checked_add(deferred.map_or(0, HashSet::len))?;
        u64::try_from(slots.checked_mul(4 * (size_of::<TransactionOutpoint>() + 1))?).ok()
    }

    fn collect_supplier(&mut self, parent: &PalwChainStateV2) -> Result<(), PalwLocalTransitionFaultV1> {
        let count = parent.supplier_input_row_count();
        if count == 0 {
            return Ok(());
        }
        let failure = || NativeCoverageV1::unsupported::<Self>("Minimal Court supplier projection", "selected input allocation");
        let bytes = self.supplier_bytes(count).ok_or_else(failure)?;
        let owner = reserve_native_pending_requests_v1(bytes)?.ok_or_else(failure)?;
        let mut inputs = HashSet::new();
        for set in [&mut inputs, &mut self.locked, &mut self.principal] {
            set.try_reserve(count).map_err(|_| failure())?;
        }
        self.grants.try_reserve_deferred_exclusions(count).map_err(|_| failure())?;
        parent
            .visit_minimal_supplier_locks(|point| {
                inputs.insert(point);
            })
            .map_err(|_| {
                PalwLocalTransitionFaultV1::Context(
                    kaspa_consensus_core::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable,
                )
            })?;
        self.protect_supplier(inputs);
        owner.materialized_v1();
        self.owner = Some(owner);
        Ok(())
    }

    // Keep these independent of the fee exceptions for a bond, an Original
    // or a handover. Deferred grants apply the same exclusions after metering.
    fn protect_supplier(&mut self, inputs: HashSet<TransactionOutpoint>) {
        self.grants.exclude(&inputs);
        self.principal.extend(inputs.iter().copied());
        self.locked.extend(inputs.iter().copied());
        self.supplier = inputs;
    }
}

// This belongs only in the wallet/funding projection. The accepting
// child must still be able to spend the old pair in their signed carriers.
pub(super) fn pending_wallet_inputs(
    accepted: &[BlockHash],
    paid: [kaspa_consensus_core::palw_tb1::panel_material::MaterialPayment; 2],
) -> std::io::Result<Option<[TransactionOutpoint; 2]>> {
    let count = paid.map(|leg| accepted.iter().filter(|&&id| id == leg.transaction).count());
    match count {
        [0, 0] => Ok(Some(paid.map(|leg| leg.input))),
        [1, 1] => Ok(None),
        _ => Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "inconsistent virtual supplier acceptance")),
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

        let params = &self.native_redemption_params_v33;
        let supplier = params.enforces_minimal_supplier_custody();
        let unavailable = || {
            PalwLocalTransitionFaultV1::Context(
                kaspa_consensus_core::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::HistoryUnavailable,
            )
        };
        let scope = if let Some(parent) = state {
            let (locked, tb1) = self.palw_v2_locks_and_tb1_inputs(parent, daa)?;
            let (declared, grants) = self.palw_v2_mergeset_spend_scope(ctx, parent, daa)?;
            let mut scope = Scope::resolve(
                source,
                params.isolated_gc2_profile_at(daa).is_some_and(|p| p.manifest().version == 2),
                params.palw_fast_final600.is_some_and(|p| daa >= p.activation_daa),
                locked,
                tb1,
                declared,
                grants,
            );
            if supplier {
                let active = if parent.last_point().is_none() && ctx.selected_parent() == params.genesis.hash {
                    false
                } else {
                    parent.minimal_supplier_custody_active(params, ctx.selected_parent()).map_err(|_| unavailable())?
                };
                if active {
                    scope.collect_supplier(parent)?;
                }
            }
            scope
        } else {
            if supplier && params.palw_public_gc2.and_then(|p| p.public_minimal_activation_at(daa)).is_some() {
                return Err(unavailable());
            }
            Scope::default()
        };
        let burns = state.map(|s| self.palw_v2_bond_burn_obligations(s, daa)).transpose()?.unwrap_or_default();
        let funding = state
            .map(SelectedFundingV2::read)
            .transpose()
            .map_err(|why| fault("Assignment virtual funding lock projection", &format!("{why:?}")))?
            .unwrap_or_default();
        let locks = PalwEscrowSpendLocksV1 {
            rows: state.map(|s| self.palw_escrow_locked_rows_v1(s, daa)).unwrap_or_default(),
            protected_outpoints: state.map(|s| self.palw_protected_escrow_outpoints_v1(s)).unwrap_or_default(),
            funding,
            provisional: std::mem::take(&mut ctx.palw_escrow_locks.provisional),
            assignment_invalid: ctx.palw_escrow_locks.assignment_invalid,
        };
        ctx.moe3_reserve_debits = reserves;
        ctx.moe3_service_debit = service;
        ctx.moe3_market_burn = market;
        ctx.palw_v2_locked_bonds = scope.locked;
        ctx.minimal_supplier_locks = scope.supplier;
        ctx.minimal_supplier_virtual = matches!(source, Source::Virtual(_));
        ctx.tb1_fees = scope.grants;
        ctx.gc2_declared_principal = scope.principal;
        ctx.gc2_stage_accepting_point = scope.stage;
        ctx.fast_job_accepting_point = scope.fast;
        ctx.palw_v2_bond_burns = burns;
        ctx.palw_escrow_locks = locks;
        ctx.minimal_supplier_owner = scope.owner;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn supplier_projection_reserves_resized_sets_and_the_deferred_fee_copy() {
        let mut scope = Scope::default();
        assert_eq!(scope.supplier_bytes(0), Some(0));
        assert!(scope.supplier_bytes(usize::MAX).is_none());
        let unit = (4 * (size_of::<TransactionOutpoint>() + 1)) as u64;
        assert_eq!(scope.supplier_bytes(2), Some(6 * unit));
        scope.grants = Tb1FeeGrants::deferred_for_auth();
        assert_eq!(scope.supplier_bytes(2), Some(8 * unit));
        scope.locked.insert(TransactionOutpoint::new(BlockHash::from_u64_word(90), 3));
        assert_eq!(scope.supplier_bytes(2), Some(9 * unit));
    }

    #[test]
    fn pending_supplier_wallet_excludes_both_old_inputs_until_joint_virtual_acceptance() {
        use kaspa_consensus_core::palw_tb1::panel_material::MaterialPayment;
        let h = BlockHash::from_u64_word;
        let old = [0, 1].map(|i| TransactionOutpoint::new(h(10), i));
        let pair = [0, 1].map(|i| MaterialPayment { input: old[i], transaction: h(30 + i as u64), payer: h(9), fee: 4 });
        assert_eq!(pending_wallet_inputs(&[h(7)], pair).unwrap(), Some(old));
        assert_eq!(pending_wallet_inputs(&[h(31), h(7), h(30)], pair).unwrap(), None);
        for ids in [vec![h(30)], vec![h(31)], vec![h(30), h(31), h(30)]] {
            assert!(pending_wallet_inputs(&ids, pair).is_err());
        }
    }

    #[test]
    fn supplier_inputs_remain_exclusive_through_deferred_grants_on_all_selected_views() {
        let h = BlockHash::from_u64_word;
        let point = PalwBlockContextV2 { block: h(50), daa_score: 123, blue_score: 41, subsidy: 0 };
        let [reply, reference, declared, other] = [1, 2, 3, 4].map(|id| TransactionOutpoint::new(h(id), 0));
        for source in [Source::Virtual(123), Source::Template(point), Source::Chain(point)] {
            let mut scope =
                Scope::resolve(source, true, true, [other].into(), vec![], [declared].into(), Tb1FeeGrants::deferred_for_auth());
            scope.protect_supplier([reply, reference].into());
            assert_eq!(scope.supplier, HashSet::from([reply, reference]));
            assert_eq!(scope.locked, HashSet::from([reply, reference, declared, other]));
            assert_eq!(scope.principal, HashSet::from([reply, reference, declared]));
            assert_eq!(scope.grants.deferred_exclusions(), Some(&scope.principal));
            let after_release =
                Scope::resolve(source, true, true, [other].into(), vec![], [declared].into(), Tb1FeeGrants::deferred_for_auth());
            assert!(after_release.supplier.is_empty());
            assert_eq!(after_release.grants.deferred_exclusions(), Some(&HashSet::from([declared])));
        }
    }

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
