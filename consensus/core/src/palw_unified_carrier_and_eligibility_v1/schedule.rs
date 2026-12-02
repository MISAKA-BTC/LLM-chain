//! Consumer boundary for RFC-0006 §6.2 and RFC-0014 §3. These are native
//! verification inputs. The TB1 suite owns the wire codec and publication gate.
use crate::palw_claim_admission_difficulty_v1::Cad1FlowVectorV1;
use serde::{Deserialize, Serialize};
use crate::{Hash64, palw_state_v2::PalwBondKeyV2};

/// Shipped only with an adopted common carrier profile. A winner profile
/// can operate independently while the schedule suite is pending.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SchedulePolicy {
    pub activation_daa: u64,
    pub generation: u64,
    pub purpose_domain: Hash64,
    pub allocation_policy: Hash64,
    pub credit_lifetime_daa: u64,
    pub permit_lifetime_slots: u64,
    pub publication_lead_slots: u64,
    pub max_schedule_slots: u64,
    pub max_reservation_changes: u32,
    pub carrier_network: [u8; 32],
    pub flow_cap: Cad1FlowVectorV1,
}

/// The canonical freeze, completed before publication of the independent secret.
#[derive(Clone, Debug, PartialEq, Eq, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub struct ScheduleFreeze {
    pub network: Hash64,
    pub carrier_network: [u8; 32],
    pub policy_generation: u64,
    pub generation: u64,
    pub round: u64,
    pub roster: Hash64,
    pub purpose_domain: Hash64,
    pub credit_set: Hash64,
    pub reservation: Hash64,
    pub allocation_policy: Hash64,
    pub first_slot: u64,
    pub end_slot_exclusive: u64,
}

impl ScheduleFreeze {
    /// RFC-0014 §3. Bind the authenticated allocation to the frozen inputs.
    /// Different subsets certifying the same seed must produce the same ID.
    pub fn schedule_id(&self, freeze_block: Hash64, seed: &[u8; 32], allocation_root: Hash64) -> Hash64 {
        use sha3::{Digest, Sha3_512};
        let freeze = borsh::to_vec(self).expect("fixed-width SCHEDULE freeze");
        Hash64::from_bytes(Sha3_512::new().chain_update(b"MISAKA/PALW/SCHEDULE/id/v1")
            .chain_update(freeze).chain_update(freeze_block.as_byte_slice())
            .chain_update(seed).chain_update(allocation_root.as_byte_slice()).finalize().into())
    }
}

/// Identifies the exact signed consumer and use of a frozen credit.
#[derive(Clone, Debug, PartialEq, Eq, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub struct ScheduledSpend {
    pub work: Hash64,
    pub producer: PalwBondKeyV2,
    pub slot: u64,
    pub schedule_id: Hash64,
    pub signed_anchor: Hash64,
    pub signed_round: u64,
    pub permit_index: u16,
    pub header: [u8; 32],
    pub purpose: ExecPurpose,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub enum ExecPurpose { Transactions, Slice }

/// Slots read from the authenticated freeze and publication carriers on the selected branch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PublicationTiming {
    pub freeze_signed_slot: u64,
    pub publication_signed_slot: u64,
    pub publication_clock_slot: u64,
}

impl PublicationTiming {
    pub fn admits(self, first_slot: u64, lead: u64) -> bool {
        self.freeze_signed_slot < self.publication_signed_slot
            && self.publication_signed_slot < first_slot
            && self.publication_signed_slot <= self.publication_clock_slot
            && self.publication_clock_slot.checked_add(lead).is_some_and(|earliest| earliest <= first_slot)
    }
}

/// Implemented by the common TB1 provider using its own certificate type.
/// The implementation must authenticate purpose and roster at the freeze,
/// verify publication in both the signed anchor and accepting selected-parent history,
/// verify the unique schedule ID at the signed coordinates and recompute the assigned
/// spend under the committed allocation policy. An unavailable historical
/// opening must propagate as an error, including during IBD.
pub trait ScheduleAuthority {
    type Publication;
    type Error;
    /// Authenticate the publication and derive the sole TX permit (if any) from
    /// its frozen allocation at the producer's signed template anchor.
    fn verify_assignment(
        &self, parent: Hash64, anchor: Hash64, round: u64, certificate_block: Hash64,
        publication: &Self::Publication, policy: &SchedulePolicy,
    ) -> Result<Option<crate::palw_state_v2::exec_carrier::PlannedPermit>, Self::Error>;
    fn verify_spend(
        &self, selected_parent: Hash64, certificate_block: Hash64,
        publication: &Self::Publication, spend: &ScheduledSpend,
    ) -> Result<VerifiedScheduleSpend, Self::Error>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedScheduleSpend {
    pub timing: PublicationTiming,
    pub schedule_id: Hash64,
    pub freeze: ScheduleFreeze,
    pub selected_parent: Hash64,
    pub certificate_block: Hash64,
    pub freeze_block: Hash64,
    pub certificate_id: Hash64,
    pub seed: [u8; 32],
    pub allocation_root: Hash64,
    pub spend: ScheduledSpend,
}

#[derive(Debug)]
pub enum ScheduleSpendError<E> {
    Publication(E),
    Binding,
}
