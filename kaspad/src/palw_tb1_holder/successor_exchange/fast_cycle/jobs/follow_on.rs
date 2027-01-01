//! Only the current offer has an executable quote. Later sequences can
//! provide a fee estimate, never a promise of service, Work or payment.
mod coverage;
mod requirements;
use super::*;
use crate::palw_tb1_holder::successor_exchange::funding::Demand;

const MAX_PROBES: usize = 16;
type Pair = (TransactionOutpoint, TransactionOutpoint);

#[derive(Default)]
struct Pairs {
    visible: BTreeMap<u64, Pair>,
    probes: usize,
    first_unchecked: Option<u64>,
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
                result.first_unchecked = Some(sequence);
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
    daa: u64,
    expires: u64,
    carrier_fee: u64,
    later_fees: BTreeMap<u64, u64>,
    review_inputs: BTreeMap<u64, u64>,
    review: kaspa_consensus_core::palw_minimal_review_v1::job::ReviewPaymentEnvelope,
    remaining: u64,
    end: u64,
    pairs: Pairs,
    slots: Vec<(u64, u64)>,
    delivery: Option<DeliveryProjection>,
    truncated_roots: Option<bool>,
    direct: Option<Vec<(u64, TransactionOutpoint)>>,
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
            if !self.order_permits(state, &lease, seq, None)? {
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
        protected: &[TransactionOutpoint],
    ) -> io::Result<Forecast> {
        let generation = native.palw_producer_read_generation_v1().ok_or(io::ErrorKind::WouldBlock)?;
        let t = &self.terms;
        let template = self.minimal.as_ref().ok_or_else(|| bad("missing review authority"))?;
        let (actions, signed, bytes) = authority.fresh_job_usage(daa, self.id, trial.ordinal, trial.offer.cycle_sequence, message)?;
        let reward = trial.offer.job.economics.ok_or_else(|| bad("missing Job economics"))?.reserved_reward;
        let (carrier_count, carrier_fee, expiry) = funding.carrier_forecast().ok_or(io::ErrorKind::WouldBlock)?;
        // The current cost establishes no future spending capacity.
        // Only the priced sequence of independent roots is evidence.
        if carrier_count == 0 {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let remaining = after_current(&[
            (t.maximum_total_reward_sompi, self.reserved_reward, reward),
            (t.maximum_total_original_fees_sompi, self.reserved_original_fees, t.original_fee.maximum_fee),
            (template.maximum_total_review_fees_sompi, self.reserved_review_fees, template.review.fee_maximum_sompi),
            (u64::from(authority.terms.maximum_actions), actions, 1),
            (authority.terms.maximum_signed_bytes, signed, bytes),
        ])
        .ok_or(io::ErrorKind::WouldBlock)?;
        let expires = t.expires_daa.min(authority.terms.expires_daa).min(expiry)
            .min(t.job.deadline_exclusive_daa).min(template.review.original_deadline_daa);
        let end = t.end_sequence_exclusive.min(authority.terms.end_sequence_exclusive);
        let begin = trial.offer.cycle_sequence.checked_add(1).ok_or_else(|| bad("Job cycle overflow"))?;
        let mut trials = Vec::new();
        let mut slots = Vec::new();
        let mut direct = Some(Vec::new());
        let mut truncated_roots = None;
        let mut later_fees = BTreeMap::new();
        let policy = self.profile.review.as_ref().ok_or_else(|| bad("missing signed review policy"))?;
        let terms = trial.offer.review.as_ref().ok_or_else(|| bad("missing review terms"))?;
        let review = terms.payment_envelope(policy)?;
        let payer = kaspa_hashes::blake2b_512_address_payload(&trial.offer.original_fee.payer_key);
        // Optional observations only. A missing or changed selected coin
        // cannot be filled in with the signed floor or a future reward.
        let mut review_inputs = BTreeMap::new();
        let mut observe = |seq, point| {
            if let Ok(Some(entry)) = native.get_checked_selected_utxo_entry_v1(point) {
                if entry.amount > terms.fee_maximum_sompi
                    && kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_payload(&entry.script_public_key) == Some(payer)
                    && native.get_checked_virtual_utxo_entry_v1(point).is_ok_and(|value| value.as_ref() == Some(&entry))
                {
                    review_inputs.insert(seq, entry.amount);
                }
            }
        };
        observe(trial.offer.cycle_sequence, terms.fee_input);
        let pairs = if remaining == 0 || begin >= end || daa >= expires {
            Pairs::default()
        } else {
            let locked = native.palw_locked_bond_outpoints_checked_v3().map_err(io::Error::other)?;
            let pairs = scan(
                begin..end,
                t.jobs_per_cycle,
                |seq| Ok(self.trials.range(self.sequence_range(seq)?).next().is_some()),
                |seq, slot| {
                    let index = ordinal(t.first_sequence, t.end_sequence_exclusive, t.jobs_per_cycle, seq, slot)? as usize;
                    let original = t.original_fee_inputs[index];
                    let review = template.review_fee_inputs[index];
                    if authority.has_job_action(self.id, index as u64)? || !funding.available_fee_pair(original, review) {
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
                    if ready && (trials.len() as u64) < remaining {
                        observe(seq, review);
                        slots.push((seq, index as u64));
                        trials.push((seq, trial_action(self.id, index as u64)?));
                    }
                    Ok(ready.then_some((original, review)))
                },
            )?;
            // Future authorities have a longer horizon than the Ready
            // window. Price only a bounded prefix of the actual fee slots.
            if !trials.is_empty() {
                direct = funding.direct_follow_on_inputs(native, &trial.offer, authority.id(), &trials, |p| {
                    locked.contains(&p) || protected.contains(&p) || self.protects_source(p)
                }).map(|(rows, truncated)| {
                    truncated_roots = Some(truncated);
                    rows.into_iter().map(|(sequence, point, cost)| {
                        later_fees.insert(sequence, cost);
                        (sequence, point)
                    }).collect()
                }).map_err(|e| {
                    kaspa_core::debug!("[palw-tb1-holder] direct carrier visibility unknown: {e}");
                }).ok();
            }
            pairs
        };
        Ok(Forecast { generation, daa, expires, carrier_fee, later_fees, review_inputs, review, remaining, end, pairs, slots, delivery: None, truncated_roots, direct })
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

fn covers_prepared(first_unchecked: Option<u64>, ready: &[u64]) -> bool {
    first_unchecked.is_none_or(|cut| ready.iter().all(|n| *n < cut))
}

// One read under the current Job ledger guard, including its provisional
// inputs. Keep the fee-only estimate separate from the cumulative carrier
// prefix. A lost earlier row must not shift a later quote to its position.
struct FundingView {
    fees: BTreeSet<u64>,
    direct: Option<Vec<u64>>,
}

fn funding_view(
    pairs: &BTreeMap<u64, Pair>,
    carriers: Option<&[(u64, TransactionOutpoint)]>,
    claimed: impl FnOnce(&[TransactionOutpoint]) -> io::Result<Vec<bool>>,
) -> io::Result<FundingView> {
    let rows = carriers.unwrap_or_default();
    if pairs.len() > MAX_PROBES || rows.len() > MAX_PROBES || rows.windows(2).any(|w| w[0].0 >= w[1].0) {
        return Err(bad("invalid funding forecast order or size"));
    }
    let mut points: Vec<_> = pairs.values().flat_map(|&(a, b)| [a, b]).collect();
    let split = points.len();
    points.extend(rows.iter().map(|&(_, point)| point));
    // 16 x (2 fees + 1 carrier) fits the shared ledger's 64-input read.
    let mut seen = std::collections::HashSet::new();
    if points.iter().any(|&point| !seen.insert(point)) {
        return Err(bad("reused Job forecast input"));
    }
    let flags = if points.is_empty() { Vec::new() } else { claimed(&points)? };
    if flags.len() != points.len() {
        return Err(bad("incomplete Job input inventory"));
    }
    let fees: BTreeSet<_> = pairs.keys().copied().zip(flags[..split].chunks_exact(2))
        .filter_map(|(seq, pair)| (!pair[0] && !pair[1]).then_some(seq)).collect();
    let direct = carriers.map(|rows| {
        let mut prefix = Vec::new();
        for (&(seq, _), &held) in rows.iter().zip(&flags[split..]) {
            if held || !fees.contains(&seq) {
                break;
            }
            prefix.push(seq);
        }
        prefix
    });
    Ok(FundingView { fees, direct })
}

fn prepared_direct(direct: Option<&[u64]>, ready: &[u64], room: Option<u64>) -> Option<Vec<u64>> {
    let limit = usize::try_from(room?).ok()?;
    Some(direct?.iter().copied().filter(|seq| ready.contains(seq)).take(limit).collect())
}

struct DeliveryProjection {
    booking: Vec<u8>,
    // Native review turns are checked by exact template ordinal. Do not
    // substitute another slot of a cycle in the Unix-time inventory.
    ordinals: BTreeMap<u64, u64>,
}

impl DeliveryProjection {
    fn metered(&self, root: &Path, trial: &Trial, direct: &[u64]) -> io::Result<Option<BTreeSet<u64>>> {
        let later: Vec<_> = direct.iter().filter_map(|s| self.ordinals.get(s).copied()).collect();
        if later.is_empty() {
            // No applicable transfer evidence. Avoid re-opening the meter
            // under the shared ledger lock just to repeat the current quote.
            return Ok(None);
        }
        let Some(fresh) = misaka_palw_remote::delivery::DeliveryRun::resident_trial_delivery_room(
            root, &self.booking, trial, &later,
        )? else { return Ok(None) };
        Ok(Some(direct.iter().copied().filter(|s| self.ordinals.get(s).is_some_and(|n| fresh.contains(n))).collect()))
    }
}

// Separate scenarios, never additive. A future service plan is not a Ready
// certificate, a spendable reward or an additional confirmed anchor.
fn with_delivery(sequences: Option<&[u64]>, available: Option<&BTreeSet<u64>>) -> Option<Vec<u64>> {
    let available = available?;
    Some(sequences?.iter().copied().filter(|s| available.contains(s)).collect())
}

impl Forecast {
    pub(super) fn check_delivery(&mut self, booking: Vec<u8>, mut check: impl FnMut(u64, u64) -> bool) {
        let ordinals = self.slots.iter().copied().filter(|&(seq, ordinal)| check(seq, ordinal)).collect();
        self.delivery = Some(DeliveryProjection { booking, ordinals });
    }

    pub(super) fn report(
        mut self, root: &Path, native: &dyn ConsensusApi, trial: &Trial, attempt: &resources::Attempt, demand: Option<Demand>,
    ) {
        let profile = trial.offer.profile;
        let r = &attempt.inventory.checked;
        if self.generation != attempt.current_generation() || self.daa != r.candidate_daa || trial.offer.id() != r.offer {
            kaspa_core::debug!("[palw-tb1-holder] Job {} discarded obsolete fee projection", r.offer);
            return;
        }
        let demand = demand.filter(|d| d.root == r.state_root && d.generation == self.generation && d.daa == r.candidate_daa);
        for prior in attempt.committed_offers() {
            if prior.profile == profile {
                self.pairs.visible.remove(&prior.cycle_sequence);
            }
        }
        let FundingView { fees: unclaimed, direct } = match funding_view(
            &self.pairs.visible, self.direct.as_deref(), |points| attempt.claimed_inputs(points),
        ) {
            Ok(view) => view,
            Err(e) => {
                kaspa_core::warn!(
                    "[palw-tb1-holder] Job {} later funding unknown, recheck shared claims: {e}. terminalFundingProven=false",
                    r.offer
                );
                return;
            }
        };
        // Fees alone are a separate observation. Do not assign the
        // current carrier's amount to an unpriced future source.
        let limit = direct.as_ref().map(|rows| self.remaining.min(rows.len() as u64));
        let visible = self.remaining.min(unclaimed.len() as u64);
        // A partial historical read cannot establish a usable cumulative
        // prefix. Keep fee-only visibility separate from that estimate.
        let room = attempt.inventory.retained.as_ref().and(attempt.inventory.prepared.as_ref());
        let supported = room.as_ref().ok().and_then(|plan| {
            projected_room(&unclaimed, &plan.sequences, plan.additional, self.remaining, !covers_prepared(self.pairs.first_unchecked, &plan.sequences))
        });
        let prepared = room.as_ref().ok().and_then(|plan| {
            prepared_direct(direct.as_deref(), &plan.sequences, supported)
        });
        let first = prepared.as_ref().and_then(|v| v.first().copied());
        let planned = prepared.as_ref().zip(self.delivery.as_ref()).map(|(seqs, booked)| {
            seqs.iter().copied().filter(|seq| booked.ordinals.contains_key(seq)).collect::<Vec<_>>()
        });
        let preparing = room.as_ref().ok().and_then(|plan| {
            let partial = !covers_prepared(self.pairs.first_unchecked, &plan.preparing);
            let capacity = projected_room(&unclaimed, &plan.preparing, plan.projected_additional, self.remaining, partial);
            prepared_direct(direct.as_deref(), &plan.preparing, capacity)
        });
        // A distant fee-only slot cannot consume headroom in the current
        // lease estimate. Intersect before advancing any Unix-time windows.
        // Even when the whole fee horizon is unknown, preserve metering
        // for the checked prefix before the scan cut.
        let relevant = direct.as_ref().zip(room.as_ref().ok()).map(|(rows, plan)| {
            rows.iter().copied().filter(|seq| {
                prepared.as_ref().is_some_and(|v| v.contains(seq))
                    || preparing.as_ref().is_some_and(|v| v.contains(seq))
                    || (prepared.is_none() && plan.sequences.iter().take(plan.additional).any(|s| s == seq))
            }).collect::<Vec<_>>()
        });
        let metered = self.delivery.as_ref().zip(relevant.as_deref()).and_then(|(plan, seqs)| {
            match plan.metered(root, trial, seqs) {
                Ok(available) => available,
                Err(e) => {
                    kaspa_core::debug!("[palw-tb1-holder] Job {} later transfer capacity unknown: {e}", r.offer);
                    None
                }
            }
        });
        let fresh = with_delivery(prepared.as_deref(), metered.as_ref());
        let provisional = with_delivery(preparing.as_deref(), metered.as_ref());
        let coverage = self.coverage(
            (r.sequence, trial.ordinal), r.candidate_daa, &unclaimed, direct.as_deref(), room.as_ref().ok().copied(), metered.as_ref(),
        );
        let requirements = self.requirements(r.sequence, &coverage.sequences, trial.offer.original_fee.maximum_fee);
        let prior_gap = demand.map(|d| requirements::uncovered(d.depth, d.work_le, coverage.sequences.len()));
        let local_gaps = attempt.payments.as_ref().ok().and_then(|v| v.as_ref()).zip(requirements.as_ref())
            .and_then(|(room, series)| {
                let terms = trial.offer.review.as_ref()?;
                let payer = kaspa_hashes::blake2b_512_address_payload(&trial.offer.original_fee.payer_key);
                room.review_gaps(
                    series.actions, series.service_sompi, series.transport_cap_sompi, series.input_bound_sompi, terms.fee_input, payer,
                ).ok()
            });
        let depth_gap = attempt.inventory.confirmation.map(|(depth, _)| u64::from(depth).saturating_sub(coverage.sequences.len() as u64));
        let fresh_gap = attempt.inventory.confirmation.zip(fresh.as_ref())
            .map(|((depth, _), seqs)| u64::from(depth).saturating_sub(seqs.len() as u64));
        if attempt.forecast_current(native).is_err() {
            kaspa_core::debug!("[palw-tb1-holder] Job {} discarded changed publication during projection", r.offer);
            return;
        }
        let delivery_gap = attempt.inventory.confirmation.zip(planned.as_ref())
            .map(|((depth, _), seqs)| u64::from(depth).saturating_sub(seqs.len() as u64));
        let direct_gap = attempt.inventory.confirmation.zip(prepared.as_ref())
            .map(|((depth, _), seqs)| u64::from(depth).saturating_sub(seqs.len() as u64));
        let missing = attempt.inventory.confirmation.zip(supported)
            .map(|((depth, _), count)| u64::from(depth).saturating_sub(count));
        let uncovered = attempt.inventory.confirmation.map(|(depth, _)| u64::from(depth).saturating_sub(visible));
        let prior_uncovered = demand.map(|d| u64::from(d.depth).saturating_sub(visible + 1));
        kaspa_core::info!(
            "[palw-tb1-holder] Job preflight offer={} parent={} root={} sequence={} lease={} reward={} liability={} carrierFee={} \
             reviewBytes={} leaseBytes={} controlSlotsAtQuote={:?} workMaterialCap={} proposed={} expiresExclusive={} afterCurrentAtQuote={:?} \
             laterVisibleFeePairs={} probes={} partialScan={} newConfirmationDepthAndWorkLe={:?} newDepthWithoutVisibleFees={:?} \
             priorDemand={:?} priorDepthWithoutVisibleFees={:?} sameLeaseRoomAtQuote={:?} preparedWithFees={:?} \
             newDepthBeyondPrepared={:?} explicitCarrierSequenceAtQuote={:?} explicitCarrierSequencesAtQuote={:?} \
             preparedWithExplicitCarriers={:?} newDepthBeyondExplicitPrepared={:?} \
             preparedWithDeliveryPlan={:?} newDepthBeyondDeliveryPlan={:?} explicitRootsTruncated={:?} \
             preparedWithUnusedTransferWindows={:?} newDepthBeyondUnusedWindows={:?} \
             preparingWithExplicitCarriers={:?} preparingWithUnusedTransferWindows={:?} currentReleaseSupport={:?} \
             readyPrefixAtQuote={:?} newDepthBeyondReadyPrefix={:?} firstHoldSequence={:?} followOnStop={:?} resume={} \
             retainedMinimalPayerAtQuote={:?} localPaymentRoomAtQuote={:?} currentAndReadySeriesAtQuote={:?} \
             newReviewUpperBoundGapsAtQuote={:?} priorDepthBeyondCurrentAndReadyAndUncreditedWorkLe={:?} terminalFundingProven=false. No future payment or capacity reserved. \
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
            r.control_slots,
            r.winner_material_bytes,
            r.proposed.len(),
            self.expires,
            limit,
            visible,
            self.pairs.probes,
            self.pairs.first_unchecked.is_some(),
            attempt.inventory.confirmation,
            uncovered,
            demand.map(|d| (d.job.claim, d.selected, d.depth, d.work_le)),
            prior_uncovered,
            room,
            supported,
            missing,
            first,
            direct,
            prepared,
            direct_gap,
            planned,
            delivery_gap,
            self.truncated_roots,
            fresh,
            fresh_gap,
            preparing,
            provisional,
            room.as_ref().ok().and_then(|r| r.current_release_support),
            coverage.sequences,
            depth_gap,
            coverage.at,
            coverage.stop,
            coverage.stop.resume(),
            attempt.inventory.retained.as_ref().map_err(|e|e.kind()),
            attempt.payments.as_ref().map_err(|e|e.kind()),
            requirements,
            local_gaps,
            prior_gap
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unmetered_and_spent_turns_never_promote_preparing_jobs_or_transfer_budget() {
        let fresh = BTreeSet::from([8, 11]);
        assert_eq!(with_delivery(Some(&[7, 8]), None), None);
        assert_eq!(with_delivery(None, Some(&fresh)), None);
        assert_eq!(with_delivery(Some(&[7]), Some(&fresh)), Some(vec![]));
        assert_eq!(with_delivery(Some(&[7, 8]), Some(&fresh)), Some(vec![8]));
        assert_eq!(with_delivery(Some(&[9, 11]), Some(&fresh)), Some(vec![11]));
    }

    #[test]
    fn partial_fee_scan_only_invalidates_the_unread_horizon() {
        assert!(covers_prepared(Some(9), &[7, 8]));
        assert!(!covers_prepared(Some(8), &[7, 8]));
        assert!(covers_prepared(Some(7), &[]));
        assert!(!covers_prepared(Some(7), &[8]));
        assert!(covers_prepared(None, &[u64::MAX]));
    }

    #[test]
    fn direct_carrier_needs_the_same_ready_sequence_and_unclaimed_input() {
        let rows = [(7, pair(3).0), (8, pair(3).1)];
        let pairs = BTreeMap::from([(7, pair(1)), (8, pair(2))]);
        let both = funding_view(&pairs, Some(&rows), |p| {
            assert_eq!(p.len(), 6);
            Ok(vec![false; 6])
        }).unwrap();
        assert_eq!(both.direct.as_deref(), Some([7, 8].as_slice()));
        assert_eq!(prepared_direct(both.direct.as_deref(), &[8], Some(1)), Some(vec![8]));
        assert_eq!(prepared_direct(both.direct.as_deref(), &[7, 8], Some(1)), Some(vec![7]));
        assert_eq!(prepared_direct(both.direct.as_deref(), &[9], Some(1)), Some(vec![]));
        assert_eq!(prepared_direct(both.direct.as_deref(), &[7], None), None);
        assert_eq!(prepared_direct(None, &[7], Some(1)), None);
        for held in 0..6 {
            let view = funding_view(&pairs, Some(&rows), |_| {
                let mut flags = vec![false; 6];
                flags[held] = true;
                Ok(flags)
            }).unwrap();
            let expected = if matches!(held, 0 | 1 | 4) { vec![] } else { vec![7] };
            assert_eq!(view.direct, Some(expected));
            assert_eq!(view.fees.len(), if held < 4 { 1 } else { 2 });
        }
    }

    #[test]
    fn carrier_prefix_cannot_reassign_removed_fees_or_count_aliased_sources() {
        let pairs = BTreeMap::from([(8, pair(2))]);
        let rows = [(7, pair(3).0), (8, pair(3).1)];
        let view = funding_view(&pairs, Some(&rows), |p| Ok(vec![false; p.len()])).unwrap();
        assert_eq!(view.direct, Some(vec![]));
        assert_eq!(view.fees, BTreeSet::from([8]));
        assert!(funding_view(&pairs, Some(&[(8, pair(2).1)]), |_| unreachable!()).is_err());
        assert!(funding_view(&pairs, Some(&[rows[1], rows[0]]), |_| unreachable!()).is_err());
        assert!(funding_view(&pairs, Some(&rows), |_| Ok(vec![false; 3])).is_err());
        assert!(funding_view(&pairs, None, |_| Err(bad("read failed"))).is_err());
    }

    #[test]
    fn fee_and_carrier_inventory_is_one_bounded_read() {
        let mut pairs = (0..16).map(|n| (n, pair(n))).collect::<BTreeMap<_, _>>();
        let rows = (0..16).map(|n| (n, pair(16 + n).0)).collect::<Vec<_>>();
        let view = funding_view(&pairs, Some(&rows), |points| {
            assert_eq!(points.len(), 48);
            Ok(vec![false; 48])
        }).unwrap();
        assert_eq!(view.direct.unwrap().len(), 16);
        pairs.insert(16, pair(60));
        assert!(funding_view(&pairs, None, |_| unreachable!()).is_err());
    }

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
        assert!(pairs.first_unchecked.is_none());
    }

    #[test]
    fn finite_horizon_distinguishes_end_from_partial_and_read_failure() {
        let end = scan(6..6, 1, |_| unreachable!(), |_, _| unreachable!()).unwrap();
        assert!(end.first_unchecked.is_none() && end.visible.is_empty());
        let miss = scan(0..100, 4, |_| Ok(false), |_, _| Ok(None)).unwrap();
        assert!(miss.first_unchecked == Some(4) && miss.visible.is_empty());
        assert_eq!(miss.probes, MAX_PROBES);
        let exact = scan(0..MAX_PROBES as u64, 1, |_| Ok(true), |_, _| unreachable!()).unwrap();
        assert!(exact.first_unchecked.is_none());
        assert!(scan(0..2, 1, |_| Ok(false), |_, _| Err(io::ErrorKind::WouldBlock.into())).is_err());
    }
}
