//! Fixed, rooted marker windows for a prospective paid PLAN3. Each 10-DAA
//! window covers one opportunity under the pinned isolated maximum DAA step.
use super::super::{gc2_dealer_funding::FundingPolicy, qf1_terminal_court::TABLE};
use super::{conditional, invalid, key, plan2};
use crate::{
    Hash64,
    palw_gc2::shared_court_schedule::{FROM_DAA, PERIOD, UNIT_LIMIT, UNIT_WIDTH as STEP, is_shared_id},
    palw_kernel_route_v1::PalwKernelRouteStateV1,
    palw_tb1::winner_capacity::gc2_budget::conditional::ConditionalStage,
};
use borsh::{BorshDeserialize, BorshSerialize};
use std::io;

pub(in crate::palw_state_v2) const PREFIX: &[u8] = b"gc2/dealer-shared-marker-units/v1/";
const STAGES: usize = 7;
const CAPACITY: usize = UNIT_LIMIT as usize;

#[derive(Clone, Debug, Eq, PartialEq, BorshDeserialize, BorshSerialize)]
pub(in crate::palw_state_v2) struct BookedUnits {
    version: u16,
    profile: Hash64,
    reservation: Hash64,
    policy: Hash64,
    original_packet: Hash64,
    counts: [u16; STAGES],
    starts: [u64; CAPACITY],
}

impl BookedUnits {
    const WIRE_BYTES: usize = 2 + 4 * 64 + 2 * STAGES + 8 * CAPACITY;
    const RETAINED_BYTES: u64 = (1 + 4 + PREFIX.len() + 64 + 4 + Self::WIRE_BYTES) as u64;

    pub(in crate::palw_state_v2) fn retained_bytes_for(policy: &FundingPolicy) -> io::Result<u64> {
        if !is_shared_id(policy.id()?) {
            return Ok(0);
        }
        if usize::from(policy.shared.positions) != CAPACITY {
            return Err(invalid("shared dealer policy changes its native position bound"));
        }
        Ok(Self::RETAINED_BYTES)
    }

    pub(in crate::palw_state_v2) fn retained_bytes(&self) -> u64 {
        Self::RETAINED_BYTES
    }

    pub(in crate::palw_state_v2) fn new(
        opening: &plan2::PlanAuthorizationV2,
        policy: &FundingPolicy,
        stages: &[ConditionalStage; STAGES],
        width: u64,
        windows: &[Vec<[u64; 2]>],
    ) -> io::Result<Self> {
        if width != STEP || windows.len() != STAGES || Self::retained_bytes_for(policy)? == 0 {
            return Err(invalid("invalid shared dealer calendar extent or policy"));
        }
        let mut row = Self {
            version: 1,
            profile: opening.protocol_profile,
            reservation: opening.reservation,
            policy: policy.id()?,
            original_packet: opening.packet_commitment,
            counts: std::array::from_fn(|i| policy.stage[i].units),
            starts: [0; CAPACITY],
        };
        let mut dest = row.starts.iter_mut();
        for (i, units) in windows.iter().enumerate() {
            if units.len() != usize::from(row.counts[i]) {
                return Err(invalid("shared dealer plan does not book every authorized unit"));
            }
            for &[first, last] in units {
                if first.checked_add(STEP - 1) != Some(last) {
                    return Err(invalid("shared dealer unit does not span the required DAA step"));
                }
                *dest.next().ok_or_else(|| invalid("shared dealer unit count exceeds native bound"))? = first;
            }
        }
        row.validate(opening, policy, stages)?;
        Ok(row)
    }

    fn validate(
        &self,
        opening: &plan2::PlanAuthorizationV2,
        policy: &FundingPolicy,
        stages: &[ConditionalStage; STAGES],
    ) -> io::Result<()> {
        opening.validate()?;
        if opening.version != plan2::CONDITIONAL_VERSION
            || opening.accepted_daa < FROM_DAA
            || self.version != 1
            || self.profile != opening.protocol_profile
            || self.reservation != opening.reservation
            || self.original_packet != opening.packet_commitment
            || self.policy != policy.id()?
            || !is_shared_id(self.policy)
            || usize::from(policy.shared.positions) != CAPACITY
        {
            return Err(invalid("shared dealer calendar differs from original funding authority"));
        }
        let mut cursor = 0;
        let mut phase_mask = 0_u8;
        let mut previous_end: Option<u64> = None;
        for (i, stage) in stages.iter().enumerate() {
            let count = self.counts[i];
            if count == 0
                || count != stage.units
                || count != policy.stage[i].units
                || stage.delay != policy.stage[i].after_previous_daa
            {
                return Err(invalid("shared dealer calendar changes signed stage units or delay"));
            }
            let end = cursor + usize::from(count);
            let rows = self.starts.get(cursor..end).ok_or_else(|| invalid("shared dealer window extent exceeds native bound"))?;
            if let Some(last) = previous_end {
                let after = last.checked_add(stage.delay).ok_or_else(|| invalid("shared dealer stage delay overflows"))?;
                if rows[0] < after {
                    return Err(invalid("shared dealer stage would begin before predecessor delay"));
                }
            }
            for &first in rows {
                let last = first.checked_add(STEP - 1).ok_or_else(|| invalid("shared dealer window end overflows"))?;
                phase_mask |= 1_u8 << ((first / STEP) % u64::from(PERIOD));
                if first % STEP != 0
                    || phase_mask.count_ones() > 2
                    || first <= opening.accepted_daa
                    || first < stage.earliest
                    || last > stage.deadline
                    || previous_end.is_some_and(|prior| first <= prior)
                {
                    return Err(invalid("shared dealer unit overlaps or falls outside its signed stage"));
                }
                previous_end = Some(last);
            }
            cursor = end;
        }
        if self.starts[cursor..].iter().any(|&v| v != 0) {
            return Err(invalid("unexpected shared dealer trailing windows"));
        }
        Ok(())
    }

    fn starts_at(&self, stage: usize) -> &[u64] {
        let Some(&count) = self.counts.get(stage) else { return &[] };
        let offset = self.counts[..stage].iter().map(|&n| usize::from(n)).sum::<usize>();
        &self.starts[offset..offset + usize::from(count)]
    }

    pub(in crate::palw_state_v2) fn windows(&self) -> impl Iterator<Item = (u64, u64)> + '_ {
        self.starts.iter().copied().take_while(|&first| first != 0).map(|first| (first, first + (STEP - 1)))
    }

    pub(in crate::palw_state_v2) fn overlaps_stage(&self, stage: usize, low: u64, high: u64) -> bool {
        self.starts_at(stage).iter().any(|&first| first <= high && low <= first + (STEP - 1))
    }

    /// Optional VSS events can leave earlier windows unused. Gaps never allow
    /// reusing a previous source window, including after a restart or repeated DAA.
    pub(in crate::palw_state_v2) fn permits_next(&self, stage: usize, paid: u16, daa: u64, previous: Option<u64>) -> bool {
        let starts = self.starts_at(stage);
        let locate = |at: u64| starts.iter().position(|&first| at >= first && at - first < STEP);
        let Some(index) = locate(daa) else { return false };
        index >= usize::from(paid)
            && match (paid, previous) {
                (0, None) => true,
                (0, Some(_)) | (_, None) => false,
                (_, Some(at)) => locate(at).is_some_and(|prior| prior < index),
            }
    }
}

pub(in crate::palw_state_v2) fn read(route: &PalwKernelRouteStateV1, id: Hash64) -> io::Result<Option<BookedUnits>> {
    let raw = route.aux.get(&(TABLE, key(PREFIX, id)));
    let Some(pending) = plan2::read_pending(route, id)? else {
        return if raw.is_some() { Err(invalid("orphan shared dealer calendar")) } else { Ok(None) };
    };
    if route.aux.contains_key(&(TABLE, key(super::selected_slots::PREFIX, id))) {
        if raw.is_some() || plan2::opening(route, &pending)?.is_none_or(|p| !plan2::uses_selected_funding(p.version)) {
            return Err(invalid("mixed GC2 selected-position and original interval reservations"));
        }
        return Ok(None);
    }
    if !is_shared_id(pending.policy.id()?) {
        return if raw.is_some() { Err(invalid("legacy dealer has an unexpected shared calendar")) } else { Ok(None) };
    }
    let bytes = raw
        .filter(|v| v.len() == BookedUnits::WIRE_BYTES)
        .ok_or_else(|| invalid("original shared dealer calendar is missing or truncated"))?;
    let row: BookedUnits = borsh::from_slice(bytes)?;
    let opening = plan2::opening(route, &pending)?.ok_or_else(|| invalid("shared dealer calendar lost signed opening"))?;
    let conditional = conditional::read(route, id)?.ok_or_else(|| invalid("shared dealer calendar lost conditional stages"))?;
    let stages = std::array::from_fn(|i| conditional.stage(i).expect("fixed seven-stage conditional booking"));
    row.validate(&opening, &pending.policy, &stages)?;
    Ok(Some(row))
}

crate::palw_native_resource_v1::native_struct!(BookedUnits; version,profile,reservation,policy,original_packet,counts,starts);
crate::palw_native_resource_v1::wire::wire_struct!(BookedUnits;u16,Hash64,Hash64,Hash64,Hash64,[u16;7],[u64;128]);

#[cfg(test)]
mod tests {
    use super::*;

    fn booking() -> BookedUnits {
        let mut starts = [0; CAPACITY];
        starts[..9].copy_from_slice(&[100, 140, 180, 220, 260, 300, 340, 380, 420]);
        BookedUnits {
            version: 1,
            profile: Hash64::from_u64_word(1),
            reservation: Hash64::from_u64_word(2),
            policy: Hash64::from_u64_word(3),
            original_packet: Hash64::from_u64_word(4),
            counts: [3, 1, 1, 1, 1, 1, 1],
            starts,
        }
    }

    #[test]
    fn original_unit_windows_include_both_ends_and_forbid_reuse() {
        let ranges = booking();
        assert!(ranges.permits_next(0, 0, 100, None));
        assert!(ranges.permits_next(0, 0, 109, None));
        assert!(!ranges.permits_next(0, 0, 110, None));
        assert!(!ranges.permits_next(0, 1, 109, Some(100)));
        assert!(!ranges.permits_next(0, 1, 100, Some(100)));
        assert!(ranges.permits_next(0, 1, 140, Some(109)));
        assert!(!ranges.overlaps_stage(0, 110, 139));
        assert!(ranges.overlaps_stage(0, 139, 140));
        assert!(!ranges.permits_next(7, 0, 100, None));
    }

    #[test]
    fn sparse_stages_restore_the_same_window_and_cannot_reuse_an_earlier_one() {
        let bytes = borsh::to_vec(&booking()).unwrap();
        assert_eq!(bytes.len(), BookedUnits::WIRE_BYTES);
        let restored: BookedUnits = borsh::from_slice(&bytes).unwrap();
        assert!(restored.permits_next(0, 0, 148, None));
        assert!(restored.permits_next(0, 1, 189, Some(148)));
        assert!(!restored.permits_next(0, 1, 147, Some(148)));
        assert!(!restored.permits_next(0, 1, 100, Some(148)));
        assert!(!restored.permits_next(0, 1, 189, Some(150)));
        assert!(!restored.permits_next(0, 1, 189, None));
        assert!(restored.permits_next(1, 0, 221, None));
        assert_eq!(restored.windows().count(), 9);
    }
}
