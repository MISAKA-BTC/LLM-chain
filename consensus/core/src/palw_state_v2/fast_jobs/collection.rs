//! Multiple paid offers are collected before the already signed preparation
//! cut. Native advance freezes the whole canonical set once; only that record
//! can create BGW round identifiers. Local queues never create authority.
use super::*;
use sha3::{Digest, Sha3_512};

pub(super) fn collect_key(lease: Hash64, sequence: u64, offer: Hash64) -> Vec<u8> {
    [COLLECT, lease.as_byte_slice(), &sequence.to_be_bytes(), offer.as_byte_slice()].concat()
}
pub(super) fn global_offer_key(profile: Hash64, sequence: u64, offer: Hash64) -> Vec<u8> {
    [GLOBAL, profile.as_byte_slice(), &sequence.to_be_bytes(), offer.as_byte_slice()].concat()
}
fn indexed(state: &PalwChainStateV2, prefix: &[u8], maximum: u64) -> io::Result<Vec<Hash64>> {
    let Some(route) = &state.kernel_route else { return Ok(Vec::new()) };
    let mut result = Vec::new();
    for ((table, key), raw) in route.aux.range((TABLE, prefix.to_vec())..) {
        if *table != TABLE || !key.starts_with(prefix) {
            break;
        }
        if result.len() as u64 >= maximum || key.len() != prefix.len() + 64 {
            return Err(invalid("job collection exceeds its explicit signed slot bound"));
        }
        let id: Hash64 = borsh::from_slice(raw)?;
        if id.as_byte_slice() != &key[prefix.len()..] {
            return Err(invalid("job collection index changes the offer identity"));
        }
        result.push(id);
    }
    Ok(result)
}
pub(super) fn global_ids(state: &PalwChainStateV2, profile: &FastFinalProfileV1, sequence: u64) -> io::Result<Vec<Hash64>> {
    indexed(state, &[GLOBAL, profile.id().as_byte_slice(), &sequence.to_be_bytes()].concat(), profile.max_jobs_per_cycle)
}
impl PalwChainStateV2 {
    /// Read the same profile-wide index used for admission, including other
    /// leases. This is an occupancy observation, never an offer reservation.
    pub fn fast_cycle_profile_occupancy(
        &self,
        profile: &FastFinalProfileV1,
        sequence: u64,
        observation_limit: usize,
    ) -> io::Result<Vec<(Hash64, Hash64)>> {
        if profile.max_jobs_per_cycle > observation_limit as u64 {
            return Err(invalid("profile job bound exceeds observation limit"));
        }
        let expected = profile.id();
        global_ids(self, profile, sequence)?
            .into_iter()
            .map(|id| {
                let row = self.fast_cycle_offer(id)?.ok_or_else(|| invalid("global offer receipt missing"))?;
                if row.offer.profile != expected || row.offer.cycle_sequence != sequence {
                    return Err(invalid("global offer crosses profile or sequence"));
                }
                Ok((id, row.offer.lease))
            })
            .collect()
    }

    /// Accepted offers before or after freeze. This does not grant a round.
    pub fn fast_cycle_collected_offers(&self, lease: Hash64, sequence: u64) -> io::Result<Vec<AcceptedJobOfferV1>> {
        let duty = self.fast_cycle_lease(lease)?.ok_or_else(|| invalid("job collection lost its accepted lease"))?;
        let ids = indexed(self, &[COLLECT, lease.as_byte_slice(), &sequence.to_be_bytes()].concat(), duty.profile.max_jobs_per_cycle)?;
        ids.into_iter()
            .map(|id| {
                let row = self.fast_cycle_offer(id)?.ok_or_else(|| invalid("collected offer has no accepted receipt"))?;
                if row.offer.lease != lease || row.offer.cycle_sequence != sequence || row.offer.profile != duty.profile.id() {
                    return Err(invalid("collected offer crosses its original cycle scope"));
                }
                Ok(row)
            })
            .collect()
    }
}
fn commitment<T: BorshSerialize>(domain: &[u8], body: &T) -> io::Result<Hash64> {
    Ok(Hash64::from_bytes(Sha3_512::new().chain_update(domain).chain_update(borsh::to_vec(body)?).finalize().into()))
}

fn canonical_ids(rows: impl IntoIterator<Item = (Hash64, Hash64)>) -> io::Result<Vec<Hash64>> {
    let mut ids = Vec::new();
    let mut jobs = BTreeSet::new();
    for (offer, job) in rows {
        if offer == Hash64::default()
            || job == Hash64::default()
            || ids.last().is_some_and(|prior| *prior >= offer)
            || !jobs.insert(job)
        {
            return Err(invalid("noncanonical or duplicate accepted job collection"));
        }
        ids.push(offer);
    }
    if ids.is_empty() {
        return Err(invalid("empty offer set cannot create a VSS round"));
    }
    Ok(ids)
}
fn all_before_cut(clocks: impl IntoIterator<Item = u64>, cut: u64) -> bool {
    clocks.into_iter().all(|clock| clock < cut)
}

fn assemble(
    rows: &[AcceptedJobOfferV1],
    source_anchor: Hash64,
    accepted: PalwBlockContextV2,
    clock_ms: u64,
) -> io::Result<FrozenCycleQueueV1> {
    let first = rows.first().ok_or_else(|| invalid("empty offer set cannot create a VSS round"))?;
    let ids = canonical_ids(rows.iter().map(|r| (r.id(), r.offer.job.id())))?;
    if source_anchor == Hash64::default() || accepted.block == Hash64::default() || accepted.block == source_anchor {
        return Err(invalid("frozen set changes its actual native source/acceptance point"));
    }
    let scope = (first.offer.lease, first.offer.profile, first.offer.cycle_sequence);
    if rows.iter().any(|r| {
        (r.offer.lease, r.offer.profile, r.offer.cycle_sequence) != scope
            || r.offer.job.gc2.resource_envelope != first.offer.job.gc2.resource_envelope
            || r.accepted.blue_score >= accepted.blue_score
            || r.accepted.daa_score > accepted.daa_score
            || r.accepted_clock_ms > clock_ms
    }) {
        return Err(invalid("frozen set contains a non-prior or foreign offer"));
    }
    let funding: Vec<_> = rows.iter().map(|r| (r.id(), r.reward_reservation)).collect();
    Ok(FrozenCycleQueueV1 {
        version: 2,
        lease: scope.0,
        profile: scope.1,
        source_anchor,
        accepted_block: accepted.block,
        registration_set: commitment(b"MISAKA/PALW/MinimalGC2/frozen-offers/v2", &(scope, &ids))?,
        funding_reservation: commitment(b"MISAKA/PALW/MinimalGC2/frozen-funding/v2", &(scope, funding))?,
        resource_envelope: first.offer.job.gc2.resource_envelope,
        cycle_sequence: scope.2,
        accepted_daa: accepted.daa_score,
        accepted_blue: accepted.blue_score,
        accepted_clock_ms: clock_ms,
        inner_offer_ids: ids,
    })
}
pub(super) fn validate_queue(state: &PalwChainStateV2, queue: &FrozenCycleQueueV1) -> io::Result<()> {
    let lease = state.fast_cycle_lease(queue.lease)?.ok_or_else(|| invalid("frozen queue lost its accepted lease"))?;
    let rows = state.fast_cycle_collected_offers(queue.lease, queue.cycle_sequence)?;
    let cut = lease.lease.intake_cut(&lease.profile, queue.cycle_sequence).map_err(invalid)?;
    if rows.is_empty()
        || rows.len() as u64 > lease.profile.max_jobs_per_cycle
        || queue.accepted_clock_ms < cut
        || !all_before_cut(rows.iter().map(|row| row.accepted_clock_ms), cut)
    {
        return Err(invalid("frozen job collection violates its signed preparation cut"));
    }
    let point =
        PalwBlockContextV2 { block: queue.accepted_block, blue_score: queue.accepted_blue, daa_score: queue.accepted_daa, subsidy: 0 };
    if queue.accepted_block == Hash64::default()
        || queue.profile != lease.profile.id()
        || *queue != assemble(&rows, queue.source_anchor, point, queue.accepted_clock_ms)?
    {
        return Err(invalid("frozen job scope changed after preparation"));
    }
    Ok(())
}

/// Called before BGW initialization in the ordinary native carrier fold.
/// The clock and cut are from the accepted carrier and signed lease, not wall time.
pub(in crate::palw_state_v2) fn freeze_due(
    builder: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    elapsed_ms: u64,
) -> Result<(), PalwStateV2Error> {
    let cycles: BTreeSet<_> = builder
        .state
        .fast_cycle_pending_jobs()
        .map_err(|_| INVALID)?
        .into_iter()
        .filter(|r| matches!(r.phase, JobPhaseV1::Queued))
        .map(|r| (r.offer.lease, r.offer.cycle_sequence))
        .collect();
    for (lease_id, sequence) in cycles {
        if builder.state.fast_cycle_queue(lease_id, sequence).map_err(|_| INVALID)?.is_some() {
            continue;
        }
        let lease = builder.state.fast_cycle_lease(lease_id).map_err(|_| INVALID)?.ok_or(INVALID)?;
        let clock = lease.elapsed_clock(elapsed_ms).map_err(|_| INVALID)?;
        let cut = lease.lease.intake_cut(&lease.profile, sequence).map_err(|_| INVALID)?;
        if clock.0 < cut {
            continue;
        }
        let rows = builder.state.fast_cycle_collected_offers(lease_id, sequence).map_err(|_| INVALID)?;
        if rows.is_empty() {
            continue;
        }
        if rows.len() as u64 > lease.profile.max_jobs_per_cycle || !all_before_cut(rows.iter().map(|r| r.accepted_clock_ms), cut) {
            return Err(INVALID);
        }
        let parent = builder.state.last_point().ok_or(INVALID)?.block;
        let frozen = assemble(&rows, parent, *point, clock.0).map_err(|_| INVALID)?;
        write(builder, lease_id, queue_key(lease_id, sequence), Some(&frozen))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn canonical_multiple_offers_reject_duplicate_jobs_and_reordering() {
        let h = Hash64::from_u64_word;
        let mut ids = [h(1), h(2)];
        ids.sort();
        assert_eq!(canonical_ids([(ids[0], h(11)), (ids[1], h(12))]).unwrap(), ids);
        assert!(canonical_ids([(ids[1], h(12)), (ids[0], h(11))]).is_err());
        assert!(canonical_ids([(ids[0], h(11)), (ids[1], h(11))]).is_err());
        assert!(canonical_ids([(ids[0], h(11)), (ids[0], h(12))]).is_err());
        assert!(canonical_ids([]).is_err());
    }
    #[test]
    fn preparation_cut_excludes_equal_and_late_new_offers() {
        assert!(all_before_cut([999, 998], 1000));
        assert!(!all_before_cut([999, 1000], 1000));
        assert!(!all_before_cut([1001], 1000));
        assert!(!all_before_cut([0], 0));
    }
}

#[cfg(test)]
mod original_anchor;
