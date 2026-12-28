//! Read-only, same-lease projection. Neither an admission nor a new
//! reservation. An estimate cannot invalidate the current checked offer.
use super::*;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PreparedJobRoomV1 {
    /// Later Ready rounds which still have no selected or proposed owner.
    pub sequences: Vec<u64>,
    /// Incremental concurrent Jobs at this quote, excluding every earlier
    /// owner and the current offer. This is not a count of certified Work.
    pub additional: usize,
    pub hold: Option<ClaimCapacityHold>,
}

fn extend(
    sequences: Vec<u64>,
    proposed: usize,
    stock: &LeaseStock,
    bytes: u64,
    review: u64,
    mut check: impl FnMut(usize, &LeaseStock) -> io::Result<()>,
) -> io::Result<PreparedJobRoomV1> {
    let mut next = LeaseStock { bytes: stock.bytes, review: stock.review, jobs: stock.jobs };
    let mut room = PreparedJobRoomV1 { sequences, ..Default::default() };
    for n in 1..=room.sequences.len() {
        next.add(bytes, review)?;
        let total = proposed.checked_add(n).ok_or_else(|| invalid("prepared Job count overflow"))?;
        if let Err(e) = check(total, &next) {
            // A damaged row or failed read discards the entire estimate.
            // Only a typed capacity limit permits a smaller prefix.
            let Some(hold) = e.get_ref().and_then(|v| v.downcast_ref::<ClaimCapacityHold>()) else { return Err(e) };
            room.hold = Some(*hold);
            break;
        }
        room.additional = n;
    }
    Ok(room)
}

impl Batch {
    pub(super) fn prepared_room(
        &self,
        state: &PalwChainStateV2,
        params: &Params,
        candidate: &JobOfferV1,
        clock: ConsensusTimeMs,
        point: PalwBlockContextV2,
        bytes: u64,
        review: u64,
    ) -> io::Result<PreparedJobRoomV1> {
        let lease = candidate.lease;
        let duty = state.fast_cycle_lease(lease)?.ok_or_else(|| invalid("prepared Job lost lease"))?;
        let stock = self.stock.get(&lease).ok_or_else(|| invalid("prepared Job lost stock"))?;
        let daa = point.daa_score;
        // The current candidate already passed selected seat backing, native
        // schedule, active assignment and independent window checks.
        if !duty.lease.independent() || duty.closed() || daa >= duty.lease.original_service_until_exclusive_daa {
            return Ok(PreparedJobRoomV1::default());
        }
        let range = duty.profile.preparation_range(clock).ok_or_else(|| invalid("prepared Job clock"))?;
        let mut sequences = Vec::new();
        for sequence in range {
            if sequence <= candidate.cycle_sequence
                || !duty.lease.admits_sequence(sequence)
                || self.rounds.contains_key(&sequence)
                || clock.0 >= duty.lease.intake_cut(&duty.profile, sequence).map_err(invalid)?
                || state.fast_cycle_queue(lease, sequence)?.is_some()
                || !collection::global_ids(state, &duty.profile, sequence)?.is_empty()
                || !state.fast_job_ready_for_sequence(
                    &duty,
                    sequence,
                    clock,
                    point.blue_score,
                    daa,
                    candidate.job.earliest_open_daa..=candidate.job.latest_open_daa,
                )?
            {
                continue;
            }
            // Only test the original time limits. Never turn this copy into
            // a new signed offer, price, target, or synthetic acceptance.
            let mut terms = candidate.clone();
            terms.cycle_sequence = sequence;
            if duty.review_window_possible(&terms, daa)? {
                sequences.push(sequence);
            }
        }
        extend(sequences, self.proposed.len(), stock, bytes, review, |total, projected| {
            if let Some(hold) = state.fast_job_batch_capacity_hold(params, daa, total)? {
                return Err(hold.into_error());
            }
            fast_cycle::check_review_batch_stock(state, lease, projected.bytes, projected.review, projected.jobs)?;
            minimal_review_fee::check_review_batch(state, Some(&duty), u32::try_from(total).map_err(io::Error::other)?)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prepared_room_counts_all_workers_but_only_this_lease_stock() {
        let held = LeaseStock { bytes: 70, review: 40, jobs: 2 };
        let limit = ClaimCapacityHold::Lease { lease: Hash64::default(), retained: 1, review: 0 };
        let result = extend(vec![8, 10], 4, &held, 15, 4, |total, next| {
            assert_eq!(next.jobs + 2, total as u64);
            assert_eq!(next.review, 40 + 4 * (next.jobs - 2));
            if next.bytes > 99 {
                return Err(limit.into_error());
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(result.additional, 1);
        assert_eq!(result.hold, Some(limit));
        assert_eq!((held.jobs, held.bytes, held.review), (2, 70, 40));
    }

    #[test]
    fn incomplete_future_read_does_not_return_a_partial_service_estimate() {
        let result = extend(vec![9, 10], 1, &LeaseStock::default(), 10, 2, |total, _| {
            if total == 3 {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            Ok(())
        });
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::WouldBlock);
        let stock = LeaseStock { bytes: u64::MAX, ..Default::default() };
        assert!(extend(vec![1], 1, &stock, 1, 0, |_, _| unreachable!()).is_err());
        assert_eq!(extend(vec![], 1, &stock, 1, 0, |_, _| unreachable!()).unwrap(), PreparedJobRoomV1::default());
    }
}
