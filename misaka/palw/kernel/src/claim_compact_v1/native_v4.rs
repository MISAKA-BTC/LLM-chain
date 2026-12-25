//! Native V4 direct-check records over authenticated operands. Frozen names and
//! wire fields remain identifiable; producer validity transcripts are prohibited.
use super::native_v2::*;
use super::*;
use crate::claim_interactive_v3::CompiledClaimProofPlanV3;

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct CompactClaimRegistrationV4 {
    pub version: u16,
    pub registrant: Digest,
    pub contract: NativeCompactContractV2,
    pub coverage: NativeCompactCoverageV2,
    pub plan: CompiledClaimProofPlanV3,
    pub adversary: CompactAdversaryBudgetV4,
}
impl CompactClaimRegistrationV4 {
    pub fn id(&self) -> Digest {
        self.plan.id()
    }
}
/// Stage and scoped seed prevent cross-stage/step/scope replay even when the
/// same registered TIR plan is reused by several native components.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, BorshSerialize, BorshDeserialize)]
pub struct CompactInstanceV4 {
    pub stage: u32,
    pub scoped_seed: Digest,
    pub plan_root: Digest,
    pub position: u32,
    pub occurrence: u16,
    pub relation: u32,
}
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct LocatedCompactProofV4 {
    pub instance: CompactInstanceV4,
    pub proof: CompactRelationProofV1,
}
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct NativeCompactProofV4 {
    pub version: u16,
    pub plan: Digest,
    pub seed: Digest,
    pub proofs: Vec<LocatedCompactProofV4>,
}
impl NativeCompactProofV4 {
    pub fn root(&self) -> Digest {
        object_id(b"MISAKA/PALW/NATIVE-COMPACT-PROOF/V4", self)
    }
    pub fn validate_shape(&self, plan: Digest, seed: Digest, maximum_bytes: u64) -> Result<(), String> {
        if self.version != 4
            || self.plan != plan
            || self.seed != seed
            || self.proofs.windows(2).any(|p| p[0].instance >= p[1].instance)
            || self.proofs.iter().any(|p| {
                !p.proof.compiler.permitted_detection()
                    || p.proof.transcripts.iter().any(|t| !t.is_empty())
                    || p.instance.relation != p.proof.relation
                    || p.instance.position != p.proof.position
                    || p.instance.occurrence != p.proof.occurrence
            })
            || borsh::to_vec(self).map_err(|e| e.to_string())?.len() as u64 > maximum_bytes
        {
            return Err("compact proof version/plan/seed/order/encoding exceeds signed contract".into());
        }
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct CompactAdversaryBudgetV4 {
    pub retry_limit: u32,
    pub grinding_bits_per_beacon: u32,
    pub beacons_per_attempt: u32,
    pub adaptive_statements: u128,
}
impl NativeCompactProofV4 {
    /// Exact allocation-free wire walk before Borsh decodes nested transcript
    /// vectors. A short frame cannot authorize a large announced allocation.
    pub fn decode_bounded(bytes: &[u8], maximum_bytes: u64, maximum_heap: u64) -> Result<Self, String> {
        fn take<'a>(r: &mut &'a [u8], n: usize) -> Result<&'a [u8], String> {
            if n > r.len() {
                return Err("truncated compact proof".into());
            }
            let (a, b) = r.split_at(n);
            *r = b;
            Ok(a)
        }
        fn count(r: &mut &[u8]) -> Result<usize, String> {
            Ok(u32::from_le_bytes(take(r, 4)?.try_into().unwrap()) as usize)
        }
        if bytes.len() as u64 > maximum_bytes {
            return Err("compact proof frame exceeds capacity".into());
        }
        let mut r = bytes;
        take(&mut r, 2 + 64 + 64)?;
        let n = count(&mut r)?;
        if n > r.len() / 157 {
            return Err("compact proof count exceeds exact frame".into());
        }
        let mut heap = (bytes.len() as u128).checked_mul(2).ok_or("compact proof heap overflow")?;
        heap = heap.checked_add(n as u128 * 512).ok_or("compact proof index heap overflow")?;
        for _ in 0..n {
            take(&mut r, 4 + 64 + 64 + 4 + 2 + 4 + 1 + 4 + 4 + 2)?;
            let outer = count(&mut r)?;
            if outer > r.len() / 4 {
                return Err("compact transcript count exceeds frame".into());
            }
            heap = heap.checked_add(outer as u128 * 24).ok_or("compact transcript heap overflow")?;
            for _ in 0..outer {
                let rounds = count(&mut r)?;
                if rounds > r.len() / 4 {
                    return Err("compact sumcheck rounds exceed frame".into());
                }
                heap = heap.checked_add(rounds as u128 * 24).ok_or("compact round heap overflow")?;
                for _ in 0..rounds {
                    let words = count(&mut r)?;
                    let n = words.checked_mul(16).ok_or("compact word bytes overflow")?;
                    take(&mut r, n)?;
                    heap = heap.checked_add(n as u128).ok_or("compact word heap overflow")?;
                }
            }
            if heap > u128::from(maximum_heap) {
                return Err("compact proof decoded workspace exceeds capacity".into());
            }
        }
        if !r.is_empty() || heap > u128::from(maximum_heap) {
            return Err("compact proof trailing bytes/workspace overflow".into());
        }
        borsh::from_slice(bytes).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod permanent_detection_boundary_tests {
    use super::*;
    #[test]
    fn native_records_preserve_old_tags_but_never_accept_validity_payloads() {
        let instance =
            CompactInstanceV4 { stage: 0, scoped_seed: [3; 64], plan_root: [4; 64], position: 0, occurrence: 0, relation: 0 };
        for compiler in CompactRelationCompilerV1::ALL {
            let mut record = NativeCompactProofV4 {
                version: 4,
                plan: [1; 64],
                seed: [2; 64],
                proofs: vec![LocatedCompactProofV4 {
                    instance: instance.clone(),
                    proof: CompactRelationProofV1 { compiler, relation: 0, position: 0, occurrence: 0, transcripts: vec![vec![]] },
                }],
            };
            let bytes = borsh::to_vec(&record).unwrap();
            assert_eq!(borsh::from_slice::<NativeCompactProofV4>(&bytes).unwrap(), record);
            assert_eq!(record.validate_shape([1; 64], [2; 64], 1 << 20).is_ok(), compiler.permitted_detection());
            record.proofs[0].proof.transcripts[0].push(vec![1, 2]);
            assert!(record.validate_shape([1; 64], [2; 64], 1 << 20).is_err());
        }
    }
}
