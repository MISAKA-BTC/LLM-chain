//! Assign one native inclusion opportunity inside the coordinate's funded interval.

/// The marker and its inclusion delay must fit inside this coordinate's interval. Each unsuccessful probe consumes
/// an occupied point, so sparse calendars cost no work proportional to their span.
pub(super) fn earliest_available(
    start: u64,
    end_exclusive: u64,
    inclusion_delay: u64,
    mut occupied: impl FnMut(u64) -> bool,
) -> Option<u64> {
    let limit = end_exclusive.checked_sub(inclusion_delay)?;
    (start..limit).find(|&daa| !occupied(daa))
}

/// Shift an entire batch until each coordinate has its own inclusion opportunity.
/// Each failed coordinate gives a lower bound for the next possible batch end.
/// Earlier coordinates must be checked again because their intervals moved too.
pub(super) fn available_batch_end(
    nominal_end: u64,
    latest_end: u64,
    interval: u64,
    count: usize,
    delay: u64,
    mut occupied: impl FnMut(u64) -> bool,
) -> Option<u64> {
    const MAX: usize = crate::palw_carriage::PALW_CARRIAGE_MAX_OPENINGS_PER_CALL;
    if count == 0 || count > MAX || nominal_end > latest_end || interval <= delay {
        return None;
    }
    let span = interval.checked_mul(u64::try_from(count).ok()?)?;
    let mut batch_start = nominal_end.checked_sub(span)?;
    let latest_start = latest_end.checked_sub(span)?;
    let last_offset = interval - delay - 1;
    let mut free = [None; MAX];
    'search: loop {
        let mut offset = 0u64;
        for cached in &mut free[..count] {
            let first = batch_start.checked_add(offset)?;
            let last = first.checked_add(last_offset)?;
            let marker = match *cached {
                Some(previous) if previous >= first => previous,
                _ => {
                    let latest_marker = latest_start.checked_add(offset)?.checked_add(last_offset)?;
                    let next = (first..=latest_marker).find(|&daa| !occupied(daa))?;
                    *cached = Some(next);
                    next
                }
            };
            if marker > last {
                batch_start = batch_start.checked_add(marker - last)?;
                continue 'search;
            }
            offset = offset.checked_add(interval)?;
        }
        return batch_start.checked_add(span);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_existing_markers_and_legacy_bookings() {
        let other_markers = [8, 10];
        let legacy_bookings = [9, 10];
        let occupied = |daa: u64| other_markers.contains(&daa) || legacy_bookings.contains(&daa);
        assert_eq!(earliest_available(8, 14, 2, occupied), Some(11));
        assert_eq!(earliest_available(8, 13, 2, occupied), None);
    }

    #[test]
    fn protects_the_full_inclusion_delay_before_the_response_deadline() {
        assert_eq!(earliest_available(10, 15, 4, |_| false), Some(10));
        assert_eq!(earliest_available(10, 15, 4, |daa| daa == 10), None);
        assert_eq!(earliest_available(10, 10, 1, |_| false), None);
        assert_eq!(earliest_available(0, 1, 2, |_| false), None);
        assert_eq!(earliest_available(u64::MAX - 1, u64::MAX, 1, |_| false), None);
    }

    #[test]
    fn work_depends_on_occupied_prefix_instead_of_deadline_distance() {
        let mut probes = Vec::new();
        assert_eq!(
            earliest_available(1, u64::MAX, 1, |daa| {
                probes.push(daa);
                [1, 2, u64::MAX - 2].contains(&daa)
            }),
            Some(3)
        );
        assert_eq!(probes, vec![1, 2, 3]);
    }

    #[test]
    fn earliest_whole_batch_matches_exhaustive_small_calendar() {
        for mask in 0u16..256 {
            let booked = |daa: u64| daa < 8 && (mask & (1u16 << daa)) != 0;
            for interval in 1u64..=3 {
                for delay in 0..interval {
                    for count in 1usize..=3 {
                        let span = interval * count as u64;
                        let expected = (0..=5).find(|start| {
                            (0..count as u64).all(|index| {
                                let first = start + index * interval;
                                (first..first + interval - delay).any(|daa| !booked(daa))
                            })
                        }).map(|start| start + span);
                        assert_eq!(available_batch_end(span, span + 5, interval, count, delay, booked), expected);
                    }
                }
            }
        }
    }

    #[test]
    fn batch_search_stops_at_the_signed_limit_and_handles_large_horizons() {
        assert_eq!(available_batch_end(6, 7, 3, 2, 2, |daa| daa == 3 || daa == 1), None);
        assert_eq!(available_batch_end(6, 8, 3, 2, 2, |daa| daa == 3 || daa == 1), Some(8));
        assert_eq!(available_batch_end(1, 10, 3, 1, 0, |_| false), None);
        assert_eq!(available_batch_end(2, 10, 2, 1, 2, |_| false), None);
        assert_eq!(available_batch_end(u64::MAX, u64::MAX, u64::MAX, 2, 1, |_| false), None);
        let mut checks = 0;
        assert_eq!(
            available_batch_end(u64::MAX - 2, u64::MAX, 2, 1, 1, |daa| {
                checks += 1;
                daa == u64::MAX - 4
            }),
            Some(u64::MAX - 1)
        );
        assert_eq!(checks, 2);
    }

    #[test]
    fn covered_coordinate_shifts_around_earlier_work_on_selected_branch() {
        use super::super::{MATERIAL_TURN_DUE, TABLE};
        use crate::{
            Hash64,
            palw_court_service_state_v2::{CourtServiceStateV2, ServiceClaimBinding, court_service_profile_id_v2},
            palw_court_service_v1::{ServiceCost, ServicePacket, ServiceReservations},
            palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1},
            palw_staged_court_state_v1::{PalwStagedCourtKeyV1, PalwStagedCourtRowV1},
            palw_state_v2::PalwChainStateV2,
        };
        let id = Hash64::from_u64_word;
        let mut state = PalwChainStateV2::genesis();
        let mut route = PalwKernelRouteStateV1::new(palw_kernel_route_policy_v1(id(2), id(3)), None, Default::default());
        let prior = (id(4), id(5));
        let key = [MATERIAL_TURN_DUE.as_slice(), &8u64.to_be_bytes()].concat();
        route.aux.insert((TABLE, key), borsh::to_vec(&prior).unwrap());
        state.kernel_route = Some(route);

        let cost = ServiceCost { bytes: 1, work: 1, io: 1, controls: 1 };
        let mut book = ServiceReservations::new(cost).unwrap();
        let hard = 1 + crate::palw_court_policy_v1::DISPUTE_WINDOW_DAA;
        let packet = ServicePacket { id: [1; 64], release_daa: 9, service_before: 10, cost };
        book.reserve(std::slice::from_ref(&packet), hard).unwrap();
        let claim = id(6);
        let binding = ServiceClaimBinding {
            claim, allocation_id: id(7), source_id: id(8), original_accepted_daa: 1,
            hard_deadline_daa: hard, packet_ids: [packet.id].into_iter().collect(),
        };
        let service = CourtServiceStateV2 {
            version: 2, profile_id: court_service_profile_id_v2(id(9)), source_profile_id: id(9),
            book, claims: [(claim, binding)].into_iter().collect(),
        };
        service.check().unwrap();
        state.staged_courts.insert(PalwStagedCourtKeyV1::CourtService, PalwStagedCourtRowV1::CourtService(Box::new(service).into()));

        // DAA 8 belongs to another coordinate, and DAA 9 to an older Court packet.
        assert_eq!(state.supplier_marker(prior.0, 8, 13, true, Some(2)), Some(10));
        assert_eq!(state.supplier_marker(prior.0, 8, 12, true, Some(2)), None);
        assert_eq!(state.supplier_marker(prior.0, 8, 13, false, Some(2)), None);
        assert_eq!(state.qf1_reserved_material_turn_at(8), Some(prior));
        assert_eq!(state.qf1_reserved_material_turn_at(10), None);
    }
}
