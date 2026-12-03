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

    pub fn valid(self) -> bool {
        let costs = [self.data, self.reexecution, self.filing, self.adjudication, self.inclusion];
        self.from_daa != u64::MAX
            && self.daa_per_service_unit > 0
            && self.replay_units_per_daa > 0
            && self.source_body_bytes > 0
            && self.reserved_bytes(super::qf1_original_carrier::QF1_ORIGINAL_BODY_BYTES as u64)
                .is_some_and(|minimum| minimum <= self.network_stock_bytes)
            && self.evidence_bytes > 0
            && self.max_position_tiles > 0
            && self.notice > 0
            && self.material >= self.hard
            && self.liability >= self.hard
            && costs.iter().all(|&value| value > 0)
            && costs.into_iter().try_fold(self.notice, u64::checked_add).is_some_and(|end| end <= self.hard)
    }

    pub fn deadlines(self, accepted: u64, signed_end_exclusive: u64, funded_until: u64) -> Option<Deadlines> {
        if !self.valid() { return None; }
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
    params: &crate::config::params::Params, close_daa: u64, signed_end_exclusive: u64, funded_until: u64,
) -> Result<Option<Policy>, &'static str> {
    let policy = params.palw_winner_court_clock.ok_or("missing winner Court policy")?;
    if close_daa < policy.from_daa {
        return Ok(None);
    }
    if params.palw_bmr1_policy.is_none_or(|bmr| close_daa < bmr.from_daa) {
        return Err("winner Court requires active BMR1 liability");
    }
    policy.deadlines(close_daa, signed_end_exclusive, funded_until)
        .ok_or("winner Court deadlines exceed the registered or funded horizon")?;
    Ok(Some(policy))
}
