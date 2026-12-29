//! Atomic handoff of an already funded offer to its real native EXEC slot.
//! No balance is released, recomputed from today's available room, or reserved
//! for a second time. The original allocation epoch and all three hold clocks
//! survive the key change, including their exact undo journal.
use super::*;
use crate::palw_model_market_v1::moe2::settlement::Moe2ExecSlot;

impl PalwBondBudgetStateV1 {
    /// Run one FastJob reservation on its bounded read set. The release
    /// indexes are outputs only. No journal or partial book escapes.
    pub(crate) fn preview_fast_job_reward(
        &self,
        bond: PalwBondKeyV2,
        model: Hash64,
        claim: Hash64,
        reserve: impl FnOnce(&mut Self) -> Result<PalwBudgetVectorV1, PalwBudgetRefusalV1>,
    ) -> Result<PalwBudgetVectorV1, PalwBudgetRefusalV1> {
        let mut next = self.fast_job_projection([(bond, model, claim)]);
        reserve(&mut next)
    }

    /// Collect all affected rows before booking the first owner. A later
    /// request for the same bond must see every previous tentative debit.
    pub(crate) fn fast_job_projection(
        &self,
        owners: impl IntoIterator<Item = (PalwBondKeyV2, Hash64, Hash64)>,
    ) -> Self {
        let mut next = Self::from_header(self.header.clone());
        next.unattributed_income = self.unattributed_income;
        for (bond, model, claim) in owners {
            self.copy_job_accounts(&mut next, bond, model, claim);
        }
        next
    }

    fn copy_job_accounts(&self, next: &mut Self, bond: PalwBondKeyV2, model: Hash64, claim: Hash64) {
        use PalwHoldViewV1::{Burst, Day, Liability};
        for key in [
            bond,
            palw_bond_hold_shadow_bond_v1(Day, &bond),
            palw_bond_hold_shadow_bond_v1(Burst, &bond),
            palw_bond_hold_shadow_bond_v1(Liability, &bond),
        ] {
            if let Some(row) = self.bonds.get(&key) {
                next.bonds.insert(key, *row);
            }
        }
        for key in [claim, palw_bond_hold_shadow_claim_v1(Day, &claim), palw_bond_hold_shadow_claim_v1(Burst, &claim)] {
            if let Some(row) = self.claims.get(&key) {
                next.claims.insert(key, *row);
            }
        }
        // Both carvings reduce ordinary room even for an unrelated model.
        for key in [model, first_exec::pool(), first_exec::key(model), first_lead::split_key(), first_lead::Plan::model_key(model)] {
            if let Some(row) = self.models.get(&key) {
                next.models.insert(key, *row);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn reserve_exec_candidate(
        &mut self,
        policy: &PalwBondBudgetPolicyV1,
        capital: u64,
        claim: Hash64,
        bond: PalwBondKeyV2,
        model: Hash64,
        daa: u64,
        ask: PalwBudgetAskV1,
        origin: PalwBudgetOriginV1,
        dedicated: bool,
        journal: &mut Vec<PalwBudgetWriteV1>,
    ) -> Result<PalwBudgetVectorV1, PalwBudgetRefusalV1> {
        if dedicated && self.reserve_first_exec_v1(policy, capital, claim, bond, model, daa, ask, origin, journal)?.is_some() {
            return Ok(self.claim_row(&claim).expect("just reserved EXEC").reserved);
        }
        self.reserve_claim_v1(policy, capital, claim, bond, Some(model), daa, ask, origin, journal)
    }

    /// The quoted reward is indivisible. Probe both hold windows and the
    /// ordinary fallback on the same bounded read set as the unsigned quote.
    /// The real journal is untouched on a partial grant or a late shadow error.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn reserve_quoted_exec(
        &mut self,
        policy: &PalwBondBudgetPolicyV1,
        capital: u64,
        claim: Hash64,
        bond: PalwBondKeyV2,
        model: Hash64,
        daa: u64,
        ask: PalwBudgetAskV1,
        origin: PalwBudgetOriginV1,
        dedicated: bool,
        journal: &mut Vec<PalwBudgetWriteV1>,
    ) -> Result<PalwBudgetVectorV1, PalwBudgetRefusalV1> {
        let reserve = |book: &mut Self, writes: &mut Vec<PalwBudgetWriteV1>| {
            book.reserve_exec_candidate(policy, capital, claim, bond, model, daa, ask, origin, dedicated, writes)
        };
        let quote = self.preview_fast_job_reward(bond, model, claim, |book| reserve(book, &mut Vec::new()))?;
        if quote.reward_sompi != ask.reward_sompi {
            return Err(PalwBudgetRefusalV1::Short { dim: PalwBudgetDimV1::Reward });
        }
        reserve(self, journal)
    }

    pub(crate) fn adopt_fast_job_offer_v1(
        &mut self,
        old: Hash64,
        offer: Hash64,
        source_anchor: Hash64,
        slot: &Moe2ExecSlot,
        ask: PalwBudgetAskV1,
        journal: &mut Vec<PalwBudgetWriteV1>,
    ) -> Result<u64, PalwBudgetRefusalV1> {
        let refusal = || PalwBudgetRefusalV1::Assignment("EXEC differs from its already reserved FastFinal600 job");
        let mut row = self.claims.get(&old).copied().ok_or_else(refusal)?;
        let expires = slot.quote.deadline.checked_add(1).ok_or(PalwBudgetRefusalV1::ExecDeadline)?;
        let origin = PalwBudgetOriginV1::FastJobOffer { expires_at: expires, offer, source_anchor };
        let new = slot.reservation_key();
        let Some((model, epoch)) = row.model else {
            return Err(refusal());
        };
        if row.origin != origin
            || old == new
            || offer == Hash64::default()
            || source_anchor == Hash64::default()
            || !row.open
            || !row.live
            || row.consumed != PalwBudgetVectorV1::ZERO
            || row.reserved.claims != 1
            || row.bond != slot.quote.funding_bond
            || model != slot.quote.model
            || slot.quote.quote_anchor != source_anchor
            || self.header.policy_digest != slot.quote.policy
            || slot.quote.valid_from > row.accepted_daa
            || slot.close_daa < row.accepted_daa
            || slot.close_daa >= expires
            || ask.reward_sompi != slot.quote.limits.max_reward
            || row.reserved.reward_sompi != ask.reward_sompi
            || row.reserved.block_units != ask.block_units
            || row.reserved.final_weight != ask.final_weight
            || row.liability_sompi < ask.liability_sompi
            || self.claims.contains_key(&new)
        {
            return Err(refusal());
        }

        // Prepare every rekey before touching state, so a duplicate shadow
        // cannot leave a partial handoff even in callers inspecting scratch.
        let mut moves = Vec::with_capacity(3);
        for view in [PalwHoldViewV1::Day, PalwHoldViewV1::Burst] {
            let before = palw_bond_hold_shadow_claim_v1(view, &old);
            let after = palw_bond_hold_shadow_claim_v1(view, &new);
            if self.claims.contains_key(&after) {
                return Err(PalwBudgetRefusalV1::Duplicate);
            }
            if let Some(shadow) = self.claims.get(&before).copied() {
                if shadow.origin
                    != match view {
                        PalwHoldViewV1::Day => PalwBudgetOriginV1::HoldDay,
                        PalwHoldViewV1::Burst => PalwBudgetOriginV1::HoldBurst,
                        PalwHoldViewV1::Liability => PalwBudgetOriginV1::HoldLiability,
                    }
                    || shadow.open
                    || shadow.live
                    || shadow.model.is_some()
                    || shadow.accepted_daa != row.accepted_daa
                    || shadow.consumed != PalwBudgetVectorV1::ZERO
                    || shadow.bond != palw_bond_hold_shadow_bond_v1(view, &row.bond)
                {
                    return Err(refusal());
                }
                moves.push((before, after, shadow));
            }
        }
        row.origin = PalwBudgetOriginV1::FastExecBound { expires_at: expires, close: slot.close, slot: slot.slot,
            offer, offer_accepted_daa: row.accepted_daa, source_anchor };
        moves.push((old, new, row));
        for (before, after, value) in moves {
            let mut clocks = BTreeSet::from([value.reuse_not_before]);
            if before == old {
                clocks.insert(expires);
            }
            for clock in clocks {
                if self.releases.contains(&(clock, before)) {
                    self.put_release((clock, before), false, journal);
                    self.put_release((clock, after), true, journal);
                }
            }
            self.put_claim(&before, None, journal);
            self.put_claim(&after, Some(value), journal);
        }
        Ok(epoch)
    }

    /// A queued quote still needs its own original price/model anchor. These
    /// bounded active rows cannot be pruned as though EXEC had already closed.
    pub fn fast_job_quote_anchors(&self) -> impl Iterator<Item = Hash64> + '_ {
        self.claims.values().filter_map(|row| match row.origin {
            PalwBudgetOriginV1::FastJobOffer { source_anchor, .. } | PalwBudgetOriginV1::FastExecBound { source_anchor, .. }
                if row.open && row.live => Some(source_anchor),
            _ => None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_model_market_v1::moe2::{
        Moe2QuantityLimits,Moe2PriceLimits,Moe2WorkerPlan,settlement::Moe2PreDrawQuote,
    };
    fn h(n:u64)->Hash64{Hash64::from_u64_word(n)}
    const UNIT:u64=crate::constants::SOMPI_PER_KASPA;

    /// Finite accounting fixture only; no network selects these rates.
    fn funded()->(PalwBondBudgetStateV1,Hash64,Hash64,Moe2ExecSlot,PalwBudgetAskV1){
        let mut p=PalwBondBudgetPolicyV1::hold_baseline_unapproved_v1();
        p.capital_unit_sompi=1_000*UNIT;
        p.claims_per_unit=3;
        p.block_units_per_unit=3*PALW_BUDGET_BLOCK_UNIT_V1;
        p.reward_per_unit_sompi=30*UNIT;
        p.final_weight_per_unit=3_000;
        p.max_open_claims_per_bond=100;
        p.round_rights=PalwRoundRightsPolicyV1::ExecutionCap{rights_per_unit:1_000};
        p.validate().unwrap();
        let allocation=PalwModelAllocationPolicyV1{
            version:PALW_MODEL_ALLOCATION_POLICY_VERSION_V2,epoch_daa:10,seasoning_epochs:1,
            curve:PalwAllocationCurveV1{alpha_halves:4},max_models_per_bond:4,average:None,
        };
        let mut state=PalwBondBudgetStateV1::new(0,&p);
        let mut j=Vec::new();
        let bond=PalwBondKeyV2(crate::tx::TransactionOutpoint::new(h(1),0));
        let model=h(2);let capital=1_000*UNIT;
        state.assign(&allocation,bond,&[(model,300*UNIT)],1,capital,0,|_|true,&mut j).unwrap();
        state.roll_epoch(&allocation,2,20,|_|(capital,true),&mut j);
        state.accrue(50*UNIT,&mut j);
        let ask=PalwBudgetAskV1{block_units:PALW_BUDGET_BLOCK_UNIT_V1,reward_sompi:UNIT,final_weight:1,liability_sompi:0};
        let old=h(3);let offer=h(4);let source=h(5);
        let reserved=state.reserve_claim_v1(&p,capital,old,bond,Some(model),21,ask,
            PalwBudgetOriginV1::FastJobOffer{expires_at:70,offer,source_anchor:source},&mut j).unwrap();
        assert_eq!(reserved.reward_sompi,UNIT);
        let slot=Moe2ExecSlot{
            registration:[6;64],slot:0,close:h(7),close_daa:24,
            quote:Moe2PreDrawQuote{
                funding_bond:bond,model,artifact_root:h(8),policy:p.digest(),quote_anchor:source,valid_from:21,deadline:69,
                limits:Moe2QuantityLimits{max_reward:UNIT,max_purchase_sompi:0,min_out:0,max_purchase_units:0,max_lp_sompi:0,max_lp_units:0},
                plan:Moe2WorkerPlan::MinerAndPanel20,
                price_limits:Moe2PriceLimits{max_output_slippage_bps:0,max_purchase_impact_bps:0},
            },
        };
        state.check_consistency().unwrap();
        (state,old,offer,slot,ask)
    }

    #[test]
    fn funded_fast_offer_handoff_preserves_principal_clocks_and_exact_native_undo(){
        let (mut state,old,offer,slot,ask)=funded();
        let parent=state.clone();
        let before=*state.claim_row(&old).unwrap();
        let model_before=state.model_row(&slot.quote.model).unwrap().clone();
        let available_before=state.model_available(&slot.quote.model);
        let shadows:[_;2]=[PalwHoldViewV1::Day,PalwHoldViewV1::Burst].map(|v|{
            let k=palw_bond_hold_shadow_claim_v1(v,&old);
            (v,k,*state.claim_row(&k).expect("ordinary short-window hold exists"))
        });
        let mut journal=Vec::new();
        assert_eq!(state.adopt_fast_job_offer_v1(old,offer,slot.quote.quote_anchor,&slot,ask,&mut journal),Ok(2));
        let new=slot.reservation_key();
        let after=*state.claim_row(&new).unwrap();
        assert!(state.claim_row(&old).is_none());
        assert_eq!((after.accepted_daa,after.reuse_not_before,after.reserved,after.consumed,after.model,after.liability_sompi),
            (before.accepted_daa,before.reuse_not_before,before.reserved,before.consumed,before.model,before.liability_sompi));
        assert_eq!(after.origin,PalwBudgetOriginV1::FastExecBound{expires_at:70,close:slot.close,slot:0,
            offer,offer_accepted_daa:before.accepted_daa,source_anchor:slot.quote.quote_anchor});
        assert!(slot.matches_budget_acceptance(&after).unwrap());
        let mut repriced=after;repriced.accepted_daa=slot.close_daa;
        assert!(!slot.matches_budget_acceptance(&repriced).unwrap());
        assert_eq!(state.model_row(&slot.quote.model),Some(&model_before));
        assert_eq!(state.model_available(&slot.quote.model),available_before);
        for (view,key,expected) in shadows{
            let moved=palw_bond_hold_shadow_claim_v1(view,&new);
            assert!(state.claim_row(&key).is_none());
            assert_eq!(state.claim_row(&moved),Some(&expected));
            assert!(!state.releases.contains(&(expected.reuse_not_before,key)));
            assert!(state.releases.contains(&(expected.reuse_not_before,moved)));
        }
        assert!(state.releases.contains(&(70,new)));
        assert!(!state.releases.contains(&(70,old)));
        state.check_consistency().unwrap();
        let mut replay=parent.clone();
        for w in &journal {
            let PalwBudgetWriteV1::Row{table,key,old,new}=w else{panic!("handoff cannot alter the budget header")};
            replay.apply_row(*table,key,old,new,false).unwrap();
        }
        assert_eq!(replay,state);
        for w in journal.iter().rev(){
            let PalwBudgetWriteV1::Row{table,key,old,new}=w else{unreachable!()};
            replay.apply_row(*table,key,old,new,true).unwrap();
        }
        assert_eq!(replay,parent);
        let now=state.clone();let mut duplicate=Vec::new();
        assert!(state.adopt_fast_job_offer_v1(old,offer,slot.quote.quote_anchor,&slot,ask,&mut duplicate).is_err());
        assert!(duplicate.is_empty());assert_eq!(state,now);
    }

    #[test]
    fn first_exec_fast_job_handoff_across_epoch_keeps_original_bond_and_clocks() {
        let (_, old, offer, mut slot, _) = funded();
        let policy = crate::palw_values_p4_v1::palw_bond_budget_policy_provisional_v1();
        let allocation = palw_model_bond_allocation_estimate_v1();
        let mut b = PalwBondBudgetStateV1::new(0, &policy);
        let bond = slot.quote.funding_bond;
        let model = slot.quote.model;
        let source = slot.quote.quote_anchor;
        let capital = crate::constants::MAX_SOMPI;
        b.assign(&allocation, bond, &[(h(12), 7000)], 1, 14000, 0, |_| true, &mut vec![]).unwrap();
        let roll = |b: &mut PalwBondBudgetStateV1, e| {
            b.roll_epoch_v3(&allocation, e, e * 720, |_| (14000, true), &Default::default(), |_, a| a, &mut vec![]);
        };
        roll(&mut b, 2);
        first_exec::prefunded_listing_for_test(&mut b, model, 5);
        let parent = b.clone();
        let ask = PalwBudgetAskV1 { reward_sompi: 5, liability_sompi: 20, ..Default::default() };
        let origin = PalwBudgetOriginV1::FastJobOffer { expires_at: 2500, offer, source_anchor: source };
        let reserve = |book: &mut PalwBondBudgetStateV1, dedicated| {
            book.reserve_quoted_exec(&policy, capital, old, bond, model, 2159, ask, origin, dedicated, &mut vec![])
        };
        assert!(reserve(&mut b, false).is_err());
        assert_eq!(b, parent);
        reserve(&mut b, true).unwrap();
        let before = *b.claim_row(&old).unwrap();
        roll(&mut b, 3);
        let models = b.models.clone();
        slot.close_daa = 2160;
        slot.quote.policy = policy.digest();
        slot.quote.valid_from = 2159;
        slot.quote.deadline = 2499;
        slot.quote.plan = Moe2WorkerPlan::Moe3Atoms;
        slot.quote.limits.max_reward = 5;
        let mut journal = vec![];
        assert_eq!(b.adopt_fast_job_offer_v1(old, offer, source, &slot, ask, &mut journal), Ok(first_lead::DEDICATED_DEBIT));
        assert_eq!(b.models, models);
        assert!(b.claim_row(&old).is_none());
        let bound = b.claim_row(&slot.reservation_key()).unwrap();
        assert!(slot.matches_budget_acceptance(bound).unwrap());
        assert_eq!((bound.model, bound.bond, bound.reserved, bound.liability_sompi),
            (before.model, before.bond, before.reserved, before.liability_sompi));
        assert_eq!((bound.accepted_daa, bound.reuse_not_before), (2159, before.reuse_not_before));
        assert_eq!(first_exec::selected_debits(&b, None, true)[&model].dedicated, Some(Some((slot.reservation_key(), bound))));
        assert!(first_exec::selected_debits(&parent, None, true).is_empty());
        let mut duplicate = b.clone();
        duplicate.claims.insert(old, before);
        assert_eq!(first_exec::selected_debits(&duplicate, Some(&model), true)[&model].dedicated, Some(None));
        assert_eq!(first_exec::view(&b, model, false).unwrap()["status"], "used");
        journal.clear();
        assert!(b.adopt_fast_job_offer_v1(old, offer, source, &slot, ask, &mut journal).is_err());
        assert!(journal.is_empty());
    }

    #[test]
    fn changed_fast_offer_quote_never_mutates_or_releases_the_original_reservation(){
        let (base,old,offer,slot,ask)=funded();
        for what in 0..7 {
            let mut state=base.clone();let mut changed=slot;let mut request=ask;
            match what{
                0=>changed.quote.quote_anchor=h(91),
                1=>changed.quote.funding_bond=PalwBondKeyV2(crate::tx::TransactionOutpoint::new(h(92),0)),
                2=>changed.quote.limits.max_reward+=1,
                3=>changed.quote.deadline+=1,
                4=>changed.close_daa=20,
                5=>changed.quote.valid_from=22,
                _=>request.final_weight+=1,
            }
            let mut journal=Vec::new();
            assert!(state.adopt_fast_job_offer_v1(old,offer,slot.quote.quote_anchor,&changed,request,&mut journal).is_err());
            assert!(journal.is_empty());assert_eq!(state,base);
        }
    }
}
