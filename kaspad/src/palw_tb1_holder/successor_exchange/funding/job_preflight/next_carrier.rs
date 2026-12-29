//! Read-only lower bound on independent carrier inputs at today's price.
//! Never create a new income discovery, action binding or change journal.
use super::*;

const MAX_ROOTS: usize = 16;
const MAX_TRIALS: usize = 16;

// The ordinary selector already walked the declared roots in order to
// choose the current carrier. Charging that prefix again can hide every
// later input once the first MAX_ROOTS have been spent. Only walk the
// immutable in-memory list here, never reopen an earlier coin or lock.
// Service income and confirmed change have no direct-root cursor.
struct RootWindow {
    remaining: std::vec::IntoIter<TransactionOutpoint>,
    truncated: bool,
}

fn future_roots(
    mut roots: impl Iterator<Item = TransactionOutpoint>,
    current: TransactionOutpoint,
    class: SourceClass,
) -> RootWindow {
    // One spare in-memory identifier distinguishes an unexamined suffix
    // from the exact end of the list. It is never priced or read on-chain.
    let mut head = Vec::with_capacity(MAX_ROOTS + 1);
    while let Some(point) = roots.next() {
        if class == SourceClass::SpendableNative && point == current {
            head.clear();
            head.extend(roots.take(MAX_ROOTS + 1));
            break;
        }
        if head.len() <= MAX_ROOTS {
            head.push(point);
        }
        if class == SourceClass::EarnedServiceIncome && head.len() > MAX_ROOTS {
            break;
        }
    }
    let truncated = head.len() > MAX_ROOTS;
    head.truncate(MAX_ROOTS);
    RootWindow { remaining: head.into_iter(), truncated }
}

// A missing funding source ends this particular projection. A failed
// read invalidates even the earlier rows, as does a changed publication.
fn carrier_prefix(
    trials: &[(u64, Hash64)],
    mut probe: impl FnMut(Hash64, &[Reservation]) -> io::Result<Option<Reservation>>,
) -> io::Result<Vec<(u64, TransactionOutpoint, u64)>> {
    if trials.len() > MAX_TRIALS
        || trials.windows(2).any(|pair| pair[0].0 >= pair[1].0)
        || trials.iter().enumerate().any(|(i, t)| trials[..i].iter().any(|prev| prev.1 == t.1))
    {
        return Err(invalid("invalid Job carrier projection order or trial count"));
    }
    let mut costs = Vec::with_capacity(trials.len());
    let mut prefix = Vec::with_capacity(trials.len());
    for &(sequence, trial) in trials {
        let Some(cost) = probe(trial, &costs)? else { break };
        let [point] = cost.sources.as_slice() else { return Err(invalid("projected Job carrier needs one input")) };
        prefix.push((sequence, *point, cost.fee_sompi));
        costs.push(cost);
    }
    Ok(prefix)
}

impl JobFunding<'_> {
    // The flag records a known suffix beyond the bounded window. A false
    // flag cannot prove exhaustion (a trial may itself lack authority).
    pub(in crate::palw_tb1_holder::successor_exchange) fn direct_follow_on_inputs(
        &self,
        native: &dyn ConsensusApi,
        offer: &JobOfferV1,
        worker: Hash64,
        next_trials: &[(u64, Hash64)],
        unavailable: impl Fn(TransactionOutpoint) -> bool,
    ) -> io::Result<(Vec<(u64, TransactionOutpoint, u64)>, bool)> {
        if next_trials.first().is_some_and(|(sequence, _)| *sequence <= offer.cycle_sequence) {
            return Err(invalid("Job carrier projection must follow the current sequence"));
        }
        let quote = self.selected.as_ref().ok_or(io::ErrorKind::WouldBlock)?;
        quote.check_publication(native)?;
        let policy = self.fees.policy.as_ref().ok_or(io::ErrorKind::WouldBlock)?;
        let params = &self.config.params;
        let daa = native.get_virtual_daa_score();
        if daa != quote.cost.admitted_daa {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let packet = offer.payload([&[0; MLDSA87_SIGNATURE_LEN]; 3])?;
        let (parent, epoch, _) = quote.view;
        // All actions see the same immutable ordered list, but authorization
        // is action-specific. Recheck it even when the window is cached.
        let mut window = None;
        let prefix = carrier_prefix(next_trials, |trial, prior| {
            let action = action_id(params.genesis.hash, worker, &format!("job-{trial}"))?;
            if action == quote.action || prior.iter().any(|row| row.action == action) {
                return Ok(None);
            }
            let roots = match policy.direct_job_roots(action) {
                Ok(roots) => roots,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(None),
                Err(e) => return Err(e),
            };
            let candidates = window.get_or_insert_with(|| future_roots(roots, quote.point, quote.class));
            for point in candidates.remaining.by_ref() {
                if point == quote.point || unavailable(point) || (self.spent)(point)
                    || policy.dedicated_key_input(point) || !policy.job_inputs_unreserved([point])
                    || policy.input_busy(action, point)
                    || crate::palw_tb1_holder::fee_scope::key_in_use(params.genesis.hash, point)
                    || native.palw_bond_payout_payload_v2(kaspa_consensus_core::palw_state_v2::PalwBondKeyV2(point)).is_some()
                {
                    continue;
                }
                let Some(entry) = selected_coin(native, point)? else { continue };
                if entry.is_coinbase && !kaspa_consensus_core::dns_finality::coinbase_spend_settled(
                    entry.block_daa_score, daa, params.coinbase_spend_maturity(), None,
                ) {
                    continue;
                }
                let Ok((prepared, price)) = kaspa_pq_validator_core::palw_carrier::prepare_holder_carrier_with_quote(
                    self.config, &self.fees.payer.verification_key, point, &entry, packet.clone(), self.fees.cap,
                ) else { continue };
                if [price.compute_mass, price.transient_mass, price.storage_mass].iter().any(|n| *n > params.max_block_mass) {
                    continue;
                }
                let cost = reservation(action, &[], &[(point, entry)], SourceClass::SpendableNative, &prepared, parent, epoch, daa)?;
                if policy.direct_job_prefix_fits(&quote.cost, prior, &cost) {
                    return Ok(Some(cost));
                }
            }
            Ok(None)
        })?;
        if native.get_virtual_daa_score() != daa {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        quote.check_publication(native)?;
        Ok((prefix, window.is_some_and(|w| w.truncated)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_root_advances_one_bounded_window_across_projected_jobs() {
        let point = |n| TransactionOutpoint::new(Hash64::from_u64_word(n as u64), 0);
        let roots = || (0..MAX_ROOTS * 3).map(point);
        for index in [0, MAX_ROOTS - 1, MAX_ROOTS, MAX_ROOTS + 3] {
            let candidates = future_roots(roots(), point(index), SourceClass::SpendableNative);
            assert!(candidates.truncated);
            let mut window = candidates.remaining;
            assert_eq!(window.len(), MAX_ROOTS);
            // A miss and a successful quote both consume an input probe.
            assert_eq!(window.nth(1), Some(point(index + 2)));
            assert_eq!(window.next(), Some(point(index + 3)));
            assert_eq!(window.len(), MAX_ROOTS - 3);
            assert_eq!(window.last(), Some(point(index + MAX_ROOTS)));
        }
        for count in [0, 1, MAX_ROOTS, MAX_ROOTS + 1] {
            let index = 3 * MAX_ROOTS - count - 1;
            let candidates = future_roots(roots(), point(index), SourceClass::SpendableNative);
            assert_eq!(candidates.truncated, count > MAX_ROOTS);
            assert_eq!(candidates.remaining.len(), count.min(MAX_ROOTS));
        }
    }

    #[test]
    fn earned_or_change_quote_never_shifts_the_direct_root_window() {
        let roots = || (1..=40).map(|n| TransactionOutpoint::new(Hash64::from_u64_word(n), 0));
        let expected = roots().take(MAX_ROOTS).collect::<Vec<_>>();
        let change = TransactionOutpoint::new(expected[2].transaction_id, 1);
        for (point, class) in [(change, SourceClass::SpendableNative), (expected[2], SourceClass::EarnedServiceIncome)] {
            assert_eq!(future_roots(roots(), point, class).remaining.collect::<Vec<_>>(), expected);
        }
        assert_eq!(future_roots(roots().take(2), change, SourceClass::SpendableNative).remaining.collect::<Vec<_>>(), expected[..2]);
        assert!(future_roots(std::iter::empty(), change, SourceClass::SpendableNative).remaining.next().is_none());
    }

    #[test]
    fn projected_carriers_stop_at_first_gap_and_discard_a_failed_read() {
        let trials = [4, 6, 9].map(|n| (n, Hash64::from_u64_word(n)));
        let point = TransactionOutpoint::new(trials[0].1, 0);
        let quote = Reservation {
            action: trials[0].1, binding: Hash64::default(), sources: vec![point], source_class: SourceClass::SpendableNative,
            fee_sompi: 1, input_sompi: 10, signed_bytes: 100, selected_tip: Hash64::from_u64_word(8), import_epoch: 1, admitted_daa: 10,
        };
        let mut calls = 0;
        let prefix = carrier_prefix(&trials, |_, prior| {
            calls += 1;
            assert_eq!(prior.len(), calls - 1);
            Ok(prior.is_empty().then(|| quote.clone()))
        }).unwrap();
        assert_eq!(calls, 2);
        assert_eq!(prefix, vec![(4, point, quote.fee_sompi)]);
        assert!(carrier_prefix(&trials, |_, prior| {
            if !prior.is_empty() { return Err(io::ErrorKind::WouldBlock.into()); }
            Ok(Some(quote.clone()))
        }).is_err());
    }

    #[test]
    fn projected_carriers_require_bounded_ordered_unique_trials_before_probing() {
        let trials: Vec<_> = (0..=MAX_TRIALS as u64).map(|n| (n, Hash64::from_u64_word(n + 1))).collect();
        assert!(carrier_prefix(&trials[..MAX_TRIALS], |_, _| Ok(None)).unwrap().is_empty());
        assert!(carrier_prefix(&trials, |_, _| unreachable!()).is_err());
        assert!(carrier_prefix(&[trials[2], trials[1]], |_, _| unreachable!()).is_err());
        assert!(carrier_prefix(&[trials[1], (1, trials[2].1)], |_, _| unreachable!()).is_err());
        assert!(carrier_prefix(&[trials[1], (2, trials[1].1)], |_, _| unreachable!()).is_err());
    }
}
