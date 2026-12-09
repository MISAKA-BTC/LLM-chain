//! Atomic handoff of an already funded offer to its real native EXEC slot.
//! No balance is released, recomputed from today's available room, or reserved
//! for a second time. The original allocation epoch and all three hold clocks
//! survive the key change, including their exact undo journal.
use super::*;
use crate::palw_model_market_v1::moe2::settlement::Moe2ExecSlot;

impl PalwBondBudgetStateV1 {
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
        row.origin = PalwBudgetOriginV1::Moe2ExecBound { expires_at: expires, close: slot.close, slot: slot.slot };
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


    /// Consume the one real slot and release only its unused reward ceiling.
    /// The caller must hold a native MinimalGC2 completion and its frozen quote.
    /// This changes allowance, never UTXOs, service rights or liability clocks.
    /// All arithmetic and both rate shadows are checked before the first write.
    pub(crate) fn settle_minimal_exec_reward_v1(
        &mut self,
        slot: &Moe2ExecSlot,
        expected_maximum: u64,
        reward: u64,
        journal: &mut Vec<PalwBudgetWriteV1>,
    ) -> Result<u64, PalwBudgetRefusalV1> {
        let bad = || PalwBudgetRefusalV1::Assignment("minimal reward differs from its original native EXEC reservation");
        let key = slot.reservation_key();
        let before = self.claims.get(&key).copied().ok_or_else(bad)?;
        let expiry = slot.quote.deadline.checked_add(1).ok_or(PalwBudgetRefusalV1::ExecDeadline)?;
        if expected_maximum == 0 || slot.quote.limits.max_reward != expected_maximum
            || before.reserved.reward_sompi != expected_maximum
            || before.origin != (PalwBudgetOriginV1::Moe2ExecBound { expires_at: expiry, close: slot.close, slot: slot.slot })
            || before.bond != slot.quote.funding_bond || before.model.map(|m| m.0) != Some(slot.quote.model)
            || slot.quote.policy != self.header.policy_digest
        {
            return Err(bad());
        }
        let mut after = before.after_exec_slot_reward(reward)?;
        let released = expected_maximum.checked_sub(reward).ok_or(PalwBudgetRefusalV1::BadShrink)?;
        let freed = PalwBudgetVectorV1 { reward_sompi: released, ..PalwBudgetVectorV1::ZERO };
        after.reserved.reward_sompi = reward;

        let bond = if before.in_window {
            let mut row = self.bonds.get(&before.bond).copied().ok_or_else(bad)?;
            row.window = row.window.checked_sub(freed).ok_or(PalwBudgetRefusalV1::Overflow)?;
            Some(row)
        } else { None };
        let model = before.model.and_then(|(id, epoch)|
            self.models.get(&id).copied().filter(|r| r.epoch == epoch).map(|r| (id, r)));
        let model = model.map(|(id, mut row)| {
            row.reserved_sompi = row.reserved_sompi.checked_sub(released).ok_or(PalwBudgetRefusalV1::Overflow)?;
            Ok::<_, PalwBudgetRefusalV1>((id, row))
        }).transpose()?;
        let mut shadows = Vec::with_capacity(2);
        for view in [PalwHoldViewV1::Day, PalwHoldViewV1::Burst] {
            let id = palw_bond_hold_shadow_claim_v1(view, &key);
            let Some(mut row) = self.claims.get(&id).copied().filter(|r| r.in_window) else { continue };
            let origin = if view == PalwHoldViewV1::Day { PalwBudgetOriginV1::HoldDay } else { PalwBudgetOriginV1::HoldBurst };
            if row.origin != origin || row.bond != palw_bond_hold_shadow_bond_v1(view, &before.bond)
                || row.open || row.live || row.model.is_some() || row.consumed != PalwBudgetVectorV1::ZERO
                || row.accepted_daa != before.accepted_daa || row.reserved.reward_sompi != expected_maximum
            { return Err(bad()); }
            row.reserved = row.reserved.checked_sub(freed).ok_or(PalwBudgetRefusalV1::BadShrink)?;
            let mut aggregate = self.bonds.get(&row.bond).copied().ok_or_else(bad)?;
            aggregate.window = aggregate.window.checked_sub(freed).ok_or(PalwBudgetRefusalV1::Overflow)?;
            shadows.push((id, row, aggregate));
        }

        if let Some(row) = bond { self.put_bond(&before.bond, row, journal); }
        if let Some((id, row)) = model { put(&mut self.models, PALW_BUDGET_TABLE_MODELS_V1, &id, Some(row), journal); }
        for (id, row, aggregate) in shadows {
            self.put_bond(&row.bond, aggregate, journal);
            self.put_claim(&id, Some(row), journal);
        }
        self.put_claim(&key, Some(after), journal);
        Ok(released)
    }

    /// A queued quote still needs its own original price/model anchor. These
    /// bounded active rows cannot be pruned as though EXEC had already closed.
    pub fn fast_job_quote_anchors(&self) -> impl Iterator<Item = Hash64> + '_ {
        self.claims.values().filter_map(|row| match row.origin {
            PalwBudgetOriginV1::FastJobOffer { source_anchor, .. } if row.open && row.live => Some(source_anchor),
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
        assert_eq!(after.origin,PalwBudgetOriginV1::Moe2ExecBound{expires_at:70,close:slot.close,slot:0});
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
    fn changed_fast_offer_quote_never_mutates_or_releases_the_original_reservation(){
        let (base,old,offer,slot,ask)=funded();
        for what in 0..6 {
            let mut state=base.clone();let mut changed=slot;let mut request=ask;
            match what{
                0=>changed.quote.quote_anchor=h(91),
                1=>changed.quote.funding_bond=PalwBondKeyV2(crate::tx::TransactionOutpoint::new(h(92),0)),
                2=>changed.quote.limits.max_reward+=1,
                3=>changed.quote.deadline+=1,
                4=>changed.close_daa=20,
                _=>request.final_weight+=1,
            }
            let mut journal=Vec::new();
            assert!(state.adopt_fast_job_offer_v1(old,offer,slot.quote.quote_anchor,&changed,request,&mut journal).is_err());
            assert!(journal.is_empty());assert_eq!(state,base);
        }
    }

    #[test]
    fn minimal_ccu_zero_partial_and_full_rewards_release_only_the_unused_allowance_once() {
        for reward in [0, 1, UNIT / 3, UNIT] {
            let (mut state, old, offer, slot, ask) = funded();
            state.adopt_fast_job_offer_v1(old, offer, slot.quote.quote_anchor, &slot, ask, &mut Vec::new()).unwrap();
            let parent = state.clone();
            let before = *parent.claim_row(&slot.reservation_key()).unwrap();
            let model_before = parent.model_row(&slot.quote.model).unwrap().reserved_sompi;
            let original_clocks = parent.releases.clone();
            let mut journal = Vec::new();
            assert_eq!(state.settle_minimal_exec_reward_v1(&slot, UNIT, reward, &mut journal), Ok(UNIT - reward));
            let after = *state.claim_row(&slot.reservation_key()).unwrap();
            assert_eq!(after.consumed, PalwBudgetVectorV1 { claims: 1, reward_sompi: reward, ..PalwBudgetVectorV1::ZERO });
            assert_eq!(after.reserved, PalwBudgetVectorV1 { reward_sompi: reward, ..before.reserved });
            assert_eq!((after.accepted_daa, after.reuse_not_before, after.liability_sompi, after.model, after.open, after.live),
                (before.accepted_daa, before.reuse_not_before, before.liability_sompi, before.model, before.open, before.live));
            assert_eq!(state.model_row(&slot.quote.model).unwrap().reserved_sompi, model_before - (UNIT - reward));
            assert_eq!(state.releases, original_clocks);
            for view in [PalwHoldViewV1::Day, PalwHoldViewV1::Burst] {
                let shadow = palw_bond_hold_shadow_claim_v1(view, &slot.reservation_key());
                let a = state.claim_row(&shadow).unwrap();
                let b = parent.claim_row(&shadow).unwrap();
                assert_eq!(a.reserved, PalwBudgetVectorV1 { reward_sompi: reward, ..b.reserved });
                assert_eq!(a.reuse_not_before, b.reuse_not_before);
            }
            state.check_consistency().unwrap();
            let mut replay = parent.clone();
            for entry in &journal {
                let PalwBudgetWriteV1::Row { table, key, old, new } = entry else { panic!("settlement cannot change policy"); };
                replay.apply_row(*table, key, old, new, false).unwrap();
            }
            assert_eq!(replay, state);
            for entry in journal.iter().rev() {
                let PalwBudgetWriteV1::Row { table, key, old, new } = entry else { unreachable!() };
                replay.apply_row(*table, key, old, new, true).unwrap();
            }
            assert_eq!(replay, parent);
            let settled = state.clone();
            let mut duplicate = Vec::new();
            assert!(state.settle_minimal_exec_reward_v1(&slot, UNIT, reward, &mut duplicate).is_err());
            assert!(duplicate.is_empty());
            assert_eq!(state, settled);
        }
    }

    #[test]
    fn minimal_ccu_shrink_cannot_release_a_changed_quote_or_partially_write_bad_rate_shadows() {
        let (mut state, old, offer, slot, ask) = funded();
        state.adopt_fast_job_offer_v1(old, offer, slot.quote.quote_anchor, &slot, ask, &mut Vec::new()).unwrap();
        for mutation in 0..5 {
            let mut candidate = state.clone();
            let mut changed = slot;
            let mut maximum = UNIT;
            let mut reward = UNIT / 2;
            match mutation {
                0 => changed.close = h(999),
                1 => maximum -= 1,
                2 => reward = UNIT + 1,
                3 => changed.quote.funding_bond = PalwBondKeyV2(crate::tx::TransactionOutpoint::new(h(999), 1)),
                _ => {
                    let key = palw_bond_hold_shadow_claim_v1(PalwHoldViewV1::Burst, &slot.reservation_key());
                    candidate.claims.get_mut(&key).unwrap().reserved.reward_sompi -= 1;
                }
            }
            let before = candidate.clone();
            let mut journal = Vec::new();
            assert!(candidate.settle_minimal_exec_reward_v1(&changed, maximum, reward, &mut journal).is_err());
            assert!(journal.is_empty());
            assert_eq!(candidate, before);
        }
    }
}
