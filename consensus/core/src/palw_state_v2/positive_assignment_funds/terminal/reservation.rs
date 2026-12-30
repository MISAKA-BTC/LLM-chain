//! Size the ordinary writer's separate closing and payment images before a
//! Case, a successor or a payment exists. These are byte counts only. No
//! signature, retained service proof or grant of storage is produced here.
use super::*;
use crate::palw_positive_assignment_material_v2::{AssignmentAdmissionMaterialV2, AssignmentTerminalEstimateV2};
use misaka_palw_positive_contract::assignment::control_material::ASSIGNMENT_CONTROL_BOUNDARY_BYTES_V2;

fn width(value: &impl borsh::BorshSerialize) -> Option<u64> {
    u64::try_from(borsh::object_length(value).ok()?).ok()
}

fn one_record(bytes: u64) -> Option<u64> {
    // The native DB stores each value with a u32 size. Do not truncate
    // the sum of independently addressable records to this width.
    (bytes != 0 && u32::try_from(bytes).is_ok()).then_some(bytes)
}

const FIXED_SERVICES: u32 = 2;

fn output_count(services: u32, poster: bool) -> Option<u32> {
    services.checked_add(1 + u32::from(poster))
}

#[derive(Clone, Copy)]
struct Widths {
    closure: u64,
    account: u64,
    service: u64,
    posted: u64,
    line: u64,
    output: u64,
}

impl Widths {
    /// All fixed fields use the storage codec, including the tags of
    /// options and the four-byte counts for every vector. Only the widths
    /// matter. No future case ID, worker approval or receipt is constructed.
    fn measure(id: AssignmentId, pin: AcceptedMaterial) -> Option<Self> {
        let origin = pin.origin;
        let d = pin.digest;
        let point = (origin.carrier_transaction, 0u32);
        let purpose = Purpose::PosterA;
        let legs = [[0u64; 5]; 4];
        let payment = (0u32, 0u64, 0u64);
        let head = (id, 0u64, d, origin, 0u64);
        let used = (id, d, d, origin, pin);
        let case_head = (d, 0u64, d, d, pin);
        let worker = (0u8, AssignmentSettlementLegV2::WorkerPayment, d, d, 0u64, pin);
        // Match record::Case with a realized Result and worker payout.
        let case = (used, case_head, ([0u64; 5], 0u32), (0u64, 0u64, false, 0u64, 0u64), (0u64, pin, pin), Some(worker));
        let window = (0u64, 0u64, 0u64);
        let closure = width(&(pin, head, Some(case), pin, window, Outcome::Success(d), 0u32))?;
        let account =
            width(&((purpose, d, point, point, d, d, pin, pin), legs, legs, 0u32, None::<metadata::RetentionFailure>, payment, 0u64))?;
        let service = width(&(point, 0u8, d, d, d, 0u64, pin, 0u64))?;
        // Unprovided retention replaces a service, never an extra slot.
        // The option tag is already counted above. Bound its payload by
        // the omitted service and paid flag even at maximum occupancy.
        let failure = metadata::RetentionFailure { manifest: d, finding: pin, position: 0 };
        if width(&failure)? > service.checked_add(width(&false)?)? {
            return None;
        }
        let posted = width(&((id, purpose, d, pin, pin, legs, legs), (pin, point, point, origin, payment, 0u32)))?
            .checked_add(ASSIGNMENT_CONTROL_BOUNDARY_BYTES_V2 as u64)?
            .checked_add(width(&0u64)?)?;
        let line = width(&(PalwSettlementLegV1::AssignmentRefund, d, d, 0u64, None::<Unit>, 0u64, 0u64))?;
        Some(Self { closure, account, service, posted, line, output: width(&(d, 0u64))? })
    }

    fn account(self, services: u32, poster: bool) -> Option<(u64, u64)> {
        // Fee, capital and surplus each have an independent refund marker.
        // On A the fourth marker is either a worker payment or its refund.
        // All refunds share one UTXO. Count every service as still payable.
        let lines = services.checked_add(3 + u32::from(poster))?;
        let outputs = output_count(services, poster)?;
        let output_bytes = self.output.checked_mul(u64::from(outputs))?;
        let service_bytes = self.service.checked_mul(u64::from(services))?;
        let frozen = self.account.checked_add(output_bytes)?.checked_add(service_bytes)?.checked_add(u64::from(services))?;
        let posted = self
            .posted
            .checked_add(output_bytes)?
            .checked_add(service_bytes)?
            .checked_add(self.line.checked_mul(u64::from(lines))?)?;
        Some((frozen, one_record(posted)?))
    }

    fn estimate(self, joins: u32, case_units: u32) -> Option<AssignmentTerminalEstimateV2> {
        // Admission and final retention are the only fixed services on A/J.
        let (a, poster_bytes) = self.account(FIXED_SERVICES, true)?;
        let (c, case_bytes) = self.account(case_units, false)?;
        let (j, join_bytes) = self.account(FIXED_SERVICES, false)?;
        let closure_bytes = one_record(self.closure.checked_add(a)?.checked_add(c)?.checked_add(j.checked_mul(u64::from(joins))?)?)?;
        let total_bytes = closure_bytes
            .checked_add(poster_bytes)?
            .checked_add(case_bytes)?
            .checked_add(join_bytes.checked_mul(u64::from(joins))?)?;
        Some(AssignmentTerminalEstimateV2 {
            accounts: joins.checked_add(2)?,
            case_units,
            closure_bytes,
            poster_bytes,
            case_bytes,
            join_bytes,
            total_bytes,
            // The DB staging path pins each original to test presence
            // and again to compare its literal bytes. Cold projection
            // can likewise reopen the posted checkpoint before comparison.
            replay_bytes: total_bytes.checked_mul(2)?,
        })
    }
}

fn limits(roles: u32, joins: u32, frames: u32, units: u64, responses: u64) -> Option<(u32, u32)> {
    // The original roles occupy three places. At least Open and one
    // BindResult (or Cancel/Expire) must fit the Assignment journal.
    let joins = joins.min(roles.checked_sub(3)?).min(frames.checked_sub(2)?);
    let units = u32::try_from(units.min(responses)).ok()?;
    Some((joins, units))
}

pub(super) fn estimate(id: AssignmentId, pin: AcceptedMaterial, joins: u32, units: u32) -> Option<AssignmentTerminalEstimateV2> {
    Widths::measure(id, pin)?.estimate(joins, units)
}

impl AssignmentAdmissionMaterialV2 {
    pub(super) fn terminal_image_caps(&self) -> Option<(u64, u64)> {
        let heap =
            self.custody.heap_bytes.min(self.assignment_policy.max_heap_bytes).min(self.native_preimages.physical.max_heap_bytes);
        let work = self.custody.replay_work.min(self.assignment_policy.max_replay_work);
        [heap, work].iter().all(|n| *n != 0 && *n != u64::MAX).then_some((heap, work))
    }

    /// Worst-case size for the current terminal record layout. The bound
    /// is based on the original policy and source inventory, never on the
    /// number of services still unpaid or the current live prover count.
    pub fn native_terminal_estimate_v2(&self) -> Option<AssignmentTerminalEstimateV2> {
        let p = &self.assignment_policy;
        let (joins, units) = limits(
            p.max_role_candidates,
            p.max_prover_joins,
            p.max_history_frames,
            self.source.units,
            self.native_preimages.source_policy.max_responses,
        )?;
        estimate(self.assignment, self.custody.reservation, joins, units)
    }

    pub(in super::super) fn terminal_reservation_v2(
        &self,
        reserved: u64,
        additional: super::super::successor::Addition,
    ) -> Option<AssignmentTerminalEstimateV2> {
        let plan = self.native_terminal_estimate_v2()?;
        if additional.retained_bytes > additional.reserved {
            return None;
        }
        let available = self.history_room_after_additions_v2(additional.reserved, additional.replay)?;
        plan.check_capacity(reserved, available).then_some(plan)
    }
}

impl AssignmentTerminalEstimateV2 {
    // Same immutable key and temporary (key, value) index as the native
    // terminal writer. These are local resources, never additional fees.
    pub const IMAGE_KEY_BYTES: usize = 66 + 64 + 4 + 4;

    pub fn image_put_bytes_v2(bytes: u64) -> Option<u64> {
        let length = |n: u64| u64::from((u64::BITS - n.leading_zeros()).div_ceil(7));
        let key = Self::IMAGE_KEY_BYTES as u64;
        one_record(bytes)?.checked_add(1 + length(key) + key + length(bytes))
    }

    /// Heap and work of the DB pass only. The caller supplies the actual
    /// total batch extent, or zero on a cold read. Two measurements, one
    /// encoding and two pinned reads are charged ahead of allocation.
    pub fn image_store_resources_v2(count: u64, bytes: u64, batch: u64) -> Option<(u64, u64)> {
        let stride = std::mem::size_of::<([u8; Self::IMAGE_KEY_BYTES], Vec<u8>)>() as u64;
        let index = count.checked_mul(stride)?;
        let index_work = index.checked_mul(2 + u64::from(count.checked_ilog2()?))?;
        let work = bytes.checked_mul(5)?.checked_add(index_work)?;
        let heap = bytes.checked_mul(2)?.checked_add(index)?.checked_add(batch)?;
        Some((heap, work))
    }

    pub(super) fn maximum_projection(&self) -> Option<u64> {
        use record::Closure;
        let joins = self.accounts.checked_sub(2)?;
        let account = |services: u32, poster| {
            let outputs = usize::try_from(output_count(services, poster)?).ok()?;
            let services = usize::try_from(services).ok()?;
            Closure::projection_account(services, services, outputs)
        };
        let a = account(FIXED_SERVICES, true)?;
        let c = account(self.case_units, false)?;
        let j = account(FIXED_SERVICES, false)?;
        Closure::projection_base(usize::try_from(self.accounts).ok()?)?
            .checked_add(a)?
            .checked_add(c)?
            .checked_add(j.checked_mul(u64::from(joins))?)
    }

    // Prospective capacity for all payments in one fresh image set. The
    // selected writer still charges its measured records, actual batch,
    // prior occupancy, delta scans and native inputs separately.
    fn maximum_images(&self) -> Option<(u64, u64)> {
        let joins = u64::from(self.accounts.checked_sub(2)?);
        let batch = Self::image_put_bytes_v2(self.closure_bytes)?
            .checked_add(Self::image_put_bytes_v2(self.poster_bytes)?)?
            .checked_add(Self::image_put_bytes_v2(self.case_bytes)?)?
            .checked_add(Self::image_put_bytes_v2(self.join_bytes)?.checked_mul(joins)?)?;
        let (heap, work) = Self::image_store_resources_v2(u64::from(self.accounts) + 1, self.total_bytes, batch)?;
        Some((heap.checked_add(self.maximum_projection()?)?, work.checked_add(self.total_bytes)?))
    }

    fn fits_images(&self, (heap, work): (u64, u64)) -> bool {
        self.maximum_images().is_some_and(|(need_heap, need_work)| need_heap <= heap && need_work <= work)
    }

    /// Native Open preflight. Additional retention and replay are the
    /// distinct, cumulative J allowances. Ordinary rows are counted once.
    /// A restore must compare the original custody separately and cannot
    /// use this preflight to shrink a previously committed journal.
    pub(crate) fn reserved_history(
        &self,
        material: &AssignmentAdmissionMaterialV2,
        first_record_bytes: u64,
        terminal_bytes: u64,
        added_retained: u64,
        added_replay: u64,
    ) -> Option<crate::palw_positive_assignment_funds_v2::AssignmentHistoryAllocationV2> {
        if terminal_bytes < self.total_bytes || terminal_bytes == u64::MAX || !self.fits_images(material.terminal_image_caps()?) {
            return None;
        }
        crate::palw_positive_assignment_funds_v2::assignment_history_allocation_v2(
            &material.assignment_policy,
            &material.native_preimages.physical,
            first_record_bytes,
            (terminal_bytes.checked_add(added_retained)?, self.replay_bytes.checked_add(added_replay)?),
        )
    }

    fn check_capacity(&self, reserved: u64, (physical, replay): (u64, u64)) -> bool {
        self.total_bytes <= reserved && reserved < u64::MAX && reserved <= physical && self.replay_bytes <= replay
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_positive_assignment_funds_v2::tentative_tests::journal_fixture;

    #[test]
    fn terminal_uses_original_role_history_and_source_bounds_before_any_payment() {
        assert_eq!(limits(3, 2, 10, 17, 12), Some((0, 12)));
        assert_eq!(limits(6, 2, 10, 7, 12), Some((2, 7)));
        assert_eq!(limits(6, 3, 3, 10, 12), Some((1, 10)));
        assert_eq!(limits(6, 3, 1, 10, 12), None);
        assert_eq!(limits(2, 1, 3, 1, 1), None);
    }

    #[test]
    fn terminal_reservation_requires_every_payment_even_when_the_live_set_is_smaller() {
        let (row, ..) = journal_fixture();
        let widths = Widths::measure(row.id(), row.reservation).unwrap();
        let plan = widths.estimate(2, 7).unwrap();
        let one = widths.estimate(1, 7).unwrap();
        let full = plan.total_bytes;
        assert_eq!(plan.accounts, 4);
        assert_eq!(full, plan.closure_bytes + plan.poster_bytes + plan.case_bytes + 2 * plan.join_bytes);
        assert_eq!(full - one.total_bytes, widths.account(2, false).unwrap().0 + plan.join_bytes);
        let available = (full, 2 * full);
        assert!(plan.check_capacity(full, available));
        assert!(!plan.check_capacity(full - 1, available));
        assert!(!plan.check_capacity(full, (full - 1, available.1)));
        assert!(!plan.check_capacity(full, (full, available.1 - 1)));
        assert!(!plan.check_capacity(one.total_bytes, available));
        assert!(!plan.check_capacity(u64::MAX, (u64::MAX, u64::MAX)));
    }

    #[test]
    fn maximum_terminal_images_reserve_the_projection_and_store_together_before_open() {
        let (row, ..) = journal_fixture();
        let plan = estimate(row.id(), row.reservation, 3, 17).unwrap();
        let (heap, work) = plan.maximum_images().unwrap();
        let images = u64::from(plan.accounts) + 1;
        assert_eq!(images, 6);
        let (cold_heap, cold_work) = AssignmentTerminalEstimateV2::image_store_resources_v2(images, plan.total_bytes, 0).unwrap();
        assert!(heap > cold_heap + plan.maximum_projection().unwrap() + plan.total_bytes);
        assert_eq!(work, cold_work + plan.total_bytes);
        assert!(work > 6 * plan.total_bytes);
        assert!(plan.fits_images((heap, work)));
        assert!(!plan.fits_images((heap - 1, work)));
        assert!(!plan.fits_images((heap, work - 1)));
        // Neither a larger replay allowance nor two currently pending
        // accounts can replace the final simultaneous image set.
        assert!(plan.check_capacity(plan.total_bytes, (plan.total_bytes, plan.replay_bytes)));
        let smaller = estimate(row.id(), row.reservation, 1, 17).unwrap();
        assert!(!plan.fits_images(smaller.maximum_images().unwrap()));
        assert!(!AssignmentTerminalEstimateV2 { accounts: 1, ..plan }.fits_images((heap, work)));
        assert!(!AssignmentTerminalEstimateV2 { total_bytes: u64::MAX, ..plan }.fits_images((heap, work)));
    }

    #[test]
    fn terminal_rejects_individual_value_or_count_overflow_without_materializing_lists() {
        let (row, ..) = journal_fixture();
        let widths = Widths::measure(row.id(), row.reservation).unwrap();
        assert_eq!(one_record(u64::from(u32::MAX)), Some(u64::from(u32::MAX)));
        assert_eq!(one_record(u64::from(u32::MAX) + 1), None);
        assert!(widths.estimate(u32::MAX, 1).is_none());
        assert!(widths.estimate(0, u32::MAX).is_none());
        assert!(Widths { output: u64::MAX, ..widths }.estimate(1, 1).is_none());
        // The payment and closure values each fit, but the aggregate
        // deliberately exceeds the u32 bound of an individual DB value.
        assert!(widths.estimate(1, 4_000_000).unwrap().total_bytes > u64::from(u32::MAX));
    }
}
