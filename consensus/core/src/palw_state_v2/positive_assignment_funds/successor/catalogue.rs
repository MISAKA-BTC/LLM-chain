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

// Necessary journal floor for the new reservation, never applied to
// old admissions. Allow both writer receipts per A/J, each Join, and
// a BindResult or Cancel/Expire. Closing images occupy separate storage.
// The actual Join extensions, Result, and partial spends still have to
// pass the full frame and cumulative byte checks when supplied.
const MIN_JOIN_BODY: u64 = 5 + 64 + SIGNATURE_BYTES as u64;

fn journal_floor(first: u64, joins: u64, max_payload: u64) -> Option<(u64, u64)> {
    admission_floor(first, 0, joins, true, max_payload)
}

// All earlier accounts still need their retention check. Only the arriving
// account needs an admission receipt. BindResult uses the decision slot.
fn admission_floor(first: u64, previous: u64, joins: u64, decision: bool, max_payload: u64) -> Option<(u64, u64)> {
    use misaka_palw_positive_contract::assignment::{
        control_material::{ASSIGNMENT_CONTROL_OVERHEAD_BYTES_V2, ASSIGNMENT_METADATA_CONTROL_BYTES_V2},
        journal::ASSIGNMENT_JOURNAL_HEADER_BYTES_V2,
    };

    let header = ASSIGNMENT_JOURNAL_HEADER_BYTES_V2 as u64;
    let control = ASSIGNMENT_CONTROL_OVERHEAD_BYTES_V2 as u64;
    let receipt = ASSIGNMENT_METADATA_CONTROL_BYTES_V2 as u64;
    // The shortest closing operation is Expire. A Join also needs at
    // least the new prover's signature. Do not guess a future wire size.
    let expire = control.checked_add(5 + 64)?;
    let join = control.checked_add(MIN_JOIN_BODY)?;
    let payload = first.checked_sub(header)?;
    if payload > max_payload
        || (previous != 0 && payload < join)
        || receipt > max_payload
        || (decision && expire > max_payload)
        || (joins != 0 && join > max_payload)
    {
        return None;
    }
    let receipts = joins.checked_add(1)?.checked_mul(2)?.checked_add(previous)?;
    let frames = receipts.checked_add(joins)?.checked_add(1 + u64::from(decision))?;
    let bytes = first
        .checked_add(if decision { header.checked_add(expire)? } else { 0 })?
        .checked_add(header.checked_add(receipt)?.checked_mul(receipts)?)?
        .checked_add(header.checked_add(join)?.checked_mul(joins)?)?;
    Some((frames, bytes))
}

// Reserve the proposed literal Join and its outstanding obligations.
// The existing projection walk measures the actual preceding journal.
pub(in super::super) fn before_join(
    material: &AssignmentAdmissionMaterialV2,
    catalogues: usize,
    ordinal: usize,
    decision_pending: bool,
    frames_before: u64,
    payload: u64,
) -> Option<u64> {
    if ordinal == 0 {
        return None;
    }
    let policy = &material.assignment_policy;
    let header = misaka_palw_positive_contract::assignment::journal::ASSIGNMENT_JOURNAL_HEADER_BYTES_V2 as u64;
    let (frames, bytes) = admission_floor(
        header.checked_add(payload)?,
        u64::try_from(ordinal).ok()?,
        u64::try_from(catalogues.checked_sub(ordinal)?).ok()?,
        decision_pending,
        policy.max_frame_bytes,
    )?;
    if frames_before.checked_add(frames)? > u64::from(policy.max_history_frames) {
        return None;
    }
    material.native_assignment_journal_storage_limit_v2().checked_sub(bytes)
}

// Check whether the authorized suffix could fit even at the last
// permissible DAA with the smallest positive measured quantities.
// Never debit this projection, grant an entitlement, or use these
// quantities in place of the actual signed Join and reservation.
fn prefix_allowance(
    entries: &[Fixed<'_>],
    accepted: usize,
    mut limits: Addition,
    prices: AssignmentFeeScheduleV2,
    check_at: u64,
) -> Option<Addition> {
    // The accepted prefix will debit actual quantities. Temporarily set
    // aside only the unfilled suffix. This never creates a future claim.
    for item in entries.get(accepted..)? {
        let floor = Measured {
            signatures: 1,
            replay: 1,
            writes: 1,
            bytes: MIN_JOIN_BODY,
            retained_bytes: item.retained_bytes,
            reserved: item.retained_bytes,
            liability: 0,
        };
        limits = limits.debit(floor.charge(prices, check_at.checked_sub(1)?, check_at)?.0)?;
    }
    Some(limits)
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
        let joins = u64::try_from(candidate.catalogues.len()).map_err(refused)?;
        let (frames, bytes) = journal_floor(first_record_bytes, joins, self.assignment_policy.max_frame_bytes).ok_or_else(bad)?;
        if frames > u64::from(self.assignment_policy.max_history_frames) || bytes > allocation.journal_bytes {
            return Err(bad());
        }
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
            self.money.usage.retained_bytes.min(self.custody.retained_bytes).min(allocation.ordinary_retained_bytes),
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
    // Called after native_join_inventory_v2 has checked the complete
    // catalogue and charged its bounded scan. The selected reservation
    // may have less space than a fresh allocation under the same policy.
    pub(super) fn check_reserved_suffix(&self, first: u64, retention: u64, accepted: usize) -> Option<Addition> {
        let m = self.material;
        let (_, additions) = self.fixed.split_first()?;
        let count = u64::try_from(additions.len()).ok()?;
        let (_, bytes) = journal_floor(first, count, m.assignment_policy.max_frame_bytes)?;
        let check_at = retention.checked_sub(m.assignment_policy.check_window_daa)?;
        if bytes > m.native_assignment_journal_storage_limit_v2() || m.origin.accepted_daa >= check_at {
            return None;
        }
        prefix_allowance(additions, accepted, self.limits, m.native_preimages.assignment_fees, check_at)
    }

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
    fn open_leaves_room_for_both_receipts_per_account_and_one_closing_control() {
        use misaka_palw_positive_contract::assignment::journal::ASSIGNMENT_JOURNAL_HEADER_BYTES_V2;
        let max = 1 << 16;
        let first = max + ASSIGNMENT_JOURNAL_HEADER_BYTES_V2 as u64;
        let (frames, bytes) = journal_floor(first, 0, max).unwrap();
        assert_eq!(frames, 4);
        let (frames, one) = journal_floor(first, 1, max).unwrap();
        assert_eq!(frames, 7);
        assert!(one > bytes + SIGNATURE_BYTES as u64);
        assert_eq!(journal_floor(first, 2, max), Some((10, one + (one - bytes))));
        assert!(journal_floor(first, 0, max - 1).is_none());
        assert!(journal_floor(first, u64::MAX, max).is_none());
        assert!(journal_floor(u64::MAX, 1, u64::MAX).is_none());
    }

    #[test]
    fn unfilled_catalogues_must_fit_the_original_fee_and_capital_even_at_the_last_daa() {
        let j = Fixed { manifest: Digest([2; 64]), items: &[b"two"], split: &[b"two"], retained_bytes: 3 };
        let k = Fixed { manifest: Digest([3; 64]), items: &[b"four"], split: &[b"four"], retained_bytes: 4 };
        let prices = AssignmentFeeScheduleV2 {
            version: 2,
            revision: 1,
            admission: 2,
            per_signature: 3,
            per_admission_byte: 2,
            per_retained_byte_daa: 2,
            per_replay_byte: 1,
            per_utxo_write: 3,
            capital_per_retained_byte: 5,
        };
        // Each admission includes a signed body and nine fixed units.
        // Seven byte-DAA at 2, seven reserved at 5.
        let total = Addition {
            signatures: 2,
            bytes: 2 * MIN_JOIN_BODY,
            retained_bytes: 7,
            replay: 2,
            writes: 2,
            reserved: 7,
            liability: 0,
            fee: 32 + 4 * MIN_JOIN_BODY,
            capital: 35,
        };
        let check = |limit| prefix_allowance(&[j, k], 0, limit, prices, 50);
        assert_eq!(check(total), Some(Addition::default()));
        assert!(check(Addition { fee: total.fee - 1, ..total }).is_none());
        assert!(check(Addition { capital: 34, ..total }).is_none());
        assert!(check(Addition { replay: 1, ..total }).is_none());
        assert!(prefix_allowance(&[j], 0, total, prices, 0).is_none());
        assert!(prefix_allowance(&[Fixed { retained_bytes: u64::MAX, ..j }], 0, total, prices, 50).is_none());
    }

    #[test]
    fn actual_join_charges_leave_the_unfilled_signed_suffix_in_every_dimension() {
        let j = Fixed { manifest: Digest([2; 64]), items: &[b"a"], split: &[b"a"], retained_bytes: 1 };
        let k = Fixed { manifest: Digest([3; 64]), items: &[b"bc"], split: &[b"bc"], retained_bytes: 2 };
        let prices = AssignmentFeeScheduleV2 {
            version: 2,
            revision: 1,
            admission: 1,
            per_signature: 1,
            per_admission_byte: 1,
            per_retained_byte_daa: 1,
            per_replay_byte: 1,
            per_utxo_write: 1,
            capital_per_retained_byte: 1,
        };
        let measured =
            Measured { signatures: 2, bytes: MIN_JOIN_BODY + 7, retained_bytes: 1, replay: 9, writes: 2, reserved: 3, liability: 2 };
        let (actual, _) = measured.charge(prices, 46, 50).unwrap();
        let limits = Addition {
            signatures: 3,
            bytes: measured.bytes + MIN_JOIN_BODY,
            retained_bytes: 3,
            replay: 10,
            writes: 3,
            reserved: 5,
            liability: 2,
            fee: actual.fee + MIN_JOIN_BODY + 6,
            capital: 7,
        };
        let left = |n| prefix_allowance(&[j, k], n, limits, prices, 50);
        assert_eq!(left(1), Some(actual));
        assert_eq!(left(2), Some(limits));
        assert!(left(3).is_none());
        assert_eq!(left(1).unwrap().debit(actual), Some(Addition::default()));
        for used in [
            Addition { fee: actual.fee + 1, ..actual },
            Addition { capital: actual.capital + 1, ..actual },
            Addition { replay: actual.replay + 1, ..actual },
            Addition { reserved: actual.reserved + 1, ..actual },
            Addition { bytes: actual.bytes + 1, ..actual },
        ] {
            assert!(limits.debit(used).is_some());
            assert!(left(1).unwrap().debit(used).is_none());
        }
    }

    #[test]
    fn joins_reserve_retired_receipts_and_release_only_the_existing_bind_slot() {
        use misaka_palw_positive_contract::assignment::{
            control_material::{ASSIGNMENT_CONTROL_OVERHEAD_BYTES_V2, ASSIGNMENT_METADATA_CONTROL_BYTES_V2},
            journal::ASSIGNMENT_JOURNAL_HEADER_BYTES_V2,
        };
        let header = ASSIGNMENT_JOURNAL_HEADER_BYTES_V2 as u64;
        let control = ASSIGNMENT_CONTROL_OVERHEAD_BYTES_V2 as u64;
        let join = header + control + MIN_JOIN_BODY;
        let receipt = header + ASSIGNMENT_METADATA_CONTROL_BYTES_V2 as u64;
        let close = header + control + 69;
        let max = 1 << 16;
        // The earlier Open and Join have both already posted admission.
        // They and the arriving Join still need a retention receipt.
        let open = admission_floor(join + 9, 2, 1, true, max).unwrap();
        assert_eq!(open, (9, 2 * join + 9 + 6 * receipt + close));
        assert_eq!(admission_floor(join + 9, 2, 1, false, max), Some((8, open.1 - close)));
        assert_eq!(admission_floor(join, 3, 0, false, max), Some((6, join + 5 * receipt)));
        assert!(admission_floor(join - 1, 2, 1, false, max).is_none());
        assert!(admission_floor(join, u64::MAX, 0, false, max).is_none());
        assert!(admission_floor(join, 1, u64::MAX, true, max).is_none());
    }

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
