//! Original contract markers and cross-table checks on authenticated state import.
use super::*;
use crate::palw_kernel_route_v1::PalwKernelRouteStateV1;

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
    for entry in records(route, b"BMR1/court-collection/".to_vec()) {
        let (id, raw) = entry?;
        let c: crate::palw_bmr1::CourtCollection = borsh::from_slice(raw).map_err(|_| INVALID)?;
        let split = split_for(route, PRODUCER40, c.claim).map_err(|_| INVALID)?;
        let amount = c.offence.collected;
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
        let ordinary = panel && role(PANEL).is_some_and(|c| offence_id(r.claim, PANEL, c) == id);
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
        let fence = Some(Finder40Fence {
            network_domain: hash(1),
            responsibility_profile: hash(2),
            activation_daa: 10,
        });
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
}
