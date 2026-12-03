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

/// Independent TB1 round identity for the pending SCHEDULE suite. The suite
/// and timing-plan IDs must be read from the authenticated pre-VSS plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScheduleRound {
    pub network: Hash64,
    pub suite: Hash64,
    pub generation: u64,
    pub round: u64,
    pub roster: Hash64,
    pub timing_plan: Hash64,
}

impl ScheduleRound {
    pub fn round_ref(&self) -> Hash64 {
        use sha3::{Digest, Sha3_512};
        Hash64::from_bytes(Sha3_512::new().chain_update(b"MISAKA/TB1/SCHEDULE/round/v1")
            .chain_update(self.network.as_byte_slice()).chain_update(self.suite.as_byte_slice())
            .chain_update(self.generation.to_be_bytes()).chain_update(self.round.to_be_bytes())
            .chain_update(self.roster.as_byte_slice()).chain_update(self.timing_plan.as_byte_slice())
            .finalize().into())
    }

    /// Read canonical acceptance positions from this instance (active or IBD
    /// staging). A Ready carried in a merge block counts at its accepting
    /// selected block, and a body entry without acceptance does not count.
    pub fn prepare_on_branch<'a>(
        &self, native: &dyn crate::api::ConsensusApi, parent: Hash64,
        roster: crate::palw_tb1::qualification::Tb1Roster<'a>, round_ref: &'a [u8; 64],
        resources: Hash64, dealers: &'a [usize], window: crate::palw_tb1::qualification::Tb1PublishedReadyWindow<'_>,
        max_span: u64, max_entries: usize, max_ready: usize,
    ) -> std::io::Result<crate::palw_tb1::qualification::Tb1Qualification<'a>> {
        use crate::palw_tb1::{qualification::{Tb1PreparationCut, Tb1Ready, Tb1Qualification}, ready_carrier};
        use std::io::{Error, ErrorKind};
        let invalid = |msg| Error::new(ErrorKind::InvalidData, msg);
        let after = window.after_blue_score;
        let deadline = window.deadline_blue_score;
        if round_ref != &self.round_ref().as_bytes() || roster.root().map_err(|_| invalid("invalid SCHEDULE roster"))? != self.roster.as_bytes()
            || after >= deadline || window.dealer_ends.iter().flatten().any(|end| end.position > after) {
            return Err(invalid("inconsistent SCHEDULE preparation inputs"));
        }
        let mut header = native.get_header(parent).map_err(Error::other)?;
        let observed_through = header.blue_score;
        if header.hash != parent || observed_through < deadline || observed_through - after > max_span {
            return Err(invalid("selected prefix does not cover bounded SCHEDULE Ready window"));
        }
        let mut records = Vec::new();
        let mut remaining = max_entries;
        while header.blue_score > after {
            if header.blue_score <= deadline {
                let acceptance = native.get_block_acceptance_data(header.hash).map_err(Error::other)?;
                for group in acceptance.iter().filter(|g| !g.accepted_transactions.is_empty()) {
                    remaining = remaining.checked_sub(group.accepted_transactions.len())
                        .ok_or_else(|| invalid("SCHEDULE Ready acceptance scan exceeds budget"))?;
                    let body = native.get_block(group.block_hash).map_err(Error::other)?;
                    if body.hash() != group.block_hash { return Err(invalid("SCHEDULE Ready body hash mismatch")); }
                    for entry in &group.accepted_transactions {
                        let tx = body.transactions.get(entry.index_within_block as usize)
                            .filter(|tx| tx.id() == entry.transaction_id)
                            .ok_or_else(|| invalid("SCHEDULE Ready acceptance differs from body"))?;
                        if tx.subnetwork_id != crate::subnets::SUBNETWORK_ID_PALW_LIFECYCLE { continue; }
                        if let Some(row) = ready_carrier::decode_ready(&tx.payload, header.blue_score)
                            && row.round_ref == round_ref {
                            if records.len() >= max_ready { return Err(invalid("SCHEDULE Ready rows exceed budget")); }
                            records.push((row.dealer_slot, row.holder_slot, row.position, row.end, row.signature.to_vec()));
                        }
                    }
                }
            }
            let prev = native.get_ghostdag_data(header.hash).map_err(Error::other)?.selected_parent;
            let prior = native.get_header(prev).map_err(Error::other)?;
            if prior.hash != prev || prior.blue_score >= header.blue_score { return Err(invalid("invalid SCHEDULE Ready ancestry")); }
            header = prior;
        }
        let ready: Vec<_> = records.iter().map(|(dealer, holder, position, end, signature)| Tb1Ready {
            round_ref, dealer_slot: *dealer, holder_slot: *holder, position: *position, end: *end, signature,
        }).collect();
        let cut = Tb1PreparationCut { round_ref, deadline_position: deadline, observed_through, dealer_ends: window.dealer_ends, ready: &ready };
        Tb1Qualification::resolve(roster, round_ref, resources.as_bytes(), dealers, &cut, max_ready, ready_carrier::READY_MESSAGE_BYTES)
            .map_err(|_| invalid("invalid selected SCHEDULE qualification"))
    }

}

impl ScheduleFreeze {
    fn tb1_round_ref(&self, suite: Hash64, timing_plan: Hash64) -> Hash64 {
        ScheduleRound { network: self.network, suite, generation: self.generation, round: self.round,
            roster: self.roster, timing_plan }.round_ref()
    }

    pub fn tb1_freeze_id(&self, round: Hash64, qualification: &[u8; 64], block: Hash64) -> Hash64 {
        use sha3::{Digest, Sha3_512};
        Hash64::from_bytes(Sha3_512::new().chain_update(b"MISAKA/TB1/SCHEDULE/freeze/v1")
            .chain_update(round.as_byte_slice()).chain_update(qualification).chain_update(block.as_byte_slice())
            .chain_update(borsh::to_vec(self).expect("fixed-width SCHEDULE freeze")).finalize().into())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScheduleSeed {
    bytes: [u8; 32],
    round: Hash64,
    qualification: [u8; 64],
    freeze_id: Hash64,
}

impl ScheduleSeed {
    /// The branch reader resolves qualification, timing and freeze before
    /// constructing the release set. This checks their consumer binding and
    /// verifies the certificate against that set's signed dealer shares.
    pub fn verify<'a, R: Ord + Copy>(
        freeze: &ScheduleFreeze, block: Hash64, suite: Hash64, timing_plan: Hash64,
        prepared: &crate::palw_tb1::qualification::Tb1Qualification<'a>,
        cut: &crate::palw_tb1::releases::Tb1ReleaseCut<'a>,
        releases: &std::collections::BTreeMap<R, crate::palw_tb1::releases::Tb1SignedRelease<'a, '_>>,
        max_records: usize, max_message_bytes: usize,
        certificate: &crate::palw_tb1::releases::Tb1BeaconCertificate<'_, R>,
    ) -> Result<Self, crate::palw_tb1::Tb1PolynomialError> {
        let round = freeze.tb1_round_ref(suite, timing_plan);
        let qualification = certificate.context.qual_root;
        let freeze_id = freeze.tb1_freeze_id(round, &qualification, block);
        if prepared.roster_root()? != freeze.roster.as_bytes() || certificate.context != cut.context
            || cut.context.round_ref != round.as_byte_slice() || cut.context.freeze_id != freeze_id.as_bytes() {
            return Err(crate::palw_tb1::Tb1PolynomialError::ReleaseContext);
        }
        let set = crate::palw_tb1::releases::Tb1ReleaseSet::new(cut, prepared, releases, max_records, max_message_bytes)?;
        let bytes = *set.verify_seed(certificate)?.as_bytes();
        Ok(Self { bytes, round, qualification, freeze_id })
    }

    pub fn for_freeze(&self, freeze: &ScheduleFreeze, block: Hash64) -> Option<&[u8; 32]> {
        (self.freeze_id == freeze.tb1_freeze_id(self.round, &self.qualification, block)).then_some(&self.bytes)
    }

    #[cfg(test)]
    pub(crate) fn fixture(freeze: &ScheduleFreeze, block: Hash64, bytes: [u8; 32]) -> Self {
        let round = freeze.tb1_round_ref(Hash64::default(), Hash64::default());
        let qualification = [0; 64];
        Self { bytes, round, qualification, freeze_id: freeze.tb1_freeze_id(round, &qualification, block) }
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
    pub seed: ScheduleSeed,
    pub allocation_root: Hash64,
    pub spend: ScheduledSpend,
}

#[derive(Debug)]
pub enum ScheduleSpendError<E> {
    Publication(E),
    Binding,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedule_preparation_round_is_known_before_credit_freeze() {
        let id = |byte| Hash64::from_bytes([byte; 64]);
        let round = ScheduleRound {
            network: id(1), suite: id(2), generation: 3, round: 4, roster: id(5), timing_plan: id(6),
        };
        assert_eq!(round.round_ref(), "86bb2004a2fe1a3b7502f647377c9451b9c341484e64aea9a61c16c14c9a9926d082391a7ee4a153d3526c4b08a1e42e30be8dfdfe6b0be88fc5fb8a8d3964fa".parse::<Hash64>().unwrap());
        assert_ne!(ScheduleRound { timing_plan: id(7), ..round }.round_ref(), round.round_ref());
    }
}
