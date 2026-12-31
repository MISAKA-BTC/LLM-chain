//! RFC-0014 §3.1 testnet-12 allocation. The caller authenticates the frozen
//! inventory, eligible slots, round, and independent SCHEDULE publication.
use super::ExecPurpose;
use crate::Hash64;
use sha3::{Digest, Sha3_512};
use std::collections::BTreeMap;
use std::ops::Range;

fn domain(label: &[u8]) -> Sha3_512 {
    Sha3_512::new().chain_update(b"MISAKA/PALW/SCHEDULE/").chain_update(label)
}

/// Identifier of the adopted testnet-12 allocation algorithm. Other policy
/// identifiers must dispatch to their own implementation.
pub fn rank_pair_policy_id() -> Hash64 {
    Hash64::from_bytes(domain(b"rank-pair-policy/v1").finalize().into())
}

/// Distinct policy IDs commit the fanout and issuance boundary before randomness.
pub fn tx_policy_id(permits: u16, provisional: bool) -> Option<Hash64> {
    if !matches!(permits, 100 | 200 | 300 | 600) {
        return None;
    }
    Some(Hash64::from_bytes(
        domain(b"tx-rank-pair-policy/v2").chain_update(permits.to_le_bytes()).chain_update([u8::from(provisional)]).finalize().into(),
    ))
}

pub fn tx_policy(id: Hash64) -> Option<(u16, bool)> {
    static POLICIES: std::sync::LazyLock<Vec<(Hash64, u16, bool)>> = std::sync::LazyLock::new(|| {
        [100, 200, 300, 600]
            .into_iter()
            .flat_map(|n| {
                [false, true].into_iter().map(move |early| (tx_policy_id(n, early).expect("supported permit count"), n, early))
            })
            .collect()
    });
    POLICIES.iter().find(|p| p.0 == id).map(|p| (p.1, p.2))
}

pub(crate) fn supported(id: Hash64) -> bool {
    id == rank_pair_policy_id() || tx_policy(id).is_some()
}

fn purpose_byte(purpose: ExecPurpose) -> u8 {
    match purpose {
        ExecPurpose::Transactions => 0,
        ExecPurpose::Slice => 1,
    }
}

pub(crate) fn eligible_slot_root(slots: &[u64]) -> Hash64 {
    let mut hash = domain(b"eligible-slots/v1").chain_update((slots.len() as u64).to_le_bytes());
    for slot in slots {
        hash.update(slot.to_le_bytes());
    }
    Hash64::from_bytes(hash.finalize().into())
}

pub struct EligibleSlots<'a> {
    slots: &'a [u64],
    root: Hash64,
}

impl<'a> EligibleSlots<'a> {
    pub fn new(slots: &'a [u64], range: Range<u64>, max_slots: u64) -> Option<Self> {
        if range.is_empty()
            || range.end - range.start > max_slots
            || slots.len() as u64 > max_slots
            || !slots.iter().all(|s| range.contains(s))
            || slots.windows(2).any(|pair| pair[0] >= pair[1])
        {
            return None;
        }
        Some(Self { slots, root: eligible_slot_root(slots) })
    }

    pub fn root(&self) -> Hash64 {
        self.root
    }

    pub fn allocate(
        &self,
        round: Hash64,
        freeze_id: Hash64,
        seed: &[u8; 32],
        credits: &BTreeMap<Hash64, ExecPurpose>,
    ) -> Option<(BTreeMap<u64, (Hash64, ExecPurpose)>, Hash64)> {
        self.allocate_for(rank_pair_policy_id(), round, freeze_id, seed, credits)
    }

    pub(crate) fn allocate_for(
        &self,
        policy: Hash64,
        round: Hash64,
        freeze_id: Hash64,
        seed: &[u8; 32],
        credits: &BTreeMap<Hash64, ExecPurpose>,
    ) -> Option<(BTreeMap<u64, (Hash64, ExecPurpose)>, Hash64)> {
        if credits.len() > self.slots.len() {
            return None;
        }
        let context = |label: &[u8]| {
            domain(label)
                .chain_update(round.as_byte_slice())
                .chain_update(freeze_id.as_byte_slice())
                .chain_update(self.root.as_byte_slice())
                .chain_update(seed)
        };
        let work_rank = context(b"work-rank/v1");
        let mut works: Vec<_> = credits
            .iter()
            .map(|(&work, &purpose)| {
                let rank: [u8; 64] =
                    work_rank.clone().chain_update(work.as_byte_slice()).chain_update([purpose_byte(purpose)]).finalize().into();
                (rank, work, purpose)
            })
            .collect();
        works.sort_unstable_by_key(|&(rank, work, _)| (rank, work));

        let slot_rank = context(b"slot-rank/v1");
        let mut slots: Vec<_> = self
            .slots
            .iter()
            .map(|&slot| {
                let rank: [u8; 64] = slot_rank.clone().chain_update(slot.to_le_bytes()).finalize().into();
                (rank, slot)
            })
            .collect();
        slots.sort_unstable();

        let assignments: BTreeMap<_, _> =
            slots.into_iter().zip(works).map(|((_, slot), (_, work, purpose))| (slot, (work, purpose))).collect();
        let mut hash = if tx_policy(policy).is_some() {
            domain(b"allocation/v2").chain_update(policy.as_byte_slice())
        } else {
            domain(b"allocation/v1")
        };
        hash.update((assignments.len() as u64).to_le_bytes());
        for (&slot, &(work, purpose)) in &assignments {
            hash.update(slot.to_le_bytes());
            hash.update(work.as_byte_slice());
            hash.update([purpose_byte(purpose)]);
        }
        Some((assignments, Hash64::from_bytes(hash.finalize().into())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc_0014_candidate_vector() {
        let id = |b| Hash64::from_bytes([b; 64]);
        let credits = BTreeMap::from([(id(1), ExecPurpose::Transactions), (id(2), ExecPurpose::Slice)]);
        let slots = EligibleSlots::new(&[101, 105, 107], 101..108, 7).unwrap();
        let seed = std::array::from_fn(|i| i as u8);
        let (assigned, root) = slots.allocate(id(3), id(4), &seed, &credits).unwrap();
        assert_eq!(assigned, BTreeMap::from([(101, (id(1), ExecPurpose::Transactions)), (105, (id(2), ExecPurpose::Slice))]));
        assert_eq!(
            root.to_string(),
            "a4bc49ff6ab58555629a77d4bb08bd91b27f939e477b3704a5608f2e58e10afcc26bfff1f48bc55dbd7031459dab79eb330a1246e88ac44513562ea8492bf77a"
        );
        assert!(EligibleSlots::new(&[101], 101..108, 7).unwrap().allocate(id(3), id(4), &seed, &credits).is_none());
        for invalid in [&[101, 101], &[105, 101], &[101, 108]] {
            assert!(EligibleSlots::new(invalid, 101..108, 7).is_none());
        }
    }
}
