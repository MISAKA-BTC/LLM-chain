//! Heap accounting for authenticated carrier receipts held in transition extras.
use super::{AcceptedCarrier, CertifiedUse, CreditHold, LookupError, ReservationChange};
use crate::palw_claim_admission_difficulty_v1::Cad1FlowVectorV1;
use crate::palw_native_resource_v1::{NativeCoverageV1, NativeHeapV1, native_enum, native_struct, native_tuple_struct};
use crate::palw_unified_carrier_and_eligibility_v1::{
    UnifiedCarrierKindV1, UnifiedCarrierV1,
    schedule::{NativeRateClockPolicy, ExecPurpose, ScheduleFreeze, SchedulePolicy, ScheduledSpend},
};

native_struct!(Cad1FlowVectorV1; deterministic_work, signature_checks, hash_bytes, parse_and_expand_bytes,
    wire_bytes, io_read_bytes, io_write_bytes, io_operations, control_operations, carrier_space);
native_enum!(NativeRateClockPolicy; SelectedParentTimestampV1 { origin_ms }, SelectedPrefixMonotonicV2 { origin_ms });
native_tuple_struct!(crate::palw_tb1::stage_capacity::Resources; axes);
native_struct!(crate::palw_unified_carrier_and_eligibility_v1::schedule::meter::CarrierMeter; block, byte, compute_mass, transient_mass, lifecycle);
native_struct!(SchedulePolicy; carrier_meter, rate_clock, history_blocks, history_bytes_per_block, activation_daa, generation, purpose_domain, allocation_policy, plan_anchor, max_plan_entries, schedule_partition, credit_lifetime_daa,
    permit_lifetime_slots, publication_lead_slots, exec_slot_mask, max_schedule_slots, max_reservation_changes, carrier_network, flow_cap);
native_struct!(ScheduleFreeze; network, carrier_network, policy_generation, generation, round, roster, purpose_domain,
    credit_set, reservation, allocation_policy, first_slot, end_slot_exclusive);
native_enum!(ExecPurpose; Transactions, Slice);
native_struct!(ScheduledSpend; work, producer, slot, schedule_id, signed_anchor, signed_round, permit_index, header, purpose);
native_struct!(CreditHold; freeze, freeze_block, purpose);
native_enum!(ReservationChange; Freeze { work, hold }, EligibleSlots { generation, round, reservation, slots }, Release { work, hold }, Cancel { work, hold }, CancelIssued { work });
native_enum!(UnifiedCarrierKindV1; RealAttempt, ExecCarrier, BaseBlock, Heartbeat, CourtOnlyCarrier, Tb1Control);
native_struct!(UnifiedCarrierV1; version, network_id, policy_generation, global_slot, carrier_kind, header_id,
    rate_clock_ms, payload_wire_bytes, payload_flow);
native_struct!(CertifiedUse; seed, round_ref, freeze_id, allocation_root, spend, hold, publication, certificate);
native_struct!(AcceptedCarrier; effective_turn, parent, block, carrier, changes, spend);
native_enum!(Result<AcceptedCarrier, LookupError>; Ok(carrier), Err(fault));

impl NativeHeapV1 for LookupError {
    fn native_heap_v1(&self, component: &str) -> NativeCoverageV1 {
        match self {
            Self::Invalid(_) => NativeCoverageV1::zero(), // Borrows a static diagnostic.
            Self::Local(fault) => fault.native_heap_v1(component),
        }
    }

    fn native_members_v1(&self) -> Option<u64> {
        match self {
            Self::Invalid(_) => Some(0),
            Self::Local(fault) => fault.native_members_v1(),
        }
    }
}
