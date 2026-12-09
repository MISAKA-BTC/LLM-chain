//! Selected-parent marker positions for prospective, isolated dealer contracts.
use crate::{
    Hash64,
    palw_state_v2::PalwBlockContextV2,
    palw_tb1::{stage_capacity::SelectedPositionBounds, winner_capacity::gc2_budget::conditional::ConditionalStage},
};
use borsh::BorshSerialize;
use sha3::{Digest, Sha3_512};
use std::io;

pub const VERSION: u16 = 4;
pub const CLAIM_VERSION: u16 = 6;
/// Shared-calendar search and ancestry walks have the same bounded work envelope.
pub const MAX_SELECTED_EDGES: u64 = 65_536;

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, serde::Serialize)]
pub struct SelectedUnit {
    pub stage: u8,
    pub unit: u16,
    pub edge: u64,
}

/// Maximum service counts conditional on real native availability before the
/// signed deadlines. This data carries no ordinal, blue prediction or promise of inclusion.
#[derive(Clone, Copy, Debug, PartialEq, Eq, borsh::BorshSerialize, borsh::BorshDeserialize, serde::Serialize, serde::Deserialize)]
pub struct ConditionalQuota {
    pub stage_units: [u16; 7],
    pub original: u8,
    pub g14: u8,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct SelectedAllocation {
    pub version: u16,
    pub origin: Hash64,
    pub terms: Hash64,
    pub units: Vec<SelectedUnit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conditional: Option<ConditionalQuota>,
}

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

/// A valid request whose signed service cannot be guaranteed on this
/// source. The client can refresh after the selected state changes. Retrying
/// a local history read on the same parent cannot alter this decision.
#[derive(Debug)]
struct CapacityRefusal(String);

impl std::fmt::Display for CapacityRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for CapacityRefusal {}

pub(crate) fn no_capacity(reason: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, CapacityRefusal(reason.into()))
}

pub fn capacity_failure(error: &io::Error) -> bool {
    error.get_ref().is_some_and(|cause| cause.is::<CapacityRefusal>())
}

impl BorshSerialize for SelectedAllocation {
    fn serialize<W: io::Write>(&self, writer: &mut W) -> io::Result<()> {
        match (self.version, self.conditional) {
            (VERSION, None) => (self.version, self.origin, self.terms, &self.units).serialize(writer),
            (CLAIM_VERSION, Some(quota)) if self.units.is_empty() => (self.version, self.origin, self.terms, quota).serialize(writer),
            _ => Err(invalid("unexpected fixed edges or unsupported selected allocation format")),
        }
    }
}

impl SelectedAllocation {
    pub fn commitment(&self) -> io::Result<Hash64> {
        if self.origin == Hash64::default() || self.terms == Hash64::default() {
            return Err(invalid("invalid service authority"));
        }
        if self.version == CLAIM_VERSION {
            let quota = self.conditional.ok_or_else(|| invalid("conditional reservation missing"))?;
            let total: u32 = quota.stage_units.iter().map(|&n| u32::from(n)).sum();
            if quota.stage_units.contains(&0)
                || quota.stage_units[4] != 3
                || quota.original != 1
                || quota.g14 != 1
                || total + 2 > u32::from(super::shared_court_schedule::UNIT_LIMIT)
                || !self.units.is_empty()
            {
                return Err(invalid("invalid conditional quotas or unexpected future marker"));
            }
            return Ok(Hash64::from_bytes(
                Sha3_512::new()
                    .chain_update(b"MISAKA/PALW/GC2/conditional-marker-allocation/v6")
                    .chain_update(borsh::to_vec(self)?)
                    .finalize()
                    .into(),
            ));
        }
        if self.version != VERSION
            || self.conditional.is_some()
            || self.units.is_empty()
            || self.units.len() > usize::from(super::shared_court_schedule::UNIT_LIMIT)
        {
            return Err(invalid("invalid fixed dealer allocation extent or version"));
        }
        let mut expected_stage = 0;
        let mut expected_unit = 0;
        let mut previous_edge = 0;
        for u in &self.units {
            if u.stage == expected_stage + 1 && expected_unit > 0 {
                expected_stage += 1;
                expected_unit = 0;
            }
            if u.stage > 6
                || u.stage != expected_stage
                || u.unit != expected_unit
                || u.edge <= previous_edge
                || u.edge > MAX_SELECTED_EDGES
            {
                return Err(invalid("noncanonical selected dealer stage, unit or parent edge"));
            }
            expected_unit += 1;
            previous_edge = u.edge;
        }
        if expected_stage != 6 {
            return Err(invalid("incomplete selected dealer allocation"));
        }
        let hash = Sha3_512::new().chain_update(b"MISAKA/PALW/GC2/selected-marker-allocation/v4").chain_update(borsh::to_vec(self)?);
        Ok(Hash64::from_bytes(hash.finalize().into()))
    }
}

/// PALW enforces strictly increasing blue and nondecreasing DAA along its
/// semantic parent path. The DAA mergeset limit bounds a GHOSTDAG edge only.
/// Where more than one raw parent is possible the two parents may differ.
pub(crate) fn bounds(point: &PalwBlockContextV2, n: u64, single_parent: bool) -> io::Result<SelectedPositionBounds> {
    if n > MAX_SELECTED_EDGES {
        return Err(invalid("invalid selected edge distance or native mergeset bound"));
    }
    let overflow = || invalid("selected edge coordinate overflows");
    let blue_min = point.blue_score.checked_add(n).ok_or_else(overflow)?;
    let (blue_max, daa_max) =
        if n == 0 || single_parent { (blue_min, point.daa_score.checked_add(n).ok_or_else(overflow)?) } else { (u64::MAX, u64::MAX) };
    Ok(SelectedPositionBounds { blue_min, blue_max, daa_min: point.daa_score, daa_max })
}

/// A permanent refusal for this parent is a consensus admission error. A
/// retry at a different parent requires a fresh computation and consent.
pub(crate) fn check_opening(point: &PalwBlockContextV2, first: u64, stage: usize) -> io::Result<()> {
    if first > point.daa_score {
        return Err(no_capacity(format!(
            "selected dealer stage {stage} requires DAA {first}, guaranteed parent DAA is {} and the per-edge floor is zero",
            point.daa_score
        )));
    }
    Ok(())
}

/// The block containing a carrier, its source parent and its following
/// acceptance have distinct selected positions. Query the entire reachable
/// interval at each one. A deadline crossing is never an ordinal.
pub(crate) fn place(
    point: &PalwBlockContextV2,
    parent_edge: u64,
    single_parent: bool,
    max_edges: u32,
    stages: &[ConditionalStage; 7],
    exchange_end: u64,
    close_blue: u64,
    mut available: impl FnMut(u64, SelectedPositionBounds, &ConditionalStage) -> io::Result<bool>,
) -> io::Result<Vec<SelectedUnit>> {
    let total: usize = stages.iter().map(|s| usize::from(s.units)).sum();
    if total > usize::from(super::shared_court_schedule::UNIT_LIMIT)
        || stages.iter().any(|s| s.units == 0 || s.earliest > s.deadline)
        || stages[..4].windows(2).any(|s| s[0].deadline >= s[1].deadline)
        || stages[4].units != 3
    {
        return Err(invalid("invalid selected dealer stage counts or signed cuts"));
    }
    let mut units = Vec::with_capacity(total);
    let mut last = None;
    // The next block is the prospective acceptance, not a service opportunity.
    let mut distance = 2;
    for (i, stage) in stages.iter().enumerate() {
        let after_cut = match i {
            1..=4 => stages[i - 1].deadline.checked_add(1).ok_or_else(|| invalid("signed cut overflows"))?,
            _ => 0,
        };
        let mut first = stage.earliest.max(after_cut);
        if let Some(previous) = last {
            first = first.max(u64::checked_add(previous, stage.delay).ok_or_else(|| invalid("selected stage delay overflows"))?);
        }
        // The native minimum is independent of the number of remaining edges.
        // No amount of search can prove a later opening from this parent.
        check_opening(point, first, i)?;
        for unit in 0..stage.units {
            loop {
                let edge = parent_edge
                    .checked_add(distance)
                    .filter(|&x| x < MAX_SELECTED_EDGES && x <= u64::from(max_edges))
                    .ok_or_else(|| no_capacity("selected dealer placement exceeds the bounded horizon"))?;
                let prev = bounds(point, distance - 1, single_parent)?;
                let at = bounds(point, distance, single_parent)?;
                let accepted = bounds(point, distance + 1, single_parent)?;
                if accepted.daa_max > stage.deadline {
                    return Err(no_capacity(format!(
                        "selected dealer stage {i} unit {unit} cannot guarantee its original DAA deadline {}",
                        stage.deadline
                    )));
                }
                let legal_blue = match (i, unit) {
                    (0..=3, _) => prev.blue_min >= exchange_end,
                    (4, 0) => at.blue_max < close_blue,
                    (4, 1) => at.blue_min == close_blue && at.blue_max == close_blue,
                    (4, 2) => at.blue_min > close_blue,
                    _ => true,
                };
                if prev.daa_min >= first && legal_blue && available(edge, at, stage)? {
                    units.push(SelectedUnit { stage: i as u8, unit, edge });
                    last = Some(accepted.daa_max);
                    // The next source observes the preceding carrier's payment.
                    // Original/G14 are independently checked at their own owner.
                    distance += 2;
                    break;
                }
                distance += 1;
            }
        }
    }
    Ok(units)
}

#[cfg(test)]
mod allocation_tests {
    use super::*;

    #[test]
    fn only_an_explicit_impossible_offer_is_a_capacity_refusal() {
        let unavailable = no_capacity("no remaining source in this signed offer");
        assert!(capacity_failure(&unavailable));
        assert!(!capacity_failure(&invalid("no remaining source in this signed offer")));
        assert!(!capacity_failure(&io::Error::new(io::ErrorKind::WouldBlock, "selected history is loading")));
        assert!(!capacity_failure(&io::Error::other("state read failed")));
    }

    fn seven_stages() -> Vec<SelectedUnit> {
        let mut rows = Vec::new();
        for (stage, count) in [48, 16, 16, 16, 3, 1, 1].into_iter().enumerate() {
            for unit in 0..count {
                rows.push(SelectedUnit { stage: stage as u8, unit, edge: 10 + 2 * rows.len() as u64 });
            }
        }
        rows
    }

    /// Independent little-endian fixture with 101 fixed v4 sources, and a
    /// v6 pair obligation and seven quotas over the same origin and terms.
    #[test]
    fn canonical_fixed_and_conditional_wire_vectors() {
        let mut a = SelectedAllocation {
            version: VERSION,
            origin: Hash64::from_bytes([0x11; 64]),
            terms: Hash64::from_bytes([0x22; 64]),
            units: seven_stages(),
            conditional: None,
        };
        assert_eq!(borsh::to_vec(&a).unwrap().len(), 1245);
        assert_eq!(
            a.commitment().unwrap(),
            Hash64::from_bytes([
                0xa2, 0xfa, 0xaf, 0x63, 0x6a, 0x92, 0xaa, 0xe2, 0x11, 0x80, 0x4b, 0x07, 0x8d, 0xc5, 0x0c, 0x24, 0xd4, 0xbf, 0x3d,
                0xbe, 0x51, 0x7d, 0x69, 0x86, 0x84, 0x36, 0x7d, 0x1d, 0x37, 0xdc, 0x16, 0xd9, 0xce, 0xf7, 0x00, 0x35, 0x9b, 0x3c,
                0x17, 0x98, 0x3e, 0x60, 0x0a, 0x55, 0x89, 0xac, 0x35, 0xc2, 0xb3, 0x74, 0xf7, 0x94, 0x48, 0xae, 0xe7, 0x9b, 0x29,
                0x39, 0x56, 0x11, 0xcd, 0x37, 0xb8, 0xc0
            ])
        );
        a.version = CLAIM_VERSION;
        a.units.clear();
        a.conditional = Some(ConditionalQuota { stage_units: [48, 16, 16, 16, 3, 1, 1], original: 1, g14: 1 });
        assert_eq!(borsh::to_vec(&a).unwrap().len(), 146);
        assert_eq!(
            a.commitment().unwrap(),
            Hash64::from_bytes([
                0x33, 0xdf, 0xd6, 0x75, 0xb5, 0x1c, 0x92, 0xa1, 0xa3, 0xa5, 0x3c, 0xda, 0xd0, 0x9a, 0xac, 0x91, 0x50, 0xf4, 0x67,
                0xe4, 0x4b, 0x43, 0x2e, 0xd5, 0x0b, 0xa2, 0x11, 0x48, 0x30, 0x0e, 0xa6, 0x4d, 0x04, 0x1b, 0x07, 0xe3, 0x95, 0x54,
                0xcc, 0x3c, 0xa0, 0xe1, 0xa1, 0xcf, 0x63, 0xe1, 0x73, 0xd6, 0x6a, 0x14, 0xdf, 0xf1, 0x01, 0x4f, 0xeb, 0x9b, 0x08,
                0xf9, 0xb4, 0x5e, 0x29, 0x4e, 0x1e, 0xeb
            ])
        );
    }

    #[test]
    fn published_plan4_preimage_is_stable_and_plan6_commits_counts_without_edges() {
        let mut a = SelectedAllocation {
            version: VERSION,
            origin: Hash64::from_u64_word(1),
            terms: Hash64::from_u64_word(2),
            units: seven_stages(),
            conditional: None,
        };
        #[derive(BorshSerialize)]
        struct PublishedV4<'a> {
            version: u16,
            origin: Hash64,
            terms: Hash64,
            units: &'a [SelectedUnit],
        }
        let wire = PublishedV4 { version: 4, origin: a.origin, terms: a.terms, units: &a.units };
        let old: [u8; 64] = Sha3_512::new()
            .chain_update(b"MISAKA/PALW/GC2/selected-marker-allocation/v4")
            .chain_update(borsh::to_vec(&wire).unwrap())
            .finalize()
            .into();
        assert_eq!(borsh::to_vec(&a).unwrap(), borsh::to_vec(&wire).unwrap());
        assert_eq!(a.commitment().unwrap(), Hash64::from_bytes(old));
        a.version = CLAIM_VERSION;
        a.conditional = Some(ConditionalQuota { stage_units: [48, 16, 16, 16, 3, 1, 1], original: 1, g14: 1 });
        assert!(a.commitment().is_err());
        a.units.clear();
        let commitment = a.commitment().unwrap();
        a.conditional.as_mut().unwrap().stage_units[0] -= 1;
        assert_ne!(commitment, a.commitment().unwrap());
        a.conditional.as_mut().unwrap().g14 = 0;
        assert!(a.commitment().is_err());
    }
}
