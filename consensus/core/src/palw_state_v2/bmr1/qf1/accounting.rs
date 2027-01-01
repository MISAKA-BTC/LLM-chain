//! Original contract markers and cross-table checks on authenticated state import.
mod restore;
mod recovery;
pub(in crate::palw_state_v2) use recovery::check_recovery_entries;

use super::*;
use crate::palw_kernel_route_v1::PalwKernelRouteStateV1;
use crate::palw_native_resource_v1::{NativeCoverageV1, NativeDemandLeaseV1, TirNativeRequestsV1, reserve_native_requests_v1};
use crate::palw_state_v2::palw_bond_budget_fold_v1::{legacy_queue_liability_id_v1, native_reporter_binding_id_v1};
use crate::palw_vesting_v1::palw_reporter_payout_key_v1;

type Checked<T> = Result<T, PalwStateV2Error>;

fn bind_at_acceptance(b: &mut TransitionBuilder<'_>, tag: u8, id: Hash64, accepted: u64) -> Checked<()> {
    let fence = accepting_fence(b)?;
    let Some(policy) = b.extras.bmr1_policy.filter(|p| accepted >= p.from_daa) else { return Ok(()) };
    bind_split(b, tag, id, accepted, policy.id(), fence)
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

impl PalwChainStateV2 {
    /// Full selected-branch audit for startup and imports, outside the per-block path.
    pub fn check_bmr1_recoveries_v1(&self) -> Result<(), PalwStateV2Error> {
        // On a replayed suffix the earlier carriage checks describe its
        // base, so check the selected reservation indexes again.
        restore::replayed_reservations(self)?;
        if let Some(route) = &self.kernel_route {
            crate::palw_state_v2::qf1_terminal_court::split_cases::validate_snapshot(route)
                .map_err(|_| PalwStateV2Error::DeltaMismatch("restored split witness differs from its paid Court receipt"))?;
        }
        validate_recoveries(self)
    }
}

pub(in crate::palw_state_v2) fn validate_recoveries(state: &PalwChainStateV2) -> Checked<()> {
    let public = state.gc2_public_activation().map_err(|_| INVALID)?;
    let stage = state.gc2_public_court().map_err(|_| INVALID)?;
    audit(state, finder40_fence(stage.as_ref(), public.as_ref())?)?;
    crate::palw_state_v2::qf1_terminal_court::selected_v3::check_response_restore(state)?;
    restore::check(state)
}

// Reveals use the submitter's own slot. The commitment sweep protects
// that slot until the pending reward closes, even after the usual TTL.
// Immediate priority awards and closed rewards have no such guarantee.
fn check_reveal(
    state: &PalwChainStateV2,
    kind: PalwOffenceKindV1,
    receipt: RecoveryReceipt,
    owner: Hash64,
    winner: PalwRewardWinnerV1,
) -> Checked<()> {
    let prior = state.reporter_commitment_of(&winner.commitment, &winner.reporter).ok_or(INVALID)?;
    let reporter = state.bond(&winner.reporter).ok_or(INVALID)?;
    if receipt.evidence == Hash64::default()
        || winner.reporter == receipt.funding
        || reporter.operator_id == owner
        || winner.commitment == Hash64::default()
        || winner.committed_daa >= receipt.filing_daa
        || prior.reporter != winner.reporter
        || prior.committed_daa != winner.committed_daa
        || reporter.registered_daa > winner.committed_daa
        || reporter.payout_payload != winner.payload
        || !submitted(state, receipt, winner.reporter, kind)?
    {
        return Err(INVALID);
    }
    Ok(())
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
    if let Some(p) = pending {
        let record = state.consumed_offence(&id).ok_or(INVALID)?;
        if p.reveal_until <= record.accepted_daa {
            return Err(INVALID);
        }
        if !p.accepts_reveals()
            && let Some(winner) = p.best
        {
            if winner.committed_daa != 0
                || winner.commitment != Hash64::default()
                || winner.reporter.0 == record.accused
                || state
                    .bond(&winner.reporter)
                    .is_some_and(|b| b.registered_daa > record.accepted_daa || b.payout_payload != winner.payload)
            {
                return Err(INVALID);
            }
        }
    }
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

    // V2 retains the actual assignment DAA even after all four seats
    // release. Losing its rate marker cannot revive the legacy split.
    // V1 has no such historical clock. Never substitute the sweep DAA.
    if let Some(rule) = fence {
        for entry in records(route, common_tb1::VERSION_V2.to_vec()) {
            let (id, _) = entry?;
            let (accepted, _) = state.tb1_common_service_release_v2(id)?.ok_or(INVALID)?;
            let expected = (accepted >= rule.activation_daa).then_some((rule.activation_daa, accepted));
            if read::<(u64, u64)>(state, row(SERVICE40, id.as_byte_slice()))? != expected {
                return Err(INVALID);
            }
        }
    }
    work_filing::audit_filings(state, route)?;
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
            || crate::palw_native_settlement_v1::conditional::available(amount, 0, c.initial_burn, c.finder_allocation) != Some(0)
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
        if consumed.kind == PalwOffenceKindV1::CourtConviction {
            // The archive checks actor -> receipt. Reverse that join here:
            // a surplus receipt must not survive merely because totals match.
            let (actor, point, evidence) =
                state.minimal_work_debit_actor(r.claim, |a| minimal_work_offence_id(a) == id).map_err(|_| INVALID)?;
            if r.decision != point.block
                || r.evidence_case != point.block
                || r.filing_daa != point.daa_score
                || consumed.accepted_daa != point.daa_score
                || r.evidence != evidence
                || r.case != actor.fault
                || r.funding != actor.responsibility_source
                || r.lot != actor.liability_lot
            {
                return Err(INVALID);
            }
            check_minimal_work_recovery(state, &actor, &r)?;
            if split == CourtSplit::Finder40 {
                work_filing::check_receipt(state, r)?;
            }
        }
        if consumed.claim_id != r.claim
            || consumed.collected != r.principal_debit
            || consumed.accused != r.funding.0
            || consumed.amount != r.cap
            || r.filing_daa > consumed.accepted_daa
            || r.remaining_reserve() != Some(due)
            || pending.is_some_and(|p| p.evidence_id != r.evidence || p.amount == 0)
        {
            return Err(INVALID);
        }
        if let Some(winner) = pending.and_then(|p| p.best) {
            check_reveal(state, consumed.kind, r, lot.owner, winner)?;
            // Replay the same cross-role exclusion as apply_reporter_revealed.
            // A released service bond may have left. Its lot still fixes the
            // operator checked above. Legacy work has no retained actor set.
            let retained = match consumed.kind {
                PalwOffenceKindV1::CourtConviction => split == CourtSplit::Finder40,
                PalwOffenceKindV1::Tb1ReleaseConflict => state.bond(&r.funding).is_some(),
                _ => true,
            };
            if retained && !independent(state, id, r.claim, winner.reporter)? {
                return Err(INVALID);
            }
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
            // Only the Miner and ordinary Panel share the first QF1 filing.
            // A supplier default comes from its own paid material request.
            if matches!(tag, MINER | PANEL)
                && (r.filing_daa >= c.deadline
                    || filing_from_route(route, r.claim).map_err(|_| INVALID)? != (r.evidence, r.evidence_case, r.filing_daa))
            {
                return Err(INVALID);
            }
            // Clocked direct adjudication pays for and decides the case
            // atomically. Historical two-step cases and supplier defaults
            // have separate source and decision coordinates.
            if matches!(tag, MINER | PANEL) && state.qf1_deadlines(r.claim).is_some() {
                let adjudicated = crate::palw_state_v2::qf1_terminal_court::checked_first_refutation(route, r.claim)
                    .map_err(|_| INVALID)?
                    .ok_or(INVALID)?;
                let (_, payer) = adjudicated.filing.funding.ok_or(INVALID)?;
                if r.case != r.decision
                    || r.case != r.evidence_case
                    || r.case != adjudicated.case
                    || r.decision != adjudicated.decision
                    || r.filing_daa != consumed.accepted_daa
                    || read::<bool>(state, filing_key(r.claim, r.evidence, payer))? != Some(true)
                {
                    return Err(INVALID);
                }
            }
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
    fn court_reveals_restore_the_first_commit_and_its_filing_across_reorg() {
        for activation in [None, Some(2)] {
            check_reveals(activation);
        }
    }

    fn check_reveals(activation: Option<u64>) {
        let h = Hash64::from_u64_word;
        let bond = |n| PalwBondKeyV2(crate::tx::TransactionOutpoint::new(h(n), 0));
        let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0).unwrap().with_rcore_plus_mirrors(
            Some(0),
            100,
            Vec::new(),
        );
        let extras = PalwTransitionExtrasV1::default();
        let mut state = PalwChainStateV2::genesis();
        state.kernel_route = Some(PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(4), h(5)), None, Default::default()));
        let mut b = TransitionBuilder::new(&state, &params, false, false, false, false, &extras);
        let claim = h(6);
        let evidence = h(7);
        let fence =
            activation.map(|activation_daa| Finder40Fence { network_domain: h(4), responsibility_profile: h(8), activation_daa });
        bind_court_split(&mut b, claim, 2, h(8), fence).unwrap();
        for n in 1..=3 {
            b.write_bond(
                bond(n),
                Some(PalwBondStateV2 {
                    pubkey: vec![n as u8],
                    operator_id: h(n),
                    collateral: 100_000,
                    slashed: 0,
                    status: PalwBondStatusV2::Active,
                    registered_daa: 0,
                    payout_payload: h(n),
                    capable_classes: Default::default(),
                }),
            )
            .unwrap();
        }
        let contract = Contract {
            block: h(9),
            execution: h(10),
            model: h(11),
            profile: h(8),
            actor: h(1),
            operator: h(1),
            payout_at_acceptance: h(1),
            bond: bond(1),
            index: 1,
            cap: 101,
            deadline: 20,
        };
        reserve(&mut b, 2, claim, MINER, contract).unwrap();
        let id = offence_id(claim, MINER, contract);
        let point = |daa: u64| PalwBlockContextV2 { block: h(daa + 20), daa_score: daa, blue_score: daa, subsidy: 0 };
        let salt = [5; 32];
        for n in [2, 3] {
            let commitment = palw_reporter_commitment_v1(&id, &evidence, &bond(n), &salt);
            apply_reporter_committed(&mut b, &point(n + 3), commitment, bond(n)).unwrap();
        }
        let filing = row(FILING, claim.as_byte_slice());
        b.write_kernel_row_encoded_v1(TABLE, &filing, Some(&(evidence, h(12), 7u64))).unwrap();
        let payer = |n: u8| filing_key(claim, evidence, kaspa_hashes::blake2b_512_address_payload(&[n]));
        for n in [2, 3] {
            b.write_kernel_row_encoded_v1(TABLE, &payer(n), Some(&true)).unwrap();
        }
        settle(&mut b, &point(8), claim, h(12)).unwrap();
        apply_reporter_revealed(&mut b, &point(9), id, bond(3), &salt).unwrap();
        audit(&b.state, fence).unwrap();
        let from = b.entries.len();
        let root = b.state.state_root();
        apply_reporter_revealed(&mut b, &point(9), id, bond(2), &salt).unwrap();
        assert!(apply_reporter_revealed(&mut b, &point(9), id, bond(3), &salt).is_err());
        let winner = |s: &PalwChainStateV2| s.reward_pending(&id).unwrap().best.unwrap();
        assert_eq!(winner(&b.state).reporter, bond(2));
        let selected = b.state.state_root();
        for entry in b.entries[from..].iter().rev() {
            apply_delta_entry(&mut b.state, entry, true).unwrap();
        }
        assert_eq!(b.state.state_root(), root);
        assert_eq!(winner(&b.state).reporter, bond(3));
        audit(&b.state, fence).unwrap();
        for entry in &b.entries[from..] {
            apply_delta_entry(&mut b.state, entry, false).unwrap();
        }
        assert_eq!(b.state.state_root(), selected);
        audit(&b.state, fence).unwrap();

        let best = winner(&b.state);
        // Even a matching commitment, payment key, and priority cannot
        // pay the original liable account through another registration.
        let mut tied = b.state.clone();
        let miner = row(MINER, claim.as_byte_slice());
        let alias = Contract { payout_at_acceptance: best.payload, ..contract };
        tied.kernel_route.as_mut().unwrap().aux.insert((TABLE, miner), borsh::to_vec(&alias).unwrap());
        assert!(audit(&tied, fence).is_err());
        for altered in [
            PalwRewardWinnerV1 { payload: h(3), ..best },
            PalwRewardWinnerV1 { reporter: bond(3), payload: h(3), ..best },
            PalwRewardWinnerV1 { committed_daa: 4, ..best },
        ] {
            let mut bad = b.state.clone();
            bad.reward_pending.get_mut(&id).unwrap().best = Some(altered);
            assert!(audit(&bad, fence).is_err());
        }
        let mut bad = b.state.clone();
        bad.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, payer(2)));
        assert!(audit(&bad, fence).is_err());
        let mut bad = b.state.clone();
        bad.kernel_route.as_mut().unwrap().aux.insert((TABLE, filing), borsh::to_vec(&(evidence, h(12), 6u64)).unwrap());
        assert!(audit(&bad, fence).is_err());
        let mut bad = b.state.clone();
        bad.reporter_commitments.clear();
        assert!(audit(&bad, fence).is_err());

        let deadline = b.state.reward_pending(&id).unwrap().reveal_until;
        sweep_reward_reveals(&mut b, &point(deadline + 1)).unwrap();
        let receipt = b.state.qf1_bmr1_recovery(id).unwrap();
        assert_eq!((receipt.awarded, receipt.finder_output), (if activation.is_some() { 40 } else { 49 }, Some(h(2))));
        sweep_reporter_commitments(&mut b, &point(deadline + params.window_court() + 10)).unwrap();
        assert!(b.state.reporter_commitments.is_empty());
        audit(&b.state, fence).unwrap();
    }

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
        route.aux.insert(marker.clone(), borsh::to_vec(&(10u64, 12u64)).unwrap());
        assert!(audit(&state, fence).is_err());

        // A syntactically valid marker can still name the wrong side of
        // the fork or the wrong accepting block's DAA.
        let version = (TABLE, [common_tb1::VERSION_V2, id.as_byte_slice()].concat());
        let indices = [1u64; 4];
        for accepted in [9u64, 10, 11] {
            let digest = Hash64::from_bytes(
                Sha3_512::new()
                    .chain_update(b"MISAKA/TB1/common-service-release/v2")
                    .chain_update(borsh::to_vec(&(id, accepted, indices, &duty)).unwrap())
                    .finalize()
                    .into(),
            );
            let route = state.kernel_route.as_mut().unwrap();
            route.aux.insert(version.clone(), borsh::to_vec(&(accepted, indices, digest)).unwrap());
            route.aux.remove(&marker);
            assert_eq!(audit(&state, fence).is_ok(), accepted < 10);
            for priced in [10u64, 11] {
                state.kernel_route.as_mut().unwrap().aux.insert(marker.clone(), borsh::to_vec(&(10u64, priced)).unwrap());
                assert_eq!(audit(&state, fence).is_ok(), priced == accepted);
            }
        }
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
