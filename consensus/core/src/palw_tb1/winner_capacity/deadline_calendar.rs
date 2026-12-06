//! Building block for deadline-based Court capacity allocation.
//!
//! This module is not an admission rule. A caller must supply authenticated,
//! guaranteed selected-chain positions and reserve stock and replay separately.

/// Marker, bytes, compute, transient, storage and verification, respectively.
pub(super) type Resources = [u64; 6];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Position {
    /// Selected-block ordinal relative to the pinned parent; not blue score.
    pub ordinal: u64,
    /// Conservative lower and upper DAA bounds for this selected position.
    pub daa_min: u64,
    pub daa_max: u64,
    pub remaining: Resources,
}

/// Bounds on DAA change per selected block. A positive lower bound is an
/// explicit liveness assumption and must never be inferred from a sample.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ProgressBounds {
    pub min_daa_per_block: u64,
    pub max_daa_per_block: u64,
}

/// Explicit budgets at one selected position. Each vector uses the same
/// marker/bytes/Mass/verification units as `Resources`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PositionBudget {
    pub total: Resources,
    pub ordinary: Resources,
    pub tb1: Resources,
    pub existing_court: Resources,
}

impl PositionBudget {
    fn remaining(self) -> Result<Resources, &'static str> {
        if self.total[0] > 1 {
            return Err("invalid Court marker capacity");
        }
        let mut remaining = self.total;
        for reserved in [self.ordinary, self.tb1, self.existing_court] {
            for (available, needed) in remaining.iter_mut().zip(reserved) {
                *available = available.checked_sub(needed).ok_or("existing obligation exceeds Court position")?;
            }
        }
        Ok(remaining)
    }
}

/// Construct bounds for future selected-block ordinals, subtracting the given
/// budgets. This does not authenticate obligations, establish that the blocks
/// will occur, or establish that bounds are an adopted network policy.
pub(super) fn bounded_positions(
    parent_daa: u64,
    bounds: ProgressBounds,
    budgets: &[PositionBudget],
) -> Result<Vec<Position>, &'static str> {
    if budgets.len() > 16_384 || bounds.max_daa_per_block == 0 || bounds.min_daa_per_block > bounds.max_daa_per_block {
        return Err("invalid Court progress bounds");
    }
    budgets
        .iter()
        .enumerate()
        .map(|(index, &budget)| {
            let remaining = budget.remaining()?;
            let ordinal = u64::try_from(index).ok().and_then(|n| n.checked_add(1)).ok_or("Court ordinal overflow")?;
            let daa_min = ordinal
                .checked_mul(bounds.min_daa_per_block)
                .and_then(|n| parent_daa.checked_add(n))
                .ok_or("Court lower DAA overflow")?;
            let daa_max = ordinal
                .checked_mul(bounds.max_daa_per_block)
                .and_then(|n| parent_daa.checked_add(n))
                .ok_or("Court upper DAA overflow")?;
            Ok(Position { ordinal, daa_min, daa_max, remaining })
        })
        .collect()
}

/// Atomically reserve one stage at the earliest eligible positions. Units in
/// one stage must be independent; dependent units need separate stages.
/// The caller supplies all positions; this function never converts DAA to a
/// block count or assumes that a future selected position will exist.
pub(super) fn reserve_stage(
    positions: &mut [Position],
    earliest_ordinal: u64,
    earliest_daa: u64,
    deadline_daa: u64,
    units: usize,
    demand: Resources,
) -> Result<Vec<u64>, &'static str> {
    const LIMIT: usize = 16_384;
    if positions.len() > LIMIT || units == 0 || units > LIMIT || demand[0] != 1 || earliest_daa > deadline_daa {
        return Err("invalid Court stage bounds");
    }
    if positions.iter().any(|p| p.daa_min > p.daa_max || p.remaining[0] > 1)
        || positions.windows(2).any(|p| p[0].ordinal >= p[1].ordinal || p[0].daa_min > p[1].daa_min || p[0].daa_max > p[1].daa_max)
    {
        return Err("invalid selected position calendar");
    }
    let mut selected = Vec::with_capacity(units);
    for (index, position) in positions.iter().enumerate() {
        if position.ordinal < earliest_ordinal || position.daa_min < earliest_daa || position.daa_max > deadline_daa {
            continue;
        }
        if demand.iter().zip(position.remaining).all(|(needed, remaining)| *needed <= remaining) {
            selected.push(index);
            if selected.len() == units {
                break;
            }
        }
    }
    if selected.len() != units {
        return Err("insufficient guaranteed Court positions");
    }
    let mut ordinals = Vec::with_capacity(units);
    for index in selected {
        let position = &mut positions[index];
        for (available, needed) in position.remaining.iter_mut().zip(demand) {
            *available -= needed;
        }
        ordinals.push(position.ordinal);
    }
    Ok(ordinals)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Stage {
    pub earliest_ordinal: u64,
    pub earliest_daa: u64,
    pub deadline_daa: u64,
    /// Minimum delay after the preceding stage's guaranteed completion.
    pub after_previous_daa: u64,
    pub units: usize,
    pub demand: Resources,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Request {
    pub registration_order: u64,
    pub slot: [u8; 64],
    pub stages: Vec<Stage>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Allocation {
    pub slot: [u8; 64],
    pub stage: usize,
    pub ordinals: Vec<u64>,
}

/// Prepare a batch without altering the input on any failure. Only the next
/// stage of each request is eligible; ties use the contract's deterministic
/// deadline, registration, slot and stage order.
pub(super) fn reserve_batch(positions: &mut [Position], requests: &[Request]) -> Result<Vec<Allocation>, &'static str> {
    const LIMIT: usize = 16_384;
    if requests.len() > LIMIT || positions.len() > LIMIT || requests.iter().any(|r| r.stages.is_empty()) {
        return Err("invalid Court batch bounds");
    }
    let count = requests.iter().try_fold(0usize, |n, r| n.checked_add(r.stages.len())).ok_or("Court batch overflow")?;
    if count > LIMIT
        || positions.len().checked_add(requests.len()).and_then(|n| count.checked_mul(n)).is_none_or(|work| work > 64_000_000)
    {
        return Err("Court batch too large");
    }
    let mut ids = std::collections::BTreeSet::new();
    if requests.iter().any(|r| !ids.insert(r.slot)) {
        return Err("duplicate Court slot");
    }
    let mut scratch = positions.to_vec();
    let mut next = vec![0usize; requests.len()];
    let mut previous: Vec<Option<(u64, u64)>> = vec![None; requests.len()];
    let mut result = Vec::with_capacity(count);
    while result.len() < count {
        let i = (0..requests.len())
            .filter(|&i| next[i] < requests[i].stages.len())
            .min_by_key(|&i| {
                let r = &requests[i];
                (r.stages[next[i]].deadline_daa, r.registration_order, r.slot, next[i])
            })
            .ok_or("missing Court stage")?;
        let r = &requests[i];
        let stage = &r.stages[next[i]];
        let (earliest_ordinal, earliest_daa) = if let Some((ordinal, daa)) = previous[i] {
            (
                stage.earliest_ordinal.max(ordinal.checked_add(1).ok_or("Court ordinal overflow")?),
                stage.earliest_daa.max(daa.checked_add(stage.after_previous_daa).ok_or("Court delay overflow")?),
            )
        } else {
            (stage.earliest_ordinal, stage.earliest_daa)
        };
        let ordinals = reserve_stage(&mut scratch, earliest_ordinal, earliest_daa, stage.deadline_daa, stage.units, stage.demand)?;
        let last = *ordinals.last().ok_or("empty Court stage")?;
        let p = scratch.binary_search_by_key(&last, |p| p.ordinal).map_err(|_| "missing reserved position")?;
        previous[i] = Some((last, scratch[p].daa_max));
        result.push(Allocation { slot: r.slot, stage: next[i], ordinals });
        next[i] += 1;
    }
    positions.clone_from_slice(&scratch);
    Ok(result)
}

/// Reserve retention stock and all stages in a single atomic operation.
/// `stock_by_request` is derived from the same signed request order, not from
/// expected wins. Existing stock reservations must already be deducted.
pub(super) fn reserve_batch_with_stock(
    positions: &mut [Position],
    available_stock: &mut u64,
    requests: &[Request],
    stock_by_request: &[u64],
) -> Result<Vec<Allocation>, &'static str> {
    if stock_by_request.len() != requests.len() || stock_by_request.iter().any(|&stock| stock == 0) {
        return Err("invalid Court retention stock");
    }
    let total =
        stock_by_request.iter().try_fold(0u64, |sum, &stock| sum.checked_add(stock)).ok_or("Court retention stock overflow")?;
    let remaining = available_stock.checked_sub(total).ok_or("Court retention stock exhausted")?;
    let allocations = reserve_batch(positions, requests)?;
    *available_stock = remaining;
    Ok(allocations)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_is_atomic_and_uses_selected_positions_not_daa_distance() {
        let mut positions = vec![
            Position { ordinal: 7, daa_min: 20, daa_max: 21, remaining: [1, 5, 5, 5, 5, 5] },
            Position { ordinal: 9, daa_min: 21, daa_max: 22, remaining: [1, 5, 5, 5, 5, 5] },
        ];
        let original = positions.clone();
        assert!(reserve_stage(&mut positions, 7, 20, 22, 3, [1, 1, 1, 1, 1, 1]).is_err());
        assert_eq!(positions, original);
        assert_eq!(reserve_stage(&mut positions, 7, 20, 22, 2, [1, 1, 1, 1, 1, 1]).unwrap(), [7, 9]);
        assert!(reserve_stage(&mut positions, 7, 20, 22, 1, [1, 1, 1, 1, 1, 1]).is_err());
    }

    #[test]
    fn uncertain_deadline_and_exhausted_resource_are_rejected() {
        let mut positions = vec![Position { ordinal: 1, daa_min: 2, daa_max: 4, remaining: [1, 5, 5, 5, 0, 5] }];
        let original = positions.clone();
        assert!(reserve_stage(&mut positions, 1, 2, 3, 1, [1, 0, 0, 0, 0, 0]).is_err());
        assert!(reserve_stage(&mut positions, 1, 2, 4, 1, [1, 0, 0, 0, 1, 0]).is_err());
        assert_eq!(positions, original);
    }

    #[test]
    fn batch_obeys_deadlines_dependencies_and_rolls_back_on_failure() {
        let position = |ordinal| Position { ordinal, daa_min: ordinal, daa_max: ordinal, remaining: [1, 9, 9, 9, 9, 9] };
        let stage = |deadline, delay| Stage {
            earliest_ordinal: 1,
            earliest_daa: 1,
            deadline_daa: deadline,
            after_previous_daa: delay,
            units: 1,
            demand: [1, 1, 1, 1, 1, 1],
        };
        let requests = vec![
            Request { registration_order: 0, slot: [1; 64], stages: vec![stage(4, 0), stage(8, 2)] },
            Request { registration_order: 1, slot: [2; 64], stages: vec![stage(3, 0)] },
        ];
        let mut positions: Vec<_> = (1..=5).map(position).collect();
        let allocated = reserve_batch(&mut positions, &requests).unwrap();
        assert_eq!(
            allocated.iter().map(|a| (a.slot[0], a.stage, a.ordinals[0])).collect::<Vec<_>>(),
            [(2, 0, 1), (1, 0, 2), (1, 1, 4)]
        );
        let mut too_short: Vec<_> = (1..=3).map(position).collect();
        let before = too_short.clone();
        assert!(reserve_batch(&mut too_short, &requests).is_err());
        assert_eq!(too_short, before);
    }

    #[test]
    fn duplicate_slots_and_dependency_overflow_leave_calendar_unchanged() {
        let slot = [7; 64];
        let stage = Stage {
            earliest_ordinal: 1,
            earliest_daa: 1,
            deadline_daa: u64::MAX,
            after_previous_daa: 1,
            units: 1,
            demand: [1, 1, 1, 1, 1, 1],
        };
        let mut positions = vec![Position { ordinal: 1, daa_min: u64::MAX, daa_max: u64::MAX, remaining: [1, 2, 2, 2, 2, 2] }];
        let before = positions.clone();
        let request = Request { registration_order: 1, slot, stages: vec![stage.clone(), stage.clone()] };
        assert!(reserve_batch(&mut positions, &[request.clone(), request.clone()]).is_err());
        assert_eq!(positions, before);
        assert_eq!(reserve_batch(&mut positions, &[request]), Err("Court delay overflow"));
        assert_eq!(positions, before);
    }

    #[test]
    fn batch_reserves_stock_and_positions_atomically() {
        let position = Position { ordinal: 1, daa_min: 2, daa_max: 2, remaining: [1, 5, 5, 5, 5, 5] };
        let stage = Stage {
            earliest_ordinal: 1,
            earliest_daa: 2,
            deadline_daa: 2,
            after_previous_daa: 0,
            units: 1,
            demand: [1, 1, 1, 1, 1, 1],
        };
        let request = Request { registration_order: 0, slot: [1; 64], stages: vec![stage] };
        let mut positions = vec![position.clone()];
        let mut stock = 10;
        assert!(reserve_batch_with_stock(&mut positions, &mut stock, &[request.clone()], &[11]).is_err());
        assert_eq!(positions, [position.clone()]);
        assert_eq!(stock, 10);
        assert!(reserve_batch_with_stock(&mut positions, &mut stock, &[request.clone()], &[8]).is_ok());
        assert_eq!(stock, 2);
        let consumed = positions.clone();
        assert!(reserve_batch_with_stock(&mut positions, &mut stock, &[request], &[1]).is_err());
        assert_eq!(stock, 2);
        assert_eq!(positions, consumed);
    }

    #[test]
    fn selected_position_bounds_keep_zero_progress_and_reject_overflow() {
        let capacity = [PositionBudget {
            total: [1, 8, 8, 8, 8, 8],
            ordinary: [0, 1, 1, 1, 1, 1],
            tb1: [0, 1, 1, 1, 1, 1],
            existing_court: [0, 1, 1, 1, 1, 1],
        }; 2];
        let slow = ProgressBounds { min_daa_per_block: 0, max_daa_per_block: 180 };
        let positions = bounded_positions(100, slow, &capacity).unwrap();
        assert_eq!((positions[0].ordinal, positions[0].daa_min, positions[0].daa_max), (1, 100, 280));
        assert_eq!((positions[1].ordinal, positions[1].daa_min, positions[1].daa_max), (2, 100, 460));
        assert_eq!(positions[0].remaining, [1, 5, 5, 5, 5, 5]);
        assert!(bounded_positions(u64::MAX, slow, &capacity).is_err());
        assert!(bounded_positions(0, ProgressBounds { min_daa_per_block: 2, max_daa_per_block: 1 }, &capacity).is_err());
    }

    #[test]
    fn existing_obligations_cannot_exceed_any_resource_axis() {
        let base = PositionBudget { total: [1, 5, 5, 5, 5, 5], ordinary: [0; 6], tb1: [0; 6], existing_court: [0; 6] };
        for axis in 0..6 {
            let mut bad = base;
            bad.tb1[axis] = base.total[axis] + 1;
            assert!(bad.remaining().is_err());
        }
        let mut occupied = base;
        occupied.existing_court[0] = 1;
        assert_eq!(occupied.remaining().unwrap()[0], 0);
        occupied.tb1[0] = 1;
        assert!(occupied.remaining().is_err());
    }
}
