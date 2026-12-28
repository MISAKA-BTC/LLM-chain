//! Selected service allocations across both custody contracts. Immediate
//! issuance pays only the source-period BFT seats as earned service. The
//! separate fee reimbursement cannot authorize reinvestment as income.
use super::*;
use crate::{
    palw_autonomous_income::{PAGE_ROWS, ServiceIncomeEventV1},
    palw_kernel_route_v1::PalwKernelRouteStateV1,
    palw_state_v2::bmr1::qf1::{award_service_key, public_service_plan},
    palw_tb1::mad2_admission::service::{PERIOD_DAA, Plan},
};
use std::io;

fn bad(why: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

pub(super) fn issued_prefix() -> Vec<u8> {
    [minimal_review::PREFIX, &[1]].concat()
}

fn seat_amount(plan: &Plan, total: u64, recipient: Hash64) -> io::Result<u64> {
    let mut paid = 0u64;
    let mut owned = 0u64;
    for (who, amount) in plan.payments(total) {
        paid = paid.checked_add(amount).ok_or_else(|| bad("service plan overflow"))?;
        if who == recipient {
            owned = owned.checked_add(amount).ok_or_else(|| bad("recipient income overflow"))?;
        }
    }
    if paid != total {
        return Err(bad("seat payments do not cover the original BFT leg"));
    }
    Ok(owned)
}

pub(super) fn original_plan(
    state: &PalwChainStateV2,
    route: &PalwKernelRouteStateV1,
    claim: Hash64,
    funding: &IssuedFunding,
    receipt: &AwardReceipt,
) -> io::Result<Option<Plan>> {
    selected_plan(state, route, claim, funding, receipt.bft_authority, receipt.bft_paid)
}

pub(super) fn selected_plan(
    state: &PalwChainStateV2,
    route: &PalwKernelRouteStateV1,
    claim: Hash64,
    funding: &IssuedFunding,
    owner: Hash64,
    planned: bool,
) -> io::Result<Option<Plan>> {
    let plan = if let Some(raw) = route.aux.get(&(TABLE, award_service_key(claim.as_byte_slice()))) {
        let (policy, period): (Hash64, u64) = borsh::from_slice(raw)?;
        public_service_plan(route, policy, period)?
    } else {
        state.read_service_plan(funding.source_daa / PERIOD_DAA).map_err(io::Error::other)?
    };
    if plan.is_some() != planned || plan.as_ref().is_some_and(|(authority, _)| *authority != owner) {
        return Err(bad("service differs from the original authority or plan"));
    }
    Ok(plan.map(|(_, p)| p))
}

impl PalwChainStateV2 {
    /// A selected allocation is an input to the subsequent queue, coinbase,
    /// acceptance and whole-output checks. It is never spending authority.
    pub fn moe3_service_income_event(&self, claim: Hash64, recipient: Hash64) -> io::Result<Option<ServiceIncomeEventV1>> {
        let Some(route) = &self.kernel_route else { return Ok(None) };
        let key = [issued_prefix().as_slice(), claim.as_byte_slice()].concat();
        if !route.aux.contains_key(&(TABLE, key)) {
            return self.moe3_deferred_service_event(claim, recipient);
        }
        let receipt = self.moe3_award_receipt(claim).ok_or_else(|| bad("missing immediate award"))?;
        let funding = self.moe3_issued_funding(claim).ok_or_else(|| bad("missing immediate award funding"))?;
        let (_, daa, issued) = immediate_custody::ImmediateCustody::open(self, claim, &receipt).map_err(bad)?;
        let Some(plan) = original_plan(self, route, claim, &funding, &receipt)? else { return Ok(None) };
        let sompi = seat_amount(&plan, receipt.bft, recipient)?;
        if sompi == 0 {
            return Ok(None);
        }
        minimal_review::check_retained_confirmation(self, route, claim, receipt.source).map_err(bad)?;
        let source = self.gc2_original_source(claim)?.ok_or_else(|| bad("missing immediate service Original"))?;
        if source.subject.work_key != receipt.work
            || source.reservation != receipt.reservation
            || issued.quote.reimbursement_sompi.checked_add(receipt.bft).is_none_or(|sum| sum > issued.quote.issued_sompi)
        {
            return Err(bad("immediate income differs from its consumed work or actual issuance"));
        }
        Ok(Some(ServiceIncomeEventV1 {
            claim,
            work: receipt.work,
            protocol_profile: source.work.protocol_profile,
            award: receipt.block,
            original_funding: funding.outpoint,
            allocated_at: receipt.block,
            allocated_daa: daa,
            recipient,
            sompi,
        }))
    }

    /// One exclusive Claim cursor across immutable L rows and awarded
    /// Minimal slots. Include unpaid claims in the page budget so a long
    /// history of pending awards cannot create an unbounded search.
    pub fn moe3_service_income_page(
        &self,
        recipient: Hash64,
        after: Option<Hash64>,
        limit: usize,
    ) -> io::Result<(Vec<ServiceIncomeEventV1>, Option<Hash64>)> {
        if limit == 0 || limit > PAGE_ROWS {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid service history page size"));
        }
        let Some(route) = &self.kernel_route else { return Ok((Vec::new(), None)) };
        let (claims, next) = claim_page(route, after, limit)?;
        let mut events = Vec::new();
        for claim in claims {
            if let Some(event) = self.moe3_service_income_event(claim, recipient)? {
                events.push(event);
            }
        }
        Ok((events, next))
    }
}

fn claim_page(route: &PalwKernelRouteStateV1, after: Option<Hash64>, limit: usize) -> io::Result<(Vec<Hash64>, Option<Hash64>)> {
    fn keys(route: &PalwKernelRouteStateV1, prefix: Vec<u8>, after: Option<Hash64>) -> impl Iterator<Item = io::Result<Hash64>> + '_ {
        let mut start = prefix.clone();
        if let Some(id) = after {
            start.extend_from_slice(id.as_byte_slice());
        }
        let offset = prefix.len();
        route
            .aux
            .range((TABLE, start.clone())..)
            .take_while(move |((table, k), _)| *table == TABLE && k.starts_with(&prefix))
            .filter(move |((_, k), _)| after.is_none() || *k != start)
            .map(move |((_, k), _)| Ok(Hash64::from_bytes(k[offset..].try_into().map_err(|_| bad("malformed income owner key"))?)))
    }
    let mut locked = keys(route, row(b'L', &[]), after);
    let mut issued = keys(route, issued_prefix(), after);
    let mut a = locked.next().transpose()?;
    let mut b = issued.next().transpose()?;
    let mut claims = Vec::with_capacity(limit);
    while a.is_some() || b.is_some() {
        if a == b {
            return Err(bad("Claim has both deferred and immediate custody"));
        }
        if claims.len() == limit {
            let last = claims.last().copied();
            return Ok((claims, last));
        }
        match (a, b) {
            (Some(x), None) | (Some(x), Some(_)) if b.is_none_or(|y| x.as_byte_slice() < y.as_byte_slice()) => {
                claims.push(x);
                a = locked.next().transpose()?;
            }
            (_, Some(y)) => {
                claims.push(y);
                b = issued.next().transpose()?;
            }
            _ => return Err(bad("invalid income cursor order")),
        }
    }
    Ok((claims, None))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;
    fn h(n: u8) -> Hash64 {
        Hash64::from_bytes([n; 64])
    }

    #[test]
    fn income_pages_merge_both_contracts_with_one_exclusive_cursor() {
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(8), h(9)), None, Default::default());
        let issued = |n| [issued_prefix().as_slice(), h(n).as_byte_slice()].concat();
        for k in [
            row(b'L', h(1).as_byte_slice()),
            issued(2),
            issued(4),
            row(b'L', h(3).as_byte_slice()),
            [minimal_review::PREFIX, &[0], h(5).as_byte_slice()].concat(),
        ] {
            route.aux.insert((TABLE, k), vec![]);
        }
        assert_eq!(claim_page(&route, None, 2).unwrap(), (vec![h(1), h(2)], Some(h(2))));
        assert_eq!(claim_page(&route, Some(h(2)), 2).unwrap(), (vec![h(3), h(4)], None));
        assert_eq!(claim_page(&route, Some(h(4)), 1).unwrap(), (vec![], None));
        route.aux.insert((TABLE, issued(3)), vec![]);
        assert!(claim_page(&route, None, 4).is_err());
    }

    #[test]
    fn issued_income_uses_the_original_seat_order_and_no_fee_reimbursement() {
        let plan = Plan { parent: h(1), period: 7, payees: vec![h(2), h(3), h(2)] };
        assert_eq!(seat_amount(&plan, 5, h(2)).unwrap(), 3);
        assert_eq!(seat_amount(&plan, 5, h(3)).unwrap(), 2);
        assert_eq!(seat_amount(&plan, 5, h(4)).unwrap(), 0);
        assert_eq!(seat_amount(&plan, 1, h(3)).unwrap(), 0);
        let duplicate = Plan { payees: vec![h(2), h(2)], ..plan };
        assert_eq!(seat_amount(&duplicate, u64::MAX, h(2)).unwrap(), u64::MAX);
    }
}
