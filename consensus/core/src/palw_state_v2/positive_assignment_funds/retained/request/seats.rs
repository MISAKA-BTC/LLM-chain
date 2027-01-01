//! Bind the selected draw to the frozen Open cohort once per retained Case.
//! One registration can fill multiple seats but still signs only once.
use super::*;
use crate::{
    palw_kernel_route_v1::palw_kernel_bond_id_v1,
    palw_positive_certification_v2::{CheckedPositiveProjection, MAX_POSITIVE_DRAW_POSITIONS_V2},
    palw_security_certification_v1::{PalwSecurityCertificationPolicyV1, palw_certification_registration_admits_v1},
};

pub struct Seats<'a> {
    drawn: &'a [u8],
    // Store the reference only at the first occurrence of each physical ID.
    first: [Option<&'a PalwBondStateV2>; MAX_POSITIVE_DRAW_POSITIONS_V2 as usize],
}

fn missing_registration() -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, "selected Case registration unavailable")
}

impl<'a> Seats<'a> {
    pub fn open(
        projection: &CheckedPositiveProjection,
        roster: &[u8],
        drawn: &'a [u8],
        lookup: &dyn Fn(&PalwBondKeyV2) -> Option<&'a PalwBondStateV2>,
        per_control: u64,
        work: &mut u64,
    ) -> io::Result<Self> {
        let h = &projection.fixed.header;
        *work = work.checked_sub(per_control).ok_or_else(unavailable)?;
        let worker = lookup(&PalwBondKeyV2(native_assignment_outpoint_v2(h.worker))).ok_or_else(missing_registration)?;
        if worker.pubkey.as_slice() != h.worker_key.as_slice() || worker.operator_id.as_bytes() != h.worker_operator.0 {
            return Err(different());
        }
        if drawn.is_empty() {
            return Ok(Self { drawn, first: [None; MAX_POSITIVE_DRAW_POSITIONS_V2 as usize] });
        }
        let draw = projection.draw.ok_or_else(different)?;
        let candidates =
            AssignmentVerifierCandidatesV2::decode_with_work_bound_v2(roster, per_control, work).map_err(|_| unavailable())?;
        Self::bind(drawn, candidates, draw.roster_count, lookup, &h.policy, h.commit_origin.accepted_daa, h.worker_operator)
    }

    fn bind(
        drawn: &'a [u8],
        candidates: AssignmentVerifierCandidatesV2<'_>,
        pool: u64,
        lookup: &dyn Fn(&PalwBondKeyV2) -> Option<&'a PalwBondStateV2>,
        policy: &PalwSecurityCertificationPolicyV1,
        commit: u64,
        producer: Digest,
    ) -> io::Result<Self> {
        let mut seats = Self { drawn, first: [None; MAX_POSITIVE_DRAW_POSITIONS_V2 as usize] };
        let count = usize::from(policy.m);
        if count > seats.first.len() || drawn.len() != 64 * count || pool > candidates.keys().len() as u64 {
            return Err(different());
        }
        let mut matched = 0;
        let mut physical = 0;
        for key in candidates.keys() {
            let id = palw_kernel_bond_id_v1(&key);
            let mut positions = drawn.chunks_exact(64).enumerate().filter_map(|(i, p)| (p == id).then_some(i));
            let Some(i) = positions.next() else { continue };
            let bond = lookup(&key).ok_or_else(missing_registration)?;
            // Neither retirement nor a later slash changes the original
            // operator and registration time. Stake is checked at execution.
            if !palw_certification_registration_admits_v1(
                policy,
                commit,
                &producer.0,
                bond.registered_daa,
                &bond.operator_id.as_bytes(),
            ) || seats.first[i].replace(bond).is_some()
            {
                return Err(different());
            }
            matched += 1 + positions.count();
            physical += 1;
        }
        if matched != count || physical > pool {
            return Err(different());
        }
        Ok(seats)
    }

    pub(super) fn len(&self) -> usize {
        self.drawn.len() / 64
    }

    pub(super) fn members(&self) -> impl Iterator<Item = &'a PalwBondStateV2> + '_ {
        self.first[..self.len()].iter().flatten().copied()
    }

    pub fn registered(&self, id: Digest) -> Option<&'a [u8]> {
        let index = self.drawn.chunks_exact(64).position(|p| p == id.0)?;
        Some(self.first[index]?.pubkey.as_slice())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_positive_assignment_material_v2::ASSIGNMENT_COHORT_MAGIC_V2;

    #[test]
    fn retained_p_reopens_physical_registrations_once_even_after_retirement() {
        let key = |n| PalwBondKeyV2(TransactionOutpoint::new(Hash64::from_u64_word(1), n));
        let mut raw = ASSIGNMENT_COHORT_MAGIC_V2.to_vec();
        raw.extend_from_slice(&2u32.to_le_bytes());
        for i in 0..2 {
            raw.extend(borsh::to_vec(&key(i)).unwrap());
        }
        let mut original =
            palw_bond_state_from_registration_v2(&[7; PUBKEY_BYTES], &[8; 32], 100, Hash64::default(), 90, Default::default());
        original.status = PalwBondStatusV2::Retiring { since_daa: 120, settled_at_since: 1 };
        original.collateral = 0;
        let other =
            palw_bond_state_from_registration_v2(&[9; PUBKEY_BYTES], &[10; 32], 100, Hash64::default(), 91, Default::default());
        let policy = PalwSecurityCertificationPolicyV1 { m: 3, verifier_maturity_daa: 10, ..Default::default() };
        let id = |i| palw_kernel_bond_id_v1(&key(i));
        let repeated = [id(0), id(0), id(0)].concat();
        let mixed = [id(0), id(1), id(0)].concat();
        let foreign = [id(0), id(2), id(0)].concat();
        let producer = Digest([1; 64]);
        let lookup = |k: &PalwBondKeyV2| Some(if *k == key(0) { &original } else { &other });
        let candidates = || AssignmentVerifierCandidatesV2::decode(&raw).unwrap();
        let seats = Seats::bind(&repeated, candidates(), 1, &lookup, &policy, 100, producer).unwrap();
        assert_eq!(seats.members().count(), 1);
        assert_eq!(seats.registered(Digest(id(0))), Some(original.pubkey.as_slice()));
        assert!(seats.registered(Digest(id(1))).is_none());
        let requester = principal(&[7; PUBKEY_BYTES]);
        assert_eq!(drawn_requester_v2(seats.members(), requester).unwrap(), [7; PUBKEY_BYTES]);
        assert!(drawn_requester_v2(seats.members(), principal(&[9; PUBKEY_BYTES])).is_err());
        assert!(Seats::bind(&mixed, candidates(), 2, &lookup, &policy, 101, producer).is_ok());
        assert!(Seats::bind(&mixed, candidates(), 1, &lookup, &policy, 101, producer).is_err());
        assert!(Seats::bind(&mixed, candidates(), 2, &lookup, &policy, 100, producer).is_err());
        assert!(Seats::bind(&foreign, candidates(), 2, &lookup, &policy, 101, producer).is_err());
        assert!(Seats::bind(&repeated, candidates(), 1, &lookup, &policy, 100, Digest(original.operator_id.as_bytes())).is_err());
        assert_eq!(
            Seats::bind(&repeated, candidates(), 1, &|_| None, &policy, 100, producer).err().unwrap().kind(),
            io::ErrorKind::WouldBlock
        );
    }
}
