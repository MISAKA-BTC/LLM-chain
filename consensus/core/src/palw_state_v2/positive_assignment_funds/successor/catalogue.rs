//! Borrow the issuer's verified catalogue without assigning a digest
//! domain. There is no decoder, signature authority or fallback from r1.
//! A catalogue identifies canonical items, not an arbitrary transport split.
use super::*;
use crate::palw_native_resource_v1::{reserve_native_pending_requests_v1, typed::BTreeNodeEnvelopeV1};

use crate::palw_positive_assignment_funds_v2::AssignmentHistoryAllocationV2;
use crate::palw_positive_assignment_material_v2::AssignmentAdmissionMaterialV2;

impl Fixed<'_> {
    fn bounded(&self) -> bool {
        self.retained_bytes != 0
            && !self.items.is_empty()
            && !self.split.is_empty()
            && self.items.len() as u64 <= self.retained_bytes
            && self.split.len() as u64 <= self.retained_bytes
    }

    pub(in super::super) fn matches(&self, manifest: Digest, items: &[&[u8]], split: &[&[u8]], bytes: u64) -> bool {
        self.manifest == manifest && self.retained_bytes == bytes && self.items == items && self.split == split
    }
}

// Check the complete signed suffix before allocating the duplicate index.
// Each additional catalogue has its own exact increment. The original A
// materials and items already promised to another J cannot be billed again.
fn extent(entries: &[Fixed<'_>], poster: Digest, joins: &[Digest], base: u64, mut additional: u64) -> Option<(u64, u64)> {
    let (first, rest) = entries.split_first()?;
    if !first.bounded() || first.manifest != poster || first.retained_bytes > base || rest.len() != joins.len() {
        return None;
    }
    let mut items = u64::try_from(first.items.len()).ok()?;
    let mut bytes = first.retained_bytes;
    for (fixed, digest) in rest.iter().zip(joins) {
        if !fixed.bounded() || fixed.manifest != *digest {
            return None;
        }
        additional = additional.checked_sub(fixed.retained_bytes)?;
        bytes = bytes.checked_add(fixed.retained_bytes)?;
        items = items.checked_add(u64::try_from(fixed.items.len()).ok()?)?;
    }
    Some((items, bytes))
}

fn contents(entries: &[Fixed<'_>]) -> Option<()> {
    let mut seen = std::collections::BTreeSet::new();
    for fixed in entries {
        super::super::terminal::metadata::check_items(&mut seen, fixed.items, fixed.split, fixed.retained_bytes)?;
    }
    Some(())
}

impl AssignmentAdmissionMaterialV2 {
    /// Local Open preflight over canonical bytes, also used when restoring
    /// the original reservation. The caller supplies the complete Open
    /// journal record size. This allocates no on-chain capacity, identifies
    /// no future payer, and cannot activate an r1 admission.
    pub fn native_join_inventory_v2(
        &self,
        first_record_bytes: u64,
        candidate: &AssignmentJoinInventoryV2<'_>,
    ) -> Result<AssignmentHistoryAllocationV2, PalwStateV2Error> {
        use misaka_palw_positive_contract::assignment::{
            control_material::ASSIGNMENT_CONTROL_OVERHEAD_BYTES_V2, journal::ASSIGNMENT_JOURNAL_HEADER_BYTES_V2,
        };
        self.assignment_policy.validate_shape().map_err(refused)?;
        self.native_preimages.validate(&self.assignment_policy).map_err(refused)?;
        let minimum = self
            .money
            .usage
            .admission_bytes
            .checked_add(ASSIGNMENT_CONTROL_OVERHEAD_BYTES_V2 as u64)
            .and_then(|n| n.checked_add(ASSIGNMENT_JOURNAL_HEADER_BYTES_V2 as u64))
            .ok_or_else(bad)?;
        if first_record_bytes < minimum || candidate.additional_retained > candidate.additional_reserved {
            return Err(bad());
        }
        let plan = self.native_terminal_estimate_v2().ok_or_else(bad)?;
        let allocation = plan
            .reserved_history(
                self,
                first_record_bytes,
                candidate.terminal_bytes,
                candidate.additional_reserved,
                candidate.additional_replay,
            )
            .ok_or_else(bad)?;
        // A material-bearing addition cannot fit a zero replay allowance.
        if !candidate.catalogues.is_empty() && candidate.additional_replay == 0 {
            return Err(bad());
        }
        let schedule = &self.native_preimages.source_policy.work;
        let maximum_work = self.custody.replay_work.min(self.assignment_policy.max_replay_work);
        let controls = maximum_work.checked_div(schedule.per_control).ok_or_else(bad)?;
        let heap =
            self.custody.heap_bytes.min(self.assignment_policy.max_heap_bytes).min(self.native_preimages.physical.max_heap_bytes);
        let used = check_catalogues(
            candidate.poster_manifest,
            candidate.catalogues,
            plan.accounts.checked_sub(2).ok_or_else(bad)?,
            heap,
            controls,
        )?;
        let cost = used.checked_mul(schedule.per_control).ok_or_else(bad)?;
        let available_work = maximum_work.checked_sub(cost).ok_or_else(bad)?;
        let (items, bytes) = extent(
            candidate.fixed,
            candidate.poster_manifest,
            candidate.catalogues,
            self.custody.retained_bytes.min(allocation.ordinary_retained_bytes),
            candidate.additional_retained,
        )
        .ok_or_else(bad)?;
        let count = items.checked_mul(size_of::<BTreeNodeEnvelopeV1<&[u8], ()>>() as u64).ok_or_else(bad)?;
        let reads = bytes.checked_mul(3 + u64::from(items.ilog2())).ok_or_else(bad)?;
        let work = schedule.court_body_work(reads).map_err(refused)?;
        if count > heap || work > available_work {
            return Err(bad());
        }
        let lease = reserve_native_pending_requests_v1(count).map_err(PalwStateV2Error::NativeResource)?.ok_or_else(|| {
            PalwStateV2Error::NativeContextUnavailable(
                crate::palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1::CapacityUnavailable,
            )
        })?;
        contents(candidate.fixed).ok_or_else(bad)?;
        lease.materialized_v1();
        Ok(allocation)
    }
}

impl OriginalJoin<'_> {
    // Reopen the same ordinal at intake, on later joins and at close.
    // An equal fee is not evidence of the correct quantity or catalogue.
    pub(in super::super) fn incremental(&self, ordinal: usize, id: Digest, usage: Measured) -> Option<()> {
        let original = self.fixed.get(ordinal)?;
        let physical = &self.material.native_preimages.physical;
        (ordinal != 0
            && original.manifest == id
            && original.retained_bytes == usage.retained_bytes
            && usage.bytes <= physical.max_admission_bytes
            && usage.signatures <= physical.max_signatures
            && usage.writes <= physical.max_utxo_writes
            && usage.replay <= physical.max_replay_bytes
            && usage.reserved <= physical.max_retained_bytes)
            .then_some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_inventory_checks_the_unfilled_suffix_without_charging_the_poster_twice() {
        let a = Fixed { manifest: Digest([1; 64]), items: &[b"one"], split: &[b"on", b"e"], retained_bytes: 3 };
        let j = Fixed { manifest: Digest([2; 64]), items: &[b"two"], split: &[b"two"], retained_bytes: 3 };
        let k = Fixed { manifest: Digest([3; 64]), items: &[b"xxx"], split: &[b"x", b"xx"], retained_bytes: 3 };
        let signed = [j.manifest, k.manifest];
        assert_eq!(extent(&[a, j, k], a.manifest, &signed, 3, 6), Some((3, 9)));
        assert!(extent(&[a, j], a.manifest, &signed, 3, 6).is_none());
        assert!(extent(&[a, k, j], a.manifest, &signed, 3, 6).is_none());
        assert!(extent(&[a, j, k], a.manifest, &signed, 9, 5).is_none());
        assert!(contents(&[a, j, k]).is_some());
        for old in [a, j] {
            let duplicate = Fixed { items: old.items, split: old.items, ..k };
            assert!(contents(&[a, j, duplicate]).is_none());
        }
        assert!(contents(&[a, j, Fixed { split: &[b"xxY"], ..k }]).is_none());
        assert!(contents(&[a, j, Fixed { retained_bytes: 4, ..k }]).is_none());
        assert!(k.matches(k.manifest, k.items, k.split, 3));
        assert!(!k.matches(k.manifest, j.items, j.split, 3));
        assert!(!k.matches(k.manifest, k.items, &[b"xxx"], 3));
        assert!(!k.matches(k.manifest, &[b"x", b"xx"], k.split, 3));
    }
}
