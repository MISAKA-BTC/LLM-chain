//! Original contract markers and cross-table checks on authenticated state import.
use super::*;
use crate::palw_kernel_route_v1::PalwKernelRouteStateV1;
use crate::palw_native_resource_v1::{NativeCoverageV1, NativeDemandLeaseV1, TirNativeRequestsV1, reserve_native_requests_v1};
use crate::palw_state_v2::palw_bond_budget_fold_v1::{legacy_queue_liability_id_v1, native_reporter_binding_id_v1};
use crate::palw_vesting_v1::palw_reporter_payout_key_v1;

type Checked<T> = Result<T, PalwStateV2Error>;

fn bind_at_acceptance(b: &mut TransitionBuilder<'_>, tag: u8, id: Hash64, accepted: u64) -> Checked<()> {
    let Some(policy) = b.extras.bmr1_policy.filter(|p| accepted >= p.from_daa) else { return Ok(()) };
    bind_split(b, tag, id, accepted, policy.id(), APPROVED_FINDER40)
}

pub(in crate::palw_state_v2) fn bind_service(b: &mut TransitionBuilder<'_>, id: Hash64, accepted: u64) -> Checked<()> {
    bind_at_acceptance(b, SERVICE40, id, accepted)
}

pub(in crate::palw_state_v2::bmr1) fn bind_producer(b: &mut TransitionBuilder<'_>, id: Hash64, accepted: u64) -> Checked<()> {
    bind_at_acceptance(b, PRODUCER40, id, accepted)
}

pub(in crate::palw_state_v2) fn service_split(route: &PalwKernelRouteStateV1, id: Hash64) -> std::io::Result<CourtSplit> {
    split_for(route, SERVICE40, id)
}

pub(super) fn records(route: &PalwKernelRouteStateV1, prefix: Vec<u8>) -> impl Iterator<Item = Checked<(Hash64, &[u8])>> {
    let offset = prefix.len();
    route
        .aux
        .range((TABLE, prefix.clone())..)
        .take_while(move |((table, k), _)| *table == TABLE && k.starts_with(&prefix))
        .map(move |((_, k), v)| Ok((Hash64::from_bytes(k[offset..].try_into().map_err(|_| INVALID)?), v.as_slice())))
}

pub(in crate::palw_state_v2) fn validate_recoveries(state: &PalwChainStateV2) -> Checked<()> {
    audit(state, APPROVED_FINDER40)
}

// A legacy cash award moves from the vesting row to the payout queue.
// Neither survives the final payment. A native income binding may survive
// both, including for a pre-migration winner who still uses legacy cash.
pub(super) fn check_disbursement(
    state: &PalwChainStateV2,
    id: Hash64,
    payable: u64,
    payload: Option<Hash64>,
    named: Option<PalwBondKeyV2>,
) -> Checked<()> {
    let pending = state.reward_pending(&id);
    let vesting = state.reporter_reward(&id);
    let queue = palw_reporter_payout_key_v1(&id);
    let queued = state.pending_payout(&queue);
    let cash = vesting.or(queued);
    if vesting.is_some() && queued.is_some()
        || cash.is_some_and(|r| pending.is_some() || payable == 0 || r.amount != payable || payload.is_some_and(|v| v != r.payload))
    {
        return Err(INVALID);
    }
    let Some(budget) = state.bond_budget.as_ref() else { return Ok(()) };
    let award = native_reporter_binding_id_v1(id);
    let binding = budget.reporter_income.get(&award);
    // Pre-migration cash has its own quarantine key. Its payee bond is
    // unknown. After the physical payout this row outlives the cash by W.
    if let Some(legacy) = budget.reporter_income.get(&legacy_queue_liability_id_v1(queue)) {
        if binding.is_some()
            || pending.is_some()
            || payable == 0
            || legacy.recipient.is_some()
            || legacy.queue != Some(queue)
            || legacy.maximum != payable
            || payload.is_some_and(|v| v != legacy.payload)
            || cash.is_some_and(|r| legacy.paid_daa.is_some() || r.payload != legacy.payload)
        {
            return Err(INVALID);
        }
    }
    // A deferred income row retains its full original reserve across
    // partial tranches. It cannot coexist with a second legacy cash leg.
    if let Some(debt) = budget.claims.get(&award) {
        let winner = binding.ok_or(INVALID)?;
        if debt.origin != crate::palw_bond_budget_v1::PalwBudgetOriginV1::DeferredReporterIncome
            || cash.is_some()
            || pending.is_some()
            || winner.recipient != Some(debt.bond)
            || winner.awarded_daa != Some(debt.accepted_daa)
            || debt.reserved.reward_sompi != payable
            || debt.consumed.reward_sompi > payable
        {
            return Err(INVALID);
        }
    }
    if let Some(binding) = binding {
        let record = state.consumed_offence(&id).ok_or(INVALID)?;
        let recipient = binding.recipient.ok_or(INVALID)?;
        if recipient.0 == record.accused || binding.accepted_daa != record.accepted_daa || named.is_some_and(|bond| recipient != bond)
        {
            return Err(INVALID);
        }
        if let Some(p) = pending {
            let winner = p.best.ok_or(INVALID)?;
            if binding.awarded_daa.is_some()
                || binding.maximum != p.amount
                || recipient != winner.reporter
                || binding.payload != winner.payload
            {
                return Err(INVALID);
            }
        } else if payable == 0
            || binding.maximum != payable
            || binding.awarded_daa.is_none()
            || payload.is_some_and(|v| v != binding.payload)
            || cash.is_some_and(|r| r.payload != binding.payload)
        {
            return Err(INVALID);
        }
    }
    Ok(())
}

// The debit increments this lot's sequence. A later legitimate debit may
// use the same index, but never the same pre-debit sequence.
type Opening<'a> = (&'a (u8, Vec<u8>), u64);

struct Debits<'a> {
    entries: Vec<Opening<'a>>,
    _lease: Option<NativeDemandLeaseV1>,
}

impl<'a> Debits<'a> {
    fn new(route: &PalwKernelRouteStateV1) -> Checked<Self> {
        // Each disjoint prefix contributes at most one debit per row.
        // The extra row of a two-lot producer verdict owns the second.
        let count = [row(COLLECTION, &[]), producer::COLLECTION_PREFIX.to_vec(), producer::LOT_PAIR_PREFIX.to_vec()]
            .into_iter()
            .map(|prefix| records(route, prefix).count())
            .sum::<usize>();
        if count == 0 {
            return Ok(Self { entries: Vec::new(), _lease: None });
        }
        let mut requests = TirNativeRequestsV1::new();
        requests.exact_v1::<Opening<'_>>(count as u64).map_err(PalwStateV2Error::NativeResource)?;
        let lease = reserve_native_requests_v1(requests.bytes_v1()).map_err(PalwStateV2Error::NativeResource)?;
        let mut entries = Vec::new();
        entries.try_reserve_exact(count).map_err(|e| {
            PalwStateV2Error::NativeResource(NativeCoverageV1::unsupported::<Opening<'_>>(
                "Court recovery import workspace",
                &e.to_string(),
            ))
        })?;
        Ok(Self { entries, _lease: lease })
    }

    fn finish(mut self) -> Checked<()> {
        self.entries.sort_unstable();
        if self.entries.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(INVALID);
        }
        Ok(())
    }

    fn record(&mut self, state: &'a PalwChainStateV2, funding: PalwBondKeyV2, index: u64, opening: u64, amount: u64) -> Checked<Lot> {
        let lot = state.bmr1_lot_checked_v1(funding, index)?.ok_or(INVALID)?;
        if opening > lot.sequence || amount > 0 && opening == lot.sequence {
            return Err(INVALID);
        }
        if amount > 0 {
            let route = state.kernel_route.as_ref().ok_or(INVALID)?;
            let (key, _) = route.aux.get_key_value(&(TABLE, lot_key(funding, index))).ok_or(INVALID)?;
            self.entries.push((key, opening));
        }
        Ok(lot)
    }

    fn producer(&mut self, state: &'a PalwChainStateV2, id: Hash64, c: &crate::palw_bmr1::CourtCollection) -> Checked<()> {
        let consumed = state.consumed_offence(&id).ok_or(INVALID)?;
        if palw_court_conviction_offence_id_v1(&c.funding.0, &c.claim) != id
            || consumed.kind != PalwOffenceKindV1::CourtConviction
            || consumed.claim_id != c.claim
            || consumed.accused != c.funding.0
            || consumed.collected != c.offence.collected
            || c.offence.collected == 0
            || c.offence.ceiling > consumed.amount
            || c.offence.purpose != Purpose::Mining
        {
            return Err(INVALID);
        }
        type Debit = (u64, u64, u64);
        let key = [producer::LOT_PAIR_PREFIX, id.as_byte_slice()].concat();
        let pair = read::<(Debit, Debit)>(state, key)?;
        let mut verify = |(index, opening, amount): Debit| {
            let lot = self.record(state, c.funding, index, opening, amount)?;
            if amount == 0 || lot.owner != c.offence.defendant || lot.model != c.offence.model || lot.purpose != c.offence.purpose {
                return Err(INVALID);
            }
            Ok(())
        };
        if let Some((first, second)) = pair {
            if (first.0, first.1) != (c.lot_index, c.lot_sequence)
                || first.0 == second.0
                || first.2.checked_add(second.2) != Some(c.offence.collected)
            {
                return Err(INVALID);
            }
            verify(first)?;
            verify(second)
        } else {
            verify((c.lot_index, c.lot_sequence, c.offence.collected))
        }
    }
}

pub(super) fn audit(state: &PalwChainStateV2, fence: Option<Finder40Fence>) -> Checked<()> {
    let Some(route) = state.kernel_route.as_ref() else { return Ok(()) };
    for tag in [FINDER40, SERVICE40, PRODUCER40] {
        for entry in records(route, row(tag, &[])) {
            let (id, raw) = entry?;
            let (cut, accepted): (u64, u64) = borsh::from_slice(raw).map_err(|_| INVALID)?;
            let rule = fence.ok_or(INVALID)?;
            if cut != rule.activation_daa
                || accepted < cut
                || route.header.policy.network_domain != rule.network_domain.as_bytes()
                || state.last_point().is_some_and(|p| p.daa_score < accepted)
            {
                return Err(INVALID);
            }
            if tag == FINDER40 {
                let miner: Contract = route.aux_row(TABLE, &row(MINER, id.as_byte_slice())).ok_or(INVALID)?;
                if miner.profile != rule.responsibility_profile || accepted >= miner.deadline {
                    return Err(INVALID);
                }
            }
            if tag == PRODUCER40 && state.claim(&id).is_some_and(|c| c.accepted_daa != accepted) {
                return Err(INVALID);
            }
            if tag == SERVICE40 {
                let duty = state.tb1_common_service_duty(id)?.ok_or(INVALID)?;
                if accepted >= duty.service_until_exclusive {
                    return Err(INVALID);
                }
            }
        }
    }

    // A post-Final producer's lot receipt describes the debit. Only its
    // corresponding new-contract payment enters the combined counters.
    let mut debits = Debits::new(route)?;
    for entry in records(route, producer::LOT_PAIR_PREFIX.to_vec()) {
        let (id, _) = entry?;
        if !route.aux.contains_key(&(TABLE, producer::collection_key(id))) {
            return Err(INVALID);
        }
    }
    for entry in records(route, producer::COLLECTION_PREFIX.to_vec()) {
        let (id, raw) = entry?;
        let c: crate::palw_bmr1::CourtCollection = borsh::from_slice(raw).map_err(|_| INVALID)?;
        let split = split_for(route, PRODUCER40, c.claim).map_err(|_| INVALID)?;
        debits.producer(state, id, &c)?;
        let amount = c.offence.collected;
        if split == CourtSplit::Legacy49 {
            // Legacy producer receipts fix the allocation but retain no
            // terminal payee after cash drains. Check all surviving rows.
            if state
                .reward_pending(&id)
                .is_some_and(|p| p.amount == 0 || p.amount != c.finder_allocation || p.evidence_id != Hash64::default())
            {
                return Err(INVALID);
            }
            check_disbursement(state, id, c.finder_allocation, None, None)?;
        }
        if amount > c.offence.ceiling
            || split.reserve(amount.into()) != u128::from(c.finder_allocation)
            || c.finder_allocation.checked_add(c.initial_burn) != Some(amount)
            || state.qf1_bmr1_recovery(id).is_some()
            || (split == CourtSplit::Finder40 && !producer_award::matches_debit(state, id, &c))
        {
            return Err(INVALID);
        }
    }

    let mut sums = producer_award::audit(state, route)?;
    for entry in records(route, row(COLLECTION, &[])) {
        let (id, raw) = entry?;
        let r: RecoveryReceipt = borsh::from_slice(raw).map_err(|_| INVALID)?;
        let consumed = state.consumed_offence(&id).ok_or(INVALID)?;
        let pending = state.reward_pending(&id);
        let due = pending.map_or(0, |p| p.amount);
        check_disbursement(state, id, r.awarded, r.finder_output, None)?;
        let lot = debits.record(state, r.funding, r.lot, r.opening_sequence, r.principal_debit)?;
        let service = consumed.kind == PalwOffenceKindV1::Tb1ReleaseConflict;
        let split = if service { service_split(route, r.claim) } else { split_from_route(route, r.claim) }.map_err(|_| INVALID)?;
        if consumed.claim_id != r.claim
            || consumed.collected != r.principal_debit
            || consumed.accused != r.funding.0
            || consumed.amount != r.cap
            || r.principal_debit > r.cap
            || r.filing_daa > consumed.accepted_daa
            || r.initial_burn.checked_add(r.finder_reserve) != Some(r.principal_debit)
            || pending.is_some_and(|p| p.evidence_id != r.evidence || p.amount == 0)
            || pending.and_then(|p| p.best).is_some_and(|winner| winner.reporter == r.funding || winner.committed_daa >= r.filing_daa)
            || (r.awarded != 0) != r.finder_output.is_some()
            || [due, r.awarded, r.terminal_burn].into_iter().filter(|x| *x != 0).count() > 1
            || due.checked_add(r.awarded).and_then(|s| s.checked_add(r.terminal_burn)) != Some(r.finder_reserve)
        {
            return Err(INVALID);
        }
        // GC2 P2 has an independent ordered archive reader. A QF1 Panel's
        // legacy predecessor is exactly the Miner of this same filing.
        let panel = consumed.kind == PalwOffenceKindV1::PanelFalseValidV2;
        let role = |tag| route.aux_row::<Contract>(TABLE, &row(tag, r.claim.as_byte_slice()));
        let ordinary = panel && lot.purpose == Purpose::Panel;
        let contract_tag = match consumed.kind {
            PalwOffenceKindV1::ExecutorRefuted => Some(MINER),
            PalwOffenceKindV1::DaDefault => Some(SUPPLIER),
            PalwOffenceKindV1::PanelFalseValidV2 if ordinary => Some(PANEL),
            PalwOffenceKindV1::PanelFalseValidV2 if lot.purpose == Purpose::GateC => None,
            PalwOffenceKindV1::Tb1ReleaseConflict if lot.purpose == Purpose::CommonService => None,
            PalwOffenceKindV1::CourtConviction => None, // Minimal-work source verified by its archive.
            _ => return Err(INVALID),
        };
        if let Some(tag) = contract_tag {
            let c = role(tag).ok_or(INVALID)?;
            if offence_id(r.claim, tag, c) != id
                || c.bond != r.funding
                || c.index != r.lot
                || c.cap != r.cap
                || c.operator != lot.owner
                || c.model != lot.model
                || duty(tag)?.purpose() != lot.purpose
                || c.execution != consumed.execution_root
            {
                return Err(INVALID);
            }
        }
        let preceding = if ordinary && split == CourtSplit::Legacy49 {
            role(MINER)
                .and_then(|c| state.qf1_bmr1_recovery(offence_id(r.claim, MINER, c)))
                .map_or(0, |prior| u128::from(prior.principal_debit))
        } else {
            0
        };
        if (!panel || ordinary || split == CourtSplit::Finder40)
            && split.individual_share(preceding, r.principal_debit) != u128::from(r.finder_reserve)
        {
            return Err(INVALID);
        }
        sums.recovered = sums.recovered.checked_add(r.principal_debit.into()).ok_or(INVALID)?;
        sums.finder_reserved = sums.finder_reserved.checked_add(due.into()).ok_or(INVALID)?;
        sums.finder_awarded = sums.finder_awarded.checked_add(r.awarded.into()).ok_or(INVALID)?;
        sums.court_burn =
            sums.court_burn.checked_add(r.initial_burn.into()).and_then(|s| s.checked_add(r.terminal_burn.into())).ok_or(INVALID)?;
    }
    debits.finish()?;
    let stored = state.bmr1_supply_totals()?;
    if (stored.recovered, stored.finder_reserved, stored.finder_awarded, stored.court_burn)
        != (sums.recovered, sums.finder_reserved, sums.finder_awarded, sums.court_burn)
    {
        return Err(INVALID);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;
    use crate::palw_state_v2::bmr1::common_tb1::{ASSIGNMENT, CommonServiceDuty};

    #[test]
    fn finder40_service_marker_requires_original_unexpired_assignment() {
        let hash = Hash64::from_u64_word;
        let fence = Some(Finder40Fence { network_domain: hash(1), responsibility_profile: hash(2), activation_daa: 10 });
        let mut state = PalwChainStateV2::genesis();
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(hash(1), hash(3)), None, Default::default());
        let id = hash(4);
        let marker = (TABLE, row(SERVICE40, id.as_byte_slice()));
        route.aux.insert(marker.clone(), borsh::to_vec(&(10u64, 11u64)).unwrap());
        state.kernel_route = Some(route);
        assert!(audit(&state, fence).is_err());

        let duty = CommonServiceDuty {
            seats: std::array::from_fn(|i| {
                let owner = hash(20 + i as u64);
                (owner, PalwBondKeyV2(crate::tx::TransactionOutpoint::new(owner, 0)))
            }),
            service_until_exclusive: 12,
            evidence_until_exclusive: 14,
            exposure_sompi: 10,
        };
        let route = state.kernel_route.as_mut().unwrap();
        route.aux.insert((TABLE, [ASSIGNMENT, id.as_byte_slice()].concat()), borsh::to_vec(&duty).unwrap());
        assert!(audit(&state, fence).is_ok());

        let route = state.kernel_route.as_mut().unwrap();
        route.aux.insert(marker, borsh::to_vec(&(10u64, 12u64)).unwrap());
        assert!(audit(&state, fence).is_err());
    }

    #[test]
    fn court_legacy_queue_quarantine_outlives_payment_and_expires() {
        use crate::palw_bond_budget_v1::{PalwBondBudgetPolicyV1, PalwBondBudgetStateV1, PalwReporterIncomeBindingV1};
        let id = Hash64::from_u64_word(1);
        let payout = PalwPayoutV2 { payload: Hash64::from_u64_word(2), amount: 49 };
        let queue = palw_reporter_payout_key_v1(&id);
        let legacy = legacy_queue_liability_id_v1(queue);
        let policy = PalwBondBudgetPolicyV1::unapproved_probe_v1();
        let mut budget = PalwBondBudgetStateV1::new(10, &policy);
        let mut journal = Vec::new();
        budget
            .bind_reporter_income_v1(
                legacy,
                PalwReporterIncomeBindingV1 {
                    recipient: None,
                    payload: payout.payload,
                    maximum: payout.amount,
                    accepted_daa: 10,
                    awarded_daa: None,
                    queue: Some(queue),
                    paid_daa: None,
                    historical_boundary: None,
                },
                &mut journal,
            )
            .unwrap();
        let mut state = PalwChainStateV2::genesis();
        state.bond_budget = Some(budget);
        let check = |state: &PalwChainStateV2| check_disbursement(state, id, payout.amount, Some(payout.payload), None);
        state.reporter_rewards.insert(id, payout);
        check(&state).unwrap();
        state.reporter_rewards.remove(&id);
        state.pending_payouts.insert(queue, payout);
        check(&state).unwrap();
        state.pending_payouts.remove(&queue);
        state.bond_budget.as_mut().unwrap().confirm_unattributed_payment_v1(legacy, 12, &mut journal).unwrap();
        check(&state).unwrap();
        state.pending_payouts.insert(queue, payout);
        assert!(check(&state).is_err());
        state.pending_payouts.remove(&queue);
        let budget = state.bond_budget.as_mut().unwrap();
        budget.release_reporter_income_v1(&policy, 12 + policy.window_daa, &mut journal);
        assert!(!budget.reporter_income.contains_key(&legacy));
        check(&state).unwrap();
    }
}
