//! Match the two journals at a selected point. Rows in the middle of a
//! block (notably an accepted proposal before its market opens) need not
//! satisfy the end-of-block invariants.
use super::*;

impl Schedule {
    pub fn exec_state_matches(self, daa: u64, state: &PalwChainStateV2) -> bool {
        let book = state.bond_budget();
        if state.last_point().is_none_or(|point| point.daa_score != daa) || !self.exec_checkpoint_matches(daa, book) {
            return false;
        }
        if !self.active_at(daa) {
            return book.is_none_or(|b| !b.models.values().any(is_record) && self.spends_match(b, daa));
        }
        let Some(b) = book else { return false };
        let ranks = if b.models.values().any(|r| matches!(r.reserved_sompi, NEW_LISTING | TRANSFERRED_PARTIAL)) {
            let Some(ranks) = state.first_exec_opening_ranks() else { return false };
            ranks
        } else {
            BTreeMap::new()
        };
        self.origins_match(b, |model, anchor| state.first_exec_proposal_deadline(model, anchor, daa), &ranks)
            && self.spends_match(b, daa)
    }

    // Use the original YES and opening order, never the current Ready,
    // STOP or reauthorization outcome. Losing eligibility is handled by
    // the next ordinary tick. A terminal marker outlives its market.
    fn origins_match(self, b: &Book, deadline: impl Fn(Hash64, Hash64) -> Option<u64>, ranks: &BTreeMap<Hash64, u64>) -> bool {
        let pk = pool();
        plans::match_selected(b, |id, anchor, due| deadline(id, anchor) == Some(due))
            && b.models.iter().all(|(k, r)| {
                if *k == pk || !listing_record(r) {
                    return true;
                }
                if r.reserved_sompi == MARKER {
                    // Only the pinned migration census can grant a live
                    // listing without an opening in the selected journal.
                    return match self {
                        Self::Migration(_) => true,
                        Self::Genesis(exec, policy) => {
                            let from =
                                exec.activation_daa.checked_sub(policy.activation).and_then(|d| d.checked_div(policy.epoch_daa));
                            r.capital >= LAPSED
                                && from.is_some_and(|e| e <= r.epoch)
                                && b.header.allocation.is_some_and(|e| r.epoch <= e.index)
                        }
                    };
                }
                // A full price replaces opening rank by the Ready clock.
                ranks.get(&model(r)).is_some_and(|&rank| rank != WAIT_READY && (funded(r) || r.epoch == rank))
            })
    }

    // The claim window is finite. Check retained owners against permanent
    // history in one direction only. A cancellation or a zero refund must
    // not make the model eligible for a second dedicated spend.
    fn spends_match(self, b: &Book, daa: u64) -> bool {
        let mut dedicated = BTreeSet::new();
        b.claims.values().all(|claim| {
            let exec = claim.origin.moe2_exec_expiry().is_some();
            if !(exec || matches!(claim.origin, PalwBudgetOriginV1::Attempt | PalwBudgetOriginV1::Rider)) {
                return true;
            }
            if !self.active_at(claim.accepted_daa) {
                // Preserve prior ordinary receipts. No dedicated EXEC
                // debit existed before this schedule became active.
                return !(exec && claim.model.is_some_and(|(_, epoch)| epoch == first_lead::DEDICATED_DEBIT));
            }
            if claim.accepted_daa > daa {
                return false;
            }
            // Dedicated block Leads under Genesis can omit attribution.
            // Bound EXECs always debit a model once allocation is active.
            let Some((id, epoch)) = claim.model else {
                return !matches!(
                    claim.origin,
                    PalwBudgetOriginV1::Moe2ExecBound { .. }
                        | PalwBudgetOriginV1::FastJobOffer { .. }
                        | PalwBudgetOriginV1::FastExecBound { .. }
                );
            };
            let history = entry(b, id);
            if epoch != first_lead::DEDICATED_DEBIT {
                if let Self::Genesis(_, policy) = self
                    && claim.accepted_daa.checked_sub(policy.activation).and_then(|d| d.checked_div(policy.epoch_daa)) != Some(epoch)
                {
                    return false;
                }
                // A migration census may use the opening rank in the epoch
                // field of a pre-existing USED tombstone.
                return history.is_some_and(|r| r.capital >= LAPSED && (matches!(self, Self::Migration(_)) || r.epoch <= epoch))
                    || first_lead::ordinary_consumed(b, id);
            }
            // A dedicated block Lead is not an EXEC. A FastJob handoff
            // rekeys the offer but preserves the original acceptance DAA.
            if !exec {
                return true;
            }
            let Some(spent) = history else { return false };
            let bound = match claim.origin {
                PalwBudgetOriginV1::Moe2ExecBound { .. } | PalwBudgetOriginV1::FastJobOffer { .. } => true,
                PalwBudgetOriginV1::FastExecBound { offer_accepted_daa, .. } => offer_accepted_daa == claim.accepted_daa,
                _ => false,
            };
            if !bound
                || spent.capital != USED
                || !dedicated.insert(id)
                || claim.reserved.claims != 1
                || claim.reserved.block_units != 0
                || claim.reserved.final_weight != 0
            {
                return false;
            }
            match self {
                Self::Genesis(exec, policy) => {
                    claim.accepted_daa.checked_sub(policy.activation).and_then(|d| d.checked_div(policy.epoch_daa))
                        == Some(spent.epoch)
                        && (claim.reserved.reward_sompi == exec.reward_sompi
                            || (!claim.live
                                && !claim.open
                                && claim.reserved.reward_sompi == 0
                                && claim.consumed == PalwBudgetVectorV1::ZERO))
                }
                Self::Migration(_) => true,
            }
        })
    }
}

impl Schedule {
    /// Preserve the original before/after ordering even on rollback. Undo
    /// may remove an opening or restore a spend, but an encoded *forward*
    /// deletion or reversal must never be usable as a fresh grant.
    pub(in crate::palw_bond_budget_v1) fn apply_model_row(
        b: &mut Book,
        encoded_key: &[u8],
        old: &Option<Vec<u8>>,
        new: &Option<Vec<u8>>,
        revert: bool,
    ) -> Result<(), &'static str> {
        let (expected, install) = if revert { (new, old) } else { (old, new) };
        let k: Hash64 = borsh::from_slice(encoded_key).map_err(|_| "a budget row's key does not decode")?;
        let current = b.models.get(&k);
        if current.map(enc) != *expected {
            return Err("a budget row does not match the delta's expectation");
        }
        let target: Option<Row> = install.as_deref().map(borsh::from_slice).transpose().map_err(|_| "a budget row does not decode")?;
        let (before, after) = if revert { (target.as_ref(), current) } else { (current, target.as_ref()) };
        if !first_lead::valid_history_change(before, after) || !forward_listing(k, before, after) {
            return Err("first allocation history is not a forward transition");
        }
        if let Some(row) = target {
            b.models.insert(k, row);
        } else {
            b.models.remove(&k);
        }
        Ok(())
    }
}

fn forward_listing(k: Hash64, old: Option<&Row>, new: Option<&Row>) -> bool {
    if !old.is_some_and(listing_record) && !new.is_some_and(listing_record) {
        return true;
    }
    let Some(next) = new.filter(|r| listing_record(r)) else { return false };
    if k == pool() {
        return next.reserved_sompi == MARKER && old.is_none_or(|r| r.reserved_sompi == MARKER && r.epoch <= next.epoch);
    }
    let id = model(next);
    if id == Hash64::default() || key(id) != k || (next.capital >= LAPSED && next.reserved_sompi != MARKER) {
        return false;
    }
    let Some(prior) = old else { return true };
    if !listing_record(prior) || model(prior) != id {
        return false;
    }
    if prior.capital >= LAPSED {
        return prior == next;
    }
    if next.capital >= LAPSED {
        return true;
    }
    let filled_transfer = prior.reserved_sompi == TRANSFERRED_PARTIAL && next.reserved_sompi == NEW_LISTING && funded(next);
    (prior.reserved_sompi == next.reserved_sompi || filled_transfer)
        && (prior.capital == QUEUED || prior.capital >> 64 == next.capital >> 64)
        && prior.capital <= next.capital
        && (prior.epoch == next.epoch || (funded(next) && (!funded(prior) || prior.epoch == WAIT_READY)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tx::TransactionOutpoint;

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    fn fixture() -> (Schedule, Book, PalwBondBudgetPolicyV1) {
        let policy = crate::palw_values_p4_v1::palw_bond_budget_policy_provisional_v1();
        let mut b = Book::new(0, &policy);
        b.roll_epoch_v3(&palw_model_bond_allocation_estimate_v1(), 2, 1440, |_| (0, false), &BTreeMap::new(), |_, a| a, &mut vec![]);
        let card = first_lead::Policy {
            activation: 0,
            epoch_daa: 720,
            epoch_reward_limit: 100,
            dedicated_leads: 1,
            dedicated_reward: 5,
            lead_reward: 5,
            lifetime_daa: 720,
            budget_digest: policy.digest(),
        };
        let exec = GenesisExec { activation_daa: 1440, reward_sompi: 5, slots: 2 };
        (Schedule::Genesis(exec, card), b, policy)
    }

    #[test]
    fn first_exec_restore_binds_original_proposal_then_partial_rank() {
        let (schedule, mut b, _) = fixture();
        let (id, anchor) = (h(8), h(9));
        advance(&mut b, 2, 5, 0, false, |_| false, &mut vec![]).unwrap();
        plan_opening(&mut b, id, anchor, 1500, &mut vec![]).unwrap();
        b.accrue(2, &mut vec![]);
        advance(&mut b, 2, 5, 2, false, |_| false, &mut vec![]).unwrap();
        let mut b: Book = borsh::from_slice(&enc(&b)).unwrap();
        let check = |block, due| schedule.origins_match(&b, |m, a| (m == id && a == block).then_some(due), &BTreeMap::new());
        assert!(check(anchor, 1500));
        assert!(!check(h(10), 1500));
        assert!(!check(anchor, 1501));
        assert!(!plans_match(&b, 2, 1500));
        on_admitted_opening(&mut b, id, 3, anchor, 1499, &mut vec![]).unwrap();
        assert_eq!(entry(&b, id).unwrap().reserved_sompi, TRANSFERRED_PARTIAL);
        let ranks = BTreeMap::from([(id, 10)]);
        assert!(schedule.origins_match(&b, |_, _| None, &ranks));
        assert!(!schedule.origins_match(&b, |_, _| None, &BTreeMap::from([(id, 11)])));
        b.accrue(3, &mut vec![]);
        advance(&mut b, 2, 5, 3, false, |_| true, &mut vec![]).unwrap();
        assert_eq!(entry(&b, id).unwrap().epoch, WAIT_READY);
        assert!(schedule.origins_match(&b, |_, _| None, &ranks));
        assert!(!schedule.origins_match(&b, |_, _| None, &BTreeMap::new()));
        b.models.get_mut(&key(id)).unwrap().reserved_sompi = MARKER;
        assert!(!schedule.origins_match(&b, |_, _| None, &ranks));
    }

    #[test]
    fn first_exec_restore_requires_one_spend_but_not_an_expired_claim() {
        let (schedule, mut b, policy) = fixture();
        let (id, claim) = (h(8), h(9));
        prefunded_listing_for_test(&mut b, id, 5);
        let bond = PalwBondKeyV2(TransactionOutpoint::new(h(10), 1));
        let origin = PalwBudgetOriginV1::FastJobOffer { expires_at: 1550, offer: h(11), source_anchor: h(12) };
        let ask = PalwBudgetAskV1 { reward_sompi: 5, liability_sompi: 20, ..Default::default() };
        assert_eq!(
            b.reserve_first_exec_v1(&policy, crate::constants::MAX_SOMPI, claim, bond, id, 1441, ask, origin, &mut vec![]),
            Ok(Some(first_lead::DEDICATED_DEBIT))
        );
        let mut b: Book = borsh::from_slice(&enc(&b)).unwrap();
        assert!(schedule.spends_match(&b, 1441));
        assert!(!schedule.spends_match(&b, 1440));
        let receipt = b.claims[&claim];
        b.claims.get_mut(&claim).unwrap().accepted_daa = 1439;
        assert!(!schedule.spends_match(&b, 1441));
        b.claims.insert(claim, receipt);
        b.claims.get_mut(&claim).unwrap().model = None;
        assert!(!schedule.spends_match(&b, 1441));
        b.claims.insert(claim, receipt);
        b.claims.insert(h(13), receipt);
        assert!(!schedule.spends_match(&b, 1441));
        b.claims.remove(&h(13));
        let spent = b.models.remove(&key(id)).unwrap();
        assert!(!schedule.spends_match(&b, 1441));
        b.models.insert(key(id), row(2, id, LAPSED));
        assert!(!schedule.spends_match(&b, 1441));
        b.models.insert(key(id), row(3, id, USED));
        assert!(!schedule.spends_match(&b, 2161));
        b.models.insert(key(id), spent);
        b.claims.get_mut(&claim).unwrap().reserved.reward_sompi = 1;
        assert!(!schedule.spends_match(&b, 1441));
        b.claims.insert(claim, receipt);
        assert_eq!(b.expire_unawarded_exec_reward(&claim, &mut vec![]), Ok(5));
        assert!(schedule.spends_match(&b, 1550));
        b.release_due(1441 + policy.window_daa, &mut vec![]);
        assert!(b.claim_row(&claim).is_none());
        assert!(schedule.spends_match(&b, 1441 + policy.window_daa));
        assert_eq!(entry(&b, id).unwrap().capital, USED);
    }

    #[test]
    fn first_exec_restore_applies_the_original_ordinary_acceptance_boundary() {
        let (schedule, mut b, policy) = fixture();
        let (id, claim) = (h(8), h(9));
        let bond = PalwBondKeyV2(TransactionOutpoint::new(h(10), 1));
        advance(&mut b, 2, 5, 0, false, |_| false, &mut vec![]).unwrap();
        b.reserve_liable_moded_v1(
            &policy,
            crate::constants::MAX_SOMPI,
            claim,
            bond,
            Some((id, 2)),
            1440,
            PalwBudgetVectorV1 { claims: 1, ..PalwBudgetVectorV1::ZERO },
            0,
            PalwBudgetOriginV1::Rider,
            true,
            PalwHoldModeV1::for_origin(PalwBudgetOriginV1::Rider),
            &mut vec![],
        )
        .unwrap();
        assert!(schedule.spends_match(&b, 1440));
        b.claims.get_mut(&claim).unwrap().model = Some((id, 3));
        assert!(!schedule.spends_match(&b, 2160));
        b.claims.get_mut(&claim).unwrap().model = Some((id, 2));
        b.models.remove(&key(id));
        assert!(!schedule.spends_match(&b, 1440));
        b.claims.get_mut(&claim).unwrap().accepted_daa = 1439;
        assert!(schedule.spends_match(&b, 2161));
        b.claims.get_mut(&claim).unwrap().accepted_daa = 2161;
        assert!(!schedule.spends_match(&b, 2161));
    }

    #[test]
    fn first_exec_replay_only_undo_can_revive_or_delete_a_listing() {
        let (_, mut b, _) = fixture();
        let id = h(8);
        b.accrue(5, &mut vec![]);
        let before = b.clone();
        let mut j = vec![];
        advance(&mut b, 2, 5, 5, true, |_| true, &mut j).unwrap();
        on_opening(&mut b, id, 1, &mut j).unwrap();
        advance(&mut b, 2, 5, 0, true, |_| true, &mut j).unwrap();
        let live = Some(enc(&entry(&b, id).unwrap()));
        mark_used(&mut b, id, 2, &mut j);
        let spent = Some(enc(&entry(&b, id).unwrap()));
        let after = b.clone();
        let table = PALW_BUDGET_TABLE_MODELS_V1;
        assert!(b.apply_row(table, &enc(&key(id)), &spent, &None, false).is_err());
        assert!(b.apply_row(table, &enc(&key(id)), &spent, &live, false).is_err());
        assert!(b.apply_row(table, &enc(&pool()), &Some(enc(&after.models[&pool()])), &None, false).is_err());
        assert!(b == after);
        for undo in [true, false, true, false] {
            for i in 0..j.len() {
                let PalwBudgetWriteV1::Row { table, key, old, new } = &j[if undo { j.len() - i - 1 } else { i }] else { panic!() };
                b.apply_row(*table, key, old, new, undo).unwrap();
            }
            assert!(&b == if undo { &before } else { &after });
        }
    }
}
