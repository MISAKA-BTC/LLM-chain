//! Only the current offer has an executable quote. Later sequences can
//! provide a fee estimate, never a promise of service, Work or payment.
use super::*;
use crate::palw_tb1_holder::successor_exchange::funding::Demand;

const MAX_PROBES: usize = 16;
type Pair = (TransactionOutpoint, TransactionOutpoint);

#[derive(Default)]
struct Pairs {
    visible: BTreeMap<u64, Pair>,
    probes: usize,
    truncated: bool,
}

// Charge retained sequences and misses too. Slot alternatives within a
// single independent sequence never buy more than one distinct anchor.
fn scan(
    sequences: std::ops::Range<u64>,
    slots: u64,
    mut used: impl FnMut(u64) -> io::Result<bool>,
    mut check: impl FnMut(u64, u64) -> io::Result<Option<Pair>>,
) -> io::Result<Pairs> {
    if slots == 0 {
        return Err(bad("empty Job sequence"));
    }
    let mut result = Pairs::default();
    for sequence in sequences {
        for slot in 0..slots {
            if result.probes == MAX_PROBES {
                result.truncated = true;
                return Ok(result);
            }
            result.probes += 1;
            if slot == 0 && used(sequence)? {
                break;
            }
            if let Some(pair) = check(sequence, slot)? {
                result.visible.insert(sequence, pair);
                break;
            }
        }
    }
    Ok(result)
}

fn after_current(caps: &[(u64, u64, u64)]) -> Option<u64> {
    caps.iter()
        .try_fold(u64::MAX, |room, &(limit, used, cost)| Some(room.min(limit.checked_sub(used)?.checked_div(cost)?.checked_sub(1)?)))
}

pub(super) struct Forecast {
    generation: u64,
    expires: u64,
    carrier_fee: u64,
    remaining: u64,
    pairs: Pairs,
}

impl JobSource {
    fn sequence_range(&self, seq: u64) -> io::Result<std::ops::Range<u64>> {
        let t = &self.terms;
        let start = ordinal(t.first_sequence, t.end_sequence_exclusive, t.jobs_per_cycle, seq, 0)?;
        Ok(start..start.checked_add(t.jobs_per_cycle).ok_or_else(|| bad("Job sequence overflow"))?)
    }

    pub(in crate::palw_tb1_holder::successor_exchange::fast_cycle) fn current_follow_on_slot(
        &self,
        params: &Params,
        native: &dyn ConsensusApi,
        tip: Hash64,
        epoch: u64,
        demand: Demand,
    ) -> io::Result<bool> {
        view::current(native, tip, epoch)?;
        let (blue, daa) = native.palw_tb1_candidate_clock(tip)?;
        if daa != demand.daa || native.palw_producer_read_generation_v1() != Some(demand.generation) {
            return Ok(false);
        }
        let Some(template) = &self.minimal else { return Ok(false) };
        let mut ready = false;
        let mut called = false;
        native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
            if called || state.last_point().is_none_or(|p| p.block != tip) {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            called = true;
            if state.state_root() != demand.root
                || !demand.selected.needs_follow_on()
                || !state.moe3_confirmation_context(demand.job.claim, tip)?.is_some_and(|c| c.matches_unissued(demand.job, tip, daa))
            {
                return Ok(());
            }
            let Some(profile) = params.palw_fast_final600_at(daa) else { return Ok(()) };
            if profile.id() != self.terms.profile {
                return Ok(());
            }
            let clock = kaspa_consensus_core::palw_state_v2::fast_jobs::inclusion_clock(params, native, state, &profile)?;
            let Some(seq) = intake_target(params, daa, &profile, clock)? else { return Ok(()) };
            let Some(lease) = template.selected_lease(state, seq)? else { return Ok(()) };
            if lease.closed()
                || lease.profile != profile
                || !params.admits_new_cycle_version(lease.lease.version, daa)
                || !lease.lease.admits_sequence(seq)
                || !lease.lease.independent()
                || self.trials.range(self.sequence_range(seq)?).next().is_some()
                || !state.fast_job_window(&lease, seq, clock, blue, daa)?
                || state.fast_cycle_queue(lease.id(), seq)?.is_some()
                || !state
                    .fast_cycle_profile_occupancy(
                        &profile,
                        seq,
                        usize::try_from(profile.max_jobs_per_cycle).map_err(|_| bad("Job limit"))?,
                    )?
                    .is_empty()
            {
                return Ok(());
            }
            let job = &self.terms.job;
            if !prepared_open(true, job.earliest_open_daa..=job.latest_open_daa, || {
                Ok(state.fast_vss_ready(lease.id(), seq)?.map(|r| r.accepted.daa_score))
            })? {
                return Ok(());
            }
            // Only a priority hint. The ordinary cursor continues to scan
            // later alternatives when this bounded prefix is exhausted.
            let locked = native.palw_locked_bond_outpoints_checked_v3().map_err(io::Error::other)?;
            for n in self.sequence_range(seq)?.take(MAX_PROBES) {
                let index = n as usize;
                if job_fees_ready(
                    native,
                    params,
                    daa,
                    &self.terms.original_fee.payer_key,
                    (self.terms.original_fee_inputs[index], self.terms.original_fee.maximum_fee),
                    Some((template.review_fee_inputs[index], template.review.fee_maximum_sompi)),
                    FeeView::Both,
                    |point| locked.contains(&point),
                )? {
                    ready = true;
                    break;
                }
            }
            Ok(())
        })?;
        view::current(native, tip, epoch)?;
        Ok(ready
            && native.palw_producer_read_generation_v1() == Some(demand.generation)
            && native.palw_tb1_candidate_clock(tip)? == (blue, daa))
    }

    // Outside the shared ledger writer. The subsequent acquire() reopens
    // the native budget and service stock with the full pending inventory.
    pub(super) fn forecast(
        &self,
        params: &Params,
        native: &dyn ConsensusApi,
        trial: &Trial,
        authority: &authority::Authority,
        daa: u64,
        message: &[u8],
        funding: &JobFunding<'_>,
    ) -> io::Result<Forecast> {
        let generation = native.palw_producer_read_generation_v1().ok_or(io::ErrorKind::WouldBlock)?;
        let t = &self.terms;
        let template = self.minimal.as_ref().ok_or_else(|| bad("missing review authority"))?;
        let (actions, signed, bytes) = authority.fresh_job_usage(daa, self.id, trial.ordinal, trial.offer.cycle_sequence, message)?;
        let reward = trial.offer.job.economics.ok_or_else(|| bad("missing Job economics"))?.reserved_reward;
        let (carrier_count, carrier_fee, expiry) = funding.carrier_forecast().ok_or(io::ErrorKind::WouldBlock)?;
        let remaining = after_current(&[
            (t.maximum_total_reward_sompi, self.reserved_reward, reward),
            (t.maximum_total_original_fees_sompi, self.reserved_original_fees, t.original_fee.maximum_fee),
            (template.maximum_total_review_fees_sompi, self.reserved_review_fees, template.review.fee_maximum_sompi),
            (u64::from(authority.terms.maximum_actions), actions, 1),
            (authority.terms.maximum_signed_bytes, signed, bytes),
            (carrier_count, 0, 1),
        ])
        .ok_or(io::ErrorKind::WouldBlock)?;
        let expires = t.expires_daa.min(expiry).min(t.job.deadline_exclusive_daa);
        let begin = trial.offer.cycle_sequence.checked_add(1).ok_or_else(|| bad("Job cycle overflow"))?;
        let pairs = if remaining == 0 || begin >= t.end_sequence_exclusive || daa >= expires {
            Pairs::default()
        } else {
            let locked = native.palw_locked_bond_outpoints_checked_v3().map_err(io::Error::other)?;
            scan(
                begin..t.end_sequence_exclusive,
                t.jobs_per_cycle,
                |seq| Ok(self.trials.range(self.sequence_range(seq)?).next().is_some()),
                |seq, slot| {
                    let index = ordinal(t.first_sequence, t.end_sequence_exclusive, t.jobs_per_cycle, seq, slot)? as usize;
                    let original = t.original_fee_inputs[index];
                    let review = template.review_fee_inputs[index];
                    if !funding.available_fee_pair(original, review) {
                        return Ok(None);
                    }
                    let ready = job_fees_ready(
                        native,
                        params,
                        daa,
                        &t.original_fee.payer_key,
                        (original, t.original_fee.maximum_fee),
                        Some((review, template.review.fee_maximum_sompi)),
                        FeeView::Both,
                        |p| locked.contains(&p),
                    )?;
                    Ok(ready.then_some((original, review)))
                },
            )?
        };
        Ok(Forecast { generation, expires, carrier_fee, remaining, pairs })
    }
}

// Intersect by sequence before imposing the caps. A free fee pair
// belonging to a different cycle cannot fund a prepared round.
fn projected_room(
    unclaimed: &BTreeSet<u64>,
    ready: &[u64],
    additional: usize,
    authority: u64,
    partial: bool,
) -> Option<u64> {
    if partial || additional > ready.len() || ready.windows(2).any(|w| w[0] >= w[1]) {
        return None;
    }
    let matched = ready.iter().filter(|n| unclaimed.contains(*n)).count();
    Some(authority.min(matched.min(additional) as u64))
}

impl Forecast {
    pub(super) fn report(mut self, attempt: &resources::Attempt, demand: Option<Demand>, profile: Hash64) {
        let r = &attempt.inventory.checked;
        if self.generation != attempt.current_generation() {
            kaspa_core::debug!("[palw-tb1-holder] Job {} discarded obsolete fee projection", r.offer);
            return;
        }
        let demand = demand.filter(|d| d.root == r.state_root && d.generation == self.generation && d.daa == r.candidate_daa);
        for prior in attempt.committed_offers() {
            if prior.profile == profile {
                self.pairs.visible.remove(&prior.cycle_sequence);
            }
        }
        let points = self.pairs.visible.values().flat_map(|&(a, b)| [a, b]).collect::<Vec<_>>();
        let unclaimed: BTreeSet<u64> = if points.is_empty() {
            BTreeSet::new()
        } else {
            let flags = match attempt.claimed_inputs(&points) {
                Ok(flags) if flags.len() == points.len() => flags,
                _ => {
                    kaspa_core::warn!(
                        "[palw-tb1-holder] Job {} later funding unknown, recheck shared claims. terminalFundingProven=false",
                        r.offer
                    );
                    return;
                }
            };
            self.pairs.visible.keys().copied().zip(flags.chunks_exact(2))
                .filter_map(|(seq, v)| (!v[0] && !v[1]).then_some(seq)).collect()
        };
        let visible = self.remaining.min(unclaimed.len() as u64);
        let room = attempt.inventory.prepared.as_ref();
        let supported = room.as_ref().ok().and_then(|plan| {
            projected_room(&unclaimed, &plan.sequences, plan.additional, self.remaining, self.pairs.truncated)
        });
        let missing = attempt.inventory.confirmation.zip(supported)
            .map(|((depth, _), count)| u64::from(depth).saturating_sub(count));
        let uncovered = attempt.inventory.confirmation.map(|(depth, _)| u64::from(depth).saturating_sub(visible));
        let prior_uncovered = demand.map(|d| u64::from(d.depth).saturating_sub(visible + 1));
        kaspa_core::info!(
            "[palw-tb1-holder] Job preflight offer={} parent={} root={} sequence={} lease={} reward={} liability={} carrierFee={} \
             reviewBytes={} leaseBytes={} workMaterialCap={} proposed={} expiresExclusive={} afterCurrentAtQuote={} \
             laterVisibleFeePairs={} probes={} partialScan={} newConfirmationDepthAndWorkLe={:?} newDepthWithoutVisibleFees={:?} \
             priorDemand={:?} priorDepthWithoutVisibleFees={:?} sameLeaseRoomAtQuote={:?} preparedWithFees={:?} \
             newDepthBeyondPrepared={:?} terminalFundingProven=false. No future payment or capacity reserved. \
             Recheck each actual quote, roles, carrier, funding, Work and selected history.",
            r.offer,
            r.parent,
            r.state_root,
            r.sequence,
            r.lease,
            r.reward_sompi,
            r.liability_sompi,
            self.carrier_fee,
            r.initial_review_bytes,
            r.initial_lease_bytes,
            r.winner_material_bytes,
            r.proposed.len(),
            self.expires,
            self.remaining,
            visible,
            self.pairs.probes,
            self.pairs.truncated,
            attempt.inventory.confirmation,
            uncovered,
            demand.map(|d| (d.job.claim, d.selected, d.depth, d.work_le)),
            prior_uncovered,
            room,
            supported,
            missing
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prepared_room_is_joined_to_unclaimed_fee_pairs_by_exact_sequence() {
        let free = BTreeSet::from([5, 8, 9]);
        assert_eq!(projected_room(&free, &[6, 7], 2, 3, false), Some(0));
        assert_eq!(projected_room(&free, &[6, 8], 2, 3, false), Some(1));
        assert_eq!(projected_room(&free, &[8, 9], 1, 3, false), Some(1));
        assert_eq!(projected_room(&free, &[8, 9], 2, 0, false), Some(0));
        assert_eq!(projected_room(&free, &[8, 9], 2, 3, true), None);
        assert_eq!(projected_room(&free, &[8, 8], 2, 3, false), None);
    }

    fn pair(n: u64) -> Pair {
        let point = |i| TransactionOutpoint::new(Hash64::from_u64_word(n), i);
        (point(0), point(1))
    }

    #[test]
    fn marginal_authority_deducts_the_quote_and_never_borrows_a_reward() {
        assert_eq!(after_current(&[(100, 60, 50)]), None);
        assert_eq!(after_current(&[(100, 60, 40)]), Some(0));
        assert_eq!(after_current(&[(100, 60, 10), (20, 4, 7), (7, 0, 1)]), Some(1));
        assert_eq!(after_current(&[(1, 2, 1)]), None);
        assert_eq!(after_current(&[(u64::MAX, 0, 0)]), None);
    }

    #[test]
    fn retained_cycle_and_alternate_fee_slots_never_buy_two_anchors() {
        let pairs = scan(
            2..6,
            3,
            |seq| Ok(seq == 3),
            |seq, slot| {
                assert_ne!(seq, 3);
                Ok((slot > 0 && seq != 4).then(|| pair(seq)))
            },
        )
        .unwrap();
        assert_eq!(pairs.visible, BTreeMap::from([(2, pair(2)), (5, pair(5))]));
        assert_eq!(pairs.probes, 8);
        assert!(!pairs.truncated);
    }

    #[test]
    fn finite_horizon_distinguishes_end_from_partial_and_read_failure() {
        let end = scan(6..6, 1, |_| unreachable!(), |_, _| unreachable!()).unwrap();
        assert!(!end.truncated && end.visible.is_empty());
        let miss = scan(0..100, 4, |_| Ok(false), |_, _| Ok(None)).unwrap();
        assert!(miss.truncated && miss.visible.is_empty());
        assert_eq!(miss.probes, MAX_PROBES);
        let exact = scan(0..MAX_PROBES as u64, 1, |_| Ok(true), |_, _| unreachable!()).unwrap();
        assert!(!exact.truncated);
        assert!(scan(0..2, 1, |_| Ok(false), |_, _| Err(io::ErrorKind::WouldBlock.into())).is_err());
    }
}
