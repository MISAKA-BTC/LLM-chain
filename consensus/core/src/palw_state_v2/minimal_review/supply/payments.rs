//! The two ordinary postage debits cannot consume a pending Job's
//! Original or review change. They do not release those inputs or
//! create a refundable service balance.
use super::*;
use crate::{
    palw_state_v2::{PalwBondKeyV2, minimal_review_fee::ownership, moe3_award::funding_owner_key},
    tx::TransactionOutpoint,
};

// Only for a new debit against the selected state. A later snapshot
// cannot substitute its current lock owners for the accepting state.
pub(super) fn available(state: &PalwChainStateV2, points: [TransactionOutpoint; 2]) -> io::Result<bool> {
    let route = state.kernel_route.as_ref().ok_or_else(|| invalid("missing startup fee owners"))?;
    if points[0] == points[1] {
        return Ok(false);
    }
    for point in points {
        if !ownership::available_for_probe(state, point)?
            || state.qf1_supplier_input_reserved(point)
            || state.bond(&PalwBondKeyV2(point)).is_some()
            || state.external_payout_reserved(&point)?
            || route.aux.contains_key(&(TABLE, funding_owner_key(point)))
        {
            return Ok(false);
        }
    }
    Ok(true)
}

// At most two payments per deduplicated coordinate of the four trees.
// Remember each outpoint, not the payer or originating transaction:
// distinct outputs and a later ordinary change are legitimate sources.
#[derive(Default)]
struct Debits(Vec<(Hash64, TransactionOutpoint)>);

impl Debits {
    fn include(&mut self, payment: &MaterialPayment, reference: &MaterialPayment) -> io::Result<()> {
        if payment.input == reference.input
            || payment.transaction == reference.transaction
            || [payment, reference]
                .iter()
                .any(|p| p.fee == 0 || self.0.iter().any(|&(tx, input)| tx == p.transaction || input == p.input))
        {
            return Err(invalid("startup coordinates must have distinct paid carrier and reference inputs"));
        }
        self.0.push((payment.transaction, payment.input));
        self.0.push((reference.transaction, reference.input));
        Ok(())
    }
}

// The direct-supply carrier (0x83) accepts exactly one coordinate.
// Ordinary batched material requests do not enter this scan. The writer
// already recorded the two native payments and the clock, but has not
// yet inserted the probe. Check every occupied coordinate even if an
// earlier one is still pending. Keep only one decoded old body at a time.
pub(super) fn probe_ids(
    route: &PalwKernelRouteStateV1,
    claim: Hash64,
    positions: &[PublicOpening],
    incoming: Option<&ProbeRecord>,
    cut: Option<(PalwBlockContextV2, u64)>,
) -> io::Result<Option<Vec<Hash64>>> {
    let mut debits = Debits::default();
    let mut ids = Vec::new();
    let mut at_cut = false;
    let mut inserted = false;
    for position in positions {
        let actor = position.key(claim);
        let prior: Option<ProbeRecord> = read(route, probe_key(claim, actor))?;
        let probe = match (prior.as_ref(), incoming.filter(|p| p.actor == actor)) {
            (None, None) => continue,
            (Some(old), None) => old,
            (None, Some(new)) => {
                inserted = true;
                new
            }
            (Some(_), Some(_)) => return Err(invalid("startup coordinate already paid")),
        };
        if probe.claim != claim || probe.actor != actor {
            return Err(invalid("supply start changed its selected probe"));
        }
        check_probe(route, probe)?;
        debits.include(&probe.payment, &probe.reference)?;
        if let Some((point, ms)) = cut {
            if !super::super::validation::point_at_or_before(probe.accepted, point)
                || probe.clock_ms > ms
                || probe.accepted == point && probe.clock_ms != ms
            {
                return Err(invalid("supply start predates actual publication or changes its accepting clock"));
            }
            at_cut |= probe.accepted == point;
        }
        ids.push(probe.id());
    }
    if incoming.is_some() != inserted || cut.is_some() && !at_cut {
        return Err(invalid("startup has no selected payment on its accepting block"));
    }
    Ok((ids.len() == positions.len()).then_some(ids))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_kernel_route_v1::palw_kernel_route_policy_v1;

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    fn paid(index: u32) -> MaterialPayment {
        MaterialPayment { transaction: h(50 + u64::from(index)), input: TransactionOutpoint::new(h(10), index), payer: h(1), fee: 7 }
    }

    #[test]
    fn startup_postage_preserves_pending_original_and_review_change_on_either_input() {
        let mut state = PalwChainStateV2::genesis();
        let points = [paid(0).input, paid(1).input];
        assert!(available(&state, points).is_err());
        state.kernel_route = Some(PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(h(1), h(2)), None, Default::default()));
        // record_probe runs after both paid rows have been installed.
        for (prefix, payment) in [(b"G14MPAY1", paid(0)), (b"G14RFee1", paid(1))] {
            state.kernel_route.as_mut().unwrap().aux.insert((TABLE, key(prefix, h(40))), borsh::to_vec(&payment).unwrap());
        }
        assert!(available(&state, points).unwrap());
        assert!(!available(&state, [points[0]; 2]).unwrap());
        for point in points {
            let review = [b"MinimalReviewFee/v2/lock/".as_slice(), &borsh::to_vec(&point).unwrap()].concat();
            for k in [crate::palw_state_v2::fast_jobs::fee_key(point), review, funding_owner_key(point)] {
                let entry = (TABLE, k);
                state.kernel_route.as_mut().unwrap().aux.insert(entry.clone(), borsh::to_vec(&h(9)).unwrap());
                assert!(!available(&state, points).unwrap());
                assert!(available(&state, [paid(2).input, paid(3).input]).unwrap());
                state.kernel_route.as_mut().unwrap().aux.remove(&entry);
                assert!(available(&state, points).unwrap());
            }
        }
    }

    #[test]
    fn startup_coordinates_never_reuse_a_prior_debit_even_across_payment_roles() {
        let mut seen = Debits::default();
        seen.include(&paid(0), &paid(1)).unwrap();
        for old in [paid(0), paid(1)] {
            for reused in
                [MaterialPayment { input: old.input, ..paid(2) }, MaterialPayment { transaction: old.transaction, ..paid(2) }]
            {
                assert!(seen.include(&reused, &paid(3)).is_err());
                assert!(seen.include(&paid(3), &reused).is_err());
            }
        }
        let change = TransactionOutpoint::new(paid(0).transaction, 0);
        seen.include(&MaterialPayment { input: change, ..paid(2) }, &paid(3)).unwrap();
    }
}
