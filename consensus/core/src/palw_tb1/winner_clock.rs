//! Registered HEX64 Court terms. All offsets are DAA from the accepted Original.
use borsh::{BorshDeserialize, BorshSerialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub from_daa: u64,
    pub notice: u64,
    pub hard: u64,
    pub material: u64,
    pub liability: u64,
    pub data: u64,
    pub reexecution: u64,
    pub filing: u64,
    pub adjudication: u64,
    pub inclusion: u64,
    /// Adopted service and replay rates for the reserved winner profile.
    pub daa_per_service_unit: u64,
    pub replay_units_per_daa: u64,
    pub network_stock_bytes: u64,
    pub evidence_bytes: u64,
    pub source_body_bytes: u64,
    pub max_position_tiles: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Deadlines {
    pub accepted: u64,
    pub notice_until: u64,
    pub hard_until: u64,
    pub material_until: u64,
    pub liability_until: u64,
    pub evidence_bytes: u64,
    pub source_body_bytes: u64,
    pub max_position_tiles: u32,
}

crate::palw_native_resource_v1::native_struct!(Policy;from_daa,notice,hard,material,liability,
    data,reexecution,filing,adjudication,inclusion,daa_per_service_unit,replay_units_per_daa,
    network_stock_bytes,evidence_bytes,source_body_bytes,max_position_tiles);
crate::palw_native_resource_v1::wire::wire_struct!(Policy;
    u64,u64,u64,u64,u64,u64,u64,u64,u64,u64,u64,u64,u64,u64,u64,u32);

pub const POLICY_BYTES: usize = 15 * 8 + 4;

pub fn source_body_size(block: &crate::block::Block) -> Option<u64> {
    let native = block.transactions.iter().map(crate::mass::transaction_estimated_serialized_size).try_fold(0u64, u64::checked_add)?;
    let stored = borsh::object_length(&(block.header.as_ref(), block.transactions.as_ref())).ok()?;
    Some(native.max(u64::try_from(stored).ok()?))
}

impl Policy {
    /// One winner retains both source blocks, its work material and the Court evidence stock.
    pub(crate) fn reserved_bytes(self, work_material_bytes: u64) -> Option<u64> {
        self.source_body_bytes.checked_mul(2)?.checked_add(self.evidence_bytes)?.checked_add(work_material_bytes)
    }

    /// Unallocated DAA after every signed service stage, available once per Claim.
    pub(crate) fn unallocated_service_daa(self) -> Option<u64> {
        [self.notice, self.data, self.reexecution, self.filing, self.adjudication, self.inclusion]
            .into_iter()
            .try_fold(self.hard, u64::checked_sub)
    }

    pub fn valid(self) -> bool {
        let costs = [self.data, self.reexecution, self.filing, self.adjudication, self.inclusion];
        self.from_daa != u64::MAX
            && self.daa_per_service_unit > 0
            && self.replay_units_per_daa > 0
            && self.source_body_bytes > 0
            && self
                .reserved_bytes(super::qf1_original_carrier::QF1_ORIGINAL_BODY_BYTES as u64)
                .is_some_and(|minimum| minimum <= self.network_stock_bytes)
            && self.evidence_bytes > 0
            && self.max_position_tiles > 0
            && self.notice > 0
            && self.material >= self.hard
            && self.liability >= self.hard
            && costs.iter().all(|&value| value > 0)
            && self.unallocated_service_daa().is_some()
    }

    /// Inclusive hard deadlines of Originals which can meet the signed clock after close.
    /// A later acceptance moves every relative deadline by the same DAA offset.
    pub fn hard_deadline_window(self, close_daa: u64, signed_end_exclusive: u64, funded_until: u64) -> Option<(u64, u64)> {
        let first = self.deadlines(close_daa, signed_end_exclusive, funded_until)?.hard_until;
        let last_signed = signed_end_exclusive.checked_sub(1)?.checked_sub(self.hard)?;
        // deadlines() reserves u64::MAX and requires both retention obligations to fit.
        let last_funded = funded_until.min(u64::MAX - 1).checked_sub(self.material.max(self.liability))?;
        let last = last_signed.min(last_funded).checked_add(self.hard)?;
        Some((first, last))
    }

    pub fn deadlines(self, accepted: u64, signed_end_exclusive: u64, funded_until: u64) -> Option<Deadlines> {
        if !self.valid() {
            return None;
        }
        let clocks = Deadlines {
            accepted,
            notice_until: accepted.checked_add(self.notice)?,
            hard_until: accepted.checked_add(self.hard)?,
            material_until: accepted.checked_add(self.material)?.max(signed_end_exclusive),
            liability_until: accepted.checked_add(self.liability)?.max(signed_end_exclusive.checked_sub(1)?),
            evidence_bytes: self.evidence_bytes,
            source_body_bytes: self.source_body_bytes,
            max_position_tiles: self.max_position_tiles,
        };
        let last = clocks.material_until.max(clocks.liability_until);
        (last < u64::MAX && last <= funded_until && clocks.hard_until < signed_end_exclusive).then_some(clocks)
    }
}

/// Terms that a new ticket-qualified registration can fund at the close block.
pub fn registration_terms(
    params: &crate::config::params::Params,
    close_daa: u64,
    signed_end_exclusive: u64,
    funded_until: u64,
) -> Result<Option<Policy>, &'static str> {
    registration_terms_for_opening(params, close_daa, close_daa, false, signed_end_exclusive, funded_until)
}

/// P2 is selected by the ordinary caller from its authenticated pre-EXEC opening.
/// For a cross-fence close, the opening keeps its earlier signed policy; the
/// actual close and both signed horizons must still cover the entire service.
pub fn registration_terms_for_opening(
    params: &crate::config::params::Params,
    close_daa: u64,
    opening_daa: u64,
    is_p2: bool,
    signed_end_exclusive: u64,
    funded_until: u64,
) -> Result<Option<Policy>, &'static str> {
    if opening_daa > close_daa {
        return Err("winner Court opening follows EXEC close");
    }
    let base = params.palw_winner_court_clock.ok_or("missing winner Court policy")?;
    let policy = if is_p2 && params.isolated_court_schedule_active_at(opening_daa) {
        let profile = params.isolated_gc2_profile_at(opening_daa).ok_or("missing active GC2 Court profile")?;
        let updated = crate::palw_gc2::court_schedule::revised_for_profile_at(profile, base, opening_daa)?;
        crate::palw_gc2::court_schedule::check_profile_horizons(
            profile,
            base,
            updated,
            opening_daa,
            signed_end_exclusive,
            funded_until,
        )?;
        updated
    } else {
        base
    };
    if close_daa < policy.from_daa {
        return Ok(None);
    }
    if params.palw_bmr1_policy.is_none_or(|bmr| close_daa < bmr.from_daa) {
        return Err("winner Court requires active BMR1 liability");
    }
    policy
        .deadlines(close_daa, signed_end_exclusive, funded_until)
        .ok_or("winner Court deadlines exceed the registered or funded horizon")?;
    Ok(Some(policy))
}

#[cfg(test)]
mod hard_deadline_window_tests {
    use super::Policy;

    fn policy() -> Policy {
        Policy {
            from_daa: 0,
            notice: 1,
            hard: 6,
            material: 10,
            liability: 8,
            data: 1,
            reexecution: 1,
            filing: 1,
            adjudication: 1,
            inclusion: 1,
            daa_per_service_unit: 1,
            replay_units_per_daa: 1,
            network_stock_bytes: 1 << 30,
            evidence_bytes: 1,
            source_body_bytes: 1,
            max_position_tiles: 1,
        }
    }

    #[test]
    fn only_unallocated_horizon_can_move_material_responses() {
        assert_eq!(policy().unallocated_service_daa(), Some(0));
        assert_eq!(Policy { hard: 8, ..policy() }.unallocated_service_daa(), Some(2));
        assert_eq!(Policy { hard: 5, ..policy() }.unallocated_service_daa(), None);
        assert_eq!(Policy { data: u64::MAX, ..policy() }.unallocated_service_daa(), None);
    }

    #[test]
    fn signed_and_funded_bounds_match_actual_acceptance() {
        for (material, liability) in [(10, 8), (8, 10), (6, 6)] {
            let policy = Policy { material, liability, ..policy() };
            for signed_end in 15..25 {
                for funded_until in 15..32 {
                    let actual: Vec<_> = (12..32)
                        .filter_map(|daa| policy.deadlines(daa, signed_end, funded_until).map(|clock| clock.hard_until))
                        .collect();
                    let range = policy.hard_deadline_window(12, signed_end, funded_until);
                    assert_eq!(range, actual.first().copied().zip(actual.last().copied()));
                    if let Some((first, last)) = range {
                        assert_eq!(actual, (first..=last).collect::<Vec<_>>());
                    }
                }
            }
        }
    }

    #[test]
    fn final_daa_is_excluded_even_with_unbounded_funding() {
        let close = u64::MAX - 20;
        assert_eq!(policy().hard_deadline_window(close, u64::MAX - 1, u64::MAX), Some((close + 6, u64::MAX - 5)));
        assert_eq!(policy().hard_deadline_window(close, u64::MAX, u64::MAX), None);
        assert_eq!(policy().hard_deadline_window(u64::MAX - 6, u64::MAX - 1, u64::MAX), None);
    }
}
