//! Original finite worker and payer policy codecs shared by CLI and runtime.
//! Field order, JSON spelling and signing domains are retained byte for byte.
use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_consensus_core::{Hash64, config::params::Params, tx::TransactionOutpoint};
use kaspa_hashes::Hash;
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, io, path::PathBuf};
pub mod continuation;
pub const OPERATION_DOMAIN: &[u8] = b"MISAKA/autonomous-operation-policy/v1";
pub const MINIMAL_PAYMENT_DOMAIN: &[u8] = b"MISAKA/autonomous-minimal-review-payment-policy/v2";
pub const WORKER_DOMAIN: &[u8] = b"MISAKA/autonomous-worker-policy/v1";
pub const REVIEW_WORKER_DOMAIN: &[u8] = b"MISAKA/autonomous-minimal-review-worker-policy/v2";
pub const OWNER_WORKER_DOMAIN: &[u8] = b"MISAKA/autonomous-minimal-owner-worker-policy/v2";
const OPERATION_MAX_ACTIONS: usize = 131072;
const PAYMENT_MAX_ACTIONS: usize = 4096;
const WORKER_MAX_DUTIES: usize = 4096;
const WORKER_WIRE_BYTES: u64 = (4 + 2 * 64 + crate::tb1_exposure::gc2_panel_vote::SignedPanelVoteV2::BYTES) as u64;
fn invalid(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

#[derive(Clone, Debug, Deserialize, Serialize, BorshDeserialize, BorshSerialize)]
#[serde(deny_unknown_fields)]
pub struct AutonomousOperationPolicyV1 {
    pub version: u16,
    pub network: Hash64,
    pub genesis: Hash64,
    pub consensus_params: Hash,
    pub consensus_schedule: Hash,
    pub gc2_profile: Option<Hash64>,
    /// Pin an adopted future FastFinal profile before its activation boundary.
    pub fast_final_profile: Option<Hash64>,
    pub payer: Hash64,
    pub change_recipient: Hash64,
    /// Digest of the complete ordered, finite common-fees plan.
    pub fee_plan: Hash64,
    pub not_before_daa: u64,
    pub expires_daa: u64,
    pub drain_until_daa: u64,
    pub maximum_actions: u32,
    pub maximum_fee_per_action_sompi: u64,
    pub maximum_total_fees_sompi: u64,
    /// Conservative lifetime bound; a local observer cannot release it.
    pub maximum_reserved_input_sompi: u64,
    pub maximum_signed_bytes: u64,
    pub maximum_retry_bytes: u64,
    pub authorized_sources: Vec<TransactionOutpoint>,
    /// Separate, opt-in authority for actual new native service payouts.
    #[serde(default)]
    pub service_income: Option<ServiceIncomeAuthorityV1>,
    #[serde(default)]
    pub confirmed_change: Option<ConfirmedChangeAuthorityV1>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, BorshDeserialize, BorshSerialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceIncomeAuthorityV1 {
    pub from_block: Hash64,
    pub maximum_outputs: u32,
    pub maximum_sompi: u64,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, BorshDeserialize, BorshSerialize)]
#[serde(deny_unknown_fields)]
pub struct ConfirmedChangeAuthorityV1 {
    pub maximum_depth: u32,
    pub maximum_outputs: u32,
    pub maximum_total_sompi: u64,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SignedAutonomousOperationPolicyV1 {
    pub terms: AutonomousOperationPolicyV1,
    pub verification_key_hex: String,
    pub signature_hex: String,
}

impl AutonomousOperationPolicyV1 {
    pub fn validate(&self) -> io::Result<()> {
        if self.version != 1
            || self.payer != self.change_recipient
            || self.not_before_daa >= self.expires_daa
            || self.expires_daa > self.drain_until_daa
            || self.drain_until_daa == u64::MAX
            || self.maximum_actions == 0
            || self.maximum_actions as usize > OPERATION_MAX_ACTIONS
            || self.maximum_fee_per_action_sompi == 0
            || self.maximum_fee_per_action_sompi > self.maximum_total_fees_sompi
            || self.maximum_total_fees_sompi > self.maximum_reserved_input_sompi
            || self.maximum_signed_bytes == 0
            || self.maximum_signed_bytes.checked_mul(5).is_none_or(|bytes| bytes > self.maximum_retry_bytes)
            || (self.authorized_sources.is_empty() && self.service_income.is_none())
            || self.authorized_sources.len() > OPERATION_MAX_ACTIONS
            || self.service_income.is_some_and(|income| {
                income.from_block == Hash64::default()
                    || income.maximum_outputs == 0
                    || income.maximum_outputs as usize > OPERATION_MAX_ACTIONS
                    || income.maximum_sompi == 0
                    || self.gc2_profile.is_none()
            })
            || self.confirmed_change.is_some_and(|change| {
                change.maximum_depth == 0
                    || change.maximum_depth as usize > OPERATION_MAX_ACTIONS
                    || change.maximum_outputs == 0
                    || change.maximum_outputs as usize > OPERATION_MAX_ACTIONS
                    || change.maximum_total_sompi == 0
            })
        {
            return Err(invalid("autonomous operation policy has invalid finite limits"));
        }
        let mut sources = HashSet::new();
        if self.authorized_sources.iter().any(|point| !sources.insert(*point)) {
            return Err(invalid("autonomous operation policy repeats a source"));
        }
        Ok(())
    }

    pub fn check_params(&self, params: &kaspa_consensus_core::config::params::Params) -> io::Result<()> {
        let network = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
            params.net.to_string().as_bytes(),
            Some(params.genesis.hash),
        );
        if (self.network, self.genesis, self.consensus_params, self.consensus_schedule, self.gc2_profile, self.fast_final_profile)
            != (
                network,
                params.genesis.hash,
                params.consensus_params_id(),
                params.consensus_schedule_id(),
                params.isolated_gc2_profile().map(|profile| profile.id()),
                params.palw_fast_final600.map(|profile| profile.id()),
            )
        {
            return Err(invalid("UnknownProfile: autonomous authority differs from the configured native contracts"));
        }
        Ok(())
    }
}

#[derive(serde::Deserialize, serde::Serialize, BorshDeserialize, BorshSerialize)]
#[serde(deny_unknown_fields)]
pub struct MinimalPaymentTermsV2 {
    pub version: u16,
    pub genesis: Hash64,
    pub network: Hash64,
    pub consensus_params: kaspa_hashes::Hash,
    pub consensus_schedule: kaspa_hashes::Hash,
    pub profile: Hash64,
    pub payer: Hash64,
    pub fee_plan: Hash64,
    pub leases: Vec<Hash64>,
    pub not_before_daa: u64,
    pub expires_daa: u64,
    pub drain_until_daa: u64,
    pub maximum_actions: u32,
    pub maximum_fee_per_action_sompi: u64,
    pub maximum_total_fees_sompi: u64,
    pub maximum_service_sompi: u64,
    pub maximum_reserved_input_sompi: u64,
    pub maximum_signed_bytes: u64,
    pub maximum_retry_bytes: u64,
}
#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct SignedMinimalPaymentPolicyV2 {
    pub terms: MinimalPaymentTermsV2,
    pub verification_key_hex: String,
    pub signature_hex: String,
}

impl MinimalPaymentTermsV2 {
    pub fn check(&self) -> io::Result<()> {
        if self.version != 2
            || self.genesis == Hash64::default()
            || self.network == Hash64::default()
            || self.profile == Hash64::default()
            || self.payer == Hash64::default()
            || self.fee_plan == Hash64::default()
            || self.leases.is_empty()
            || self.leases.len() > 512
            || self.leases.iter().enumerate().any(|(i, id)| *id == Hash64::default() || self.leases[..i].contains(id))
            || self.not_before_daa >= self.expires_daa
            || self.expires_daa > self.drain_until_daa
            || self.drain_until_daa == u64::MAX
            || self.maximum_actions == 0
            || self.maximum_actions as usize > PAYMENT_MAX_ACTIONS
            || self.maximum_fee_per_action_sompi == 0
            || self.maximum_fee_per_action_sompi > self.maximum_total_fees_sompi
            || self.maximum_service_sompi == 0
            || self
                .maximum_service_sompi
                .checked_add(self.maximum_total_fees_sompi)
                .is_none_or(|n| n >= self.maximum_reserved_input_sompi)
            || self.maximum_signed_bytes == 0
            || self.maximum_signed_bytes.checked_mul(5).is_none_or(|n| n > self.maximum_retry_bytes)
        {
            return Err(invalid("minimal payment authority lacks exact finite leases, money, clock or byte limits"));
        }
        Ok(())
    }
    pub fn params(&self, p: &Params) -> io::Result<()> {
        self.check()?;
        let network =
            kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(p.net.to_string().as_bytes(), Some(p.genesis.hash));
        if self.genesis != p.genesis.hash
            || self.network != network
            || self.consensus_params != p.consensus_params_id()
            || self.consensus_schedule != p.consensus_schedule_id()
            || p.palw_fast_final600.is_none_or(|f| f.id() != self.profile)
        {
            return Err(invalid("minimal payment authority changes adopted native profile"));
        }
        Ok(())
    }
}

#[derive(Clone, serde::Deserialize, serde::Serialize, BorshDeserialize, BorshSerialize)]
#[serde(deny_unknown_fields)]
pub struct WorkerPolicyTermsV1 {
    pub version: u16,
    pub network: Hash64,
    pub genesis: Hash64,
    pub consensus_params: Hash,
    pub consensus_schedule: Hash,
    pub gc2_profile: Hash64,
    pub fast_final_profile: Option<Hash64>,
    pub worker: Hash64,
    pub worker_configuration: Hash64,
    pub not_before_daa: u64,
    pub expires_daa: u64,
    pub drain_until_daa: u64,
    pub maximum_duties: u32,
    pub maximum_signed_bytes: u64,
    pub maximum_retry_bytes: u64,
}
#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct SignedWorkerPolicyV1 {
    pub terms: WorkerPolicyTermsV1,
    pub verification_key_hex: String,
    pub signature_hex: String,
}

impl WorkerPolicyTermsV1 {
    pub fn wire_bytes(&self) -> u64 {
        if self.version == 3 {
            self.maximum_signed_bytes.checked_div(u64::from(self.maximum_duties)).unwrap_or(0)
        } else if self.version == 2 {
            (8 + kaspa_consensus_core::palw_minimal_review_v1::MAX_APPROVAL_BYTES) as u64
        } else {
            WORKER_WIRE_BYTES
        }
    }
    pub fn check(&self, params: &Params) -> io::Result<()> {
        let network = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
            params.net.to_string().as_bytes(),
            Some(params.genesis.hash),
        );
        if !matches!(self.version, 1 | 2 | 3)
            || self.version >= 2 && self.fast_final_profile.is_none()
            || self.version == 3
                && params.palw_fast_final600.and_then(|p| p.meter).is_none_or(|m| {
                    self.wire_bytes()
                        < u64::from(m.max_facts_bytes) + kaspa_consensus_core::palw_minimal_review_v1::MAX_APPROVAL_BYTES as u64 + 20
                })
            || self.network != network
            || self.genesis != params.genesis.hash
            || self.consensus_params != params.consensus_params_id()
            || self.consensus_schedule != params.consensus_schedule_id()
            || Some(self.gc2_profile) != params.isolated_gc2_profile().map(|p| p.id())
            || self.fast_final_profile != params.palw_fast_final600.map(|p| p.id())
            || self.worker == Hash64::default()
            || self.worker_configuration == Hash64::default()
            || self.not_before_daa >= self.expires_daa
            || self.expires_daa > self.drain_until_daa
            || self.drain_until_daa == u64::MAX
            || self.maximum_duties == 0
            || self.maximum_duties as usize > WORKER_MAX_DUTIES
            || self.maximum_signed_bytes < self.wire_bytes()
            || self.maximum_signed_bytes.checked_mul(20).is_none_or(|n| n > self.maximum_retry_bytes)
        {
            return Err(invalid("worker authority has a different profile, principal, finite clock or byte budget"));
        }
        Ok(())
    }
}

#[derive(serde::Deserialize, serde::Serialize, borsh::BorshSerialize, borsh::BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct CommonFeePlanV1 {
    pub genesis: Hash64,
    pub maximum_fee_sompi: u64,
    pub entries: Vec<CommonFeeEntryV1>,
}

#[derive(PartialEq, Eq, serde::Deserialize, serde::Serialize, borsh::BorshSerialize, borsh::BorshDeserialize)]
#[serde(deny_unknown_fields)]
pub struct CommonFeeEntryV1 {
    pub assignment: Hash64,
    pub packet: String,
    pub outpoint: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManagedArchivePairV1 {
    pub directory: PathBuf,
    pub backup: PathBuf,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManagedArchivePlanV1 {
    pub version: u16,
    pub genesis: Hash64,
    pub maximum_total_claims: u32,
    pub maximum_live_claims: u32,
    pub maximum_payload_bytes_per_claim: u64,
    pub pairs: Vec<ManagedArchivePairV1>,
}

impl WorkerPolicyTermsV1 {
    /// Structural signer review without replacing the runtime native check.
    pub fn validate_limits(&self) -> io::Result<()> {
        if !matches!(self.version, 1 | 2 | 3)
            || self.version >= 2 && self.fast_final_profile.is_none()
            || [self.network, self.genesis, self.gc2_profile, self.worker, self.worker_configuration].contains(&Hash64::default())
            || self.not_before_daa >= self.expires_daa
            || self.expires_daa > self.drain_until_daa
            || self.drain_until_daa == u64::MAX
            || self.maximum_duties == 0
            || self.maximum_duties as usize > WORKER_MAX_DUTIES
            || self.maximum_signed_bytes < self.wire_bytes()
            || self.maximum_signed_bytes.checked_mul(20).is_none_or(|n| n > self.maximum_retry_bytes)
        {
            return Err(invalid("worker authority lacks finite clock, principal or signing limits"));
        }
        Ok(())
    }
    pub fn domain(&self) -> io::Result<&'static [u8]> {
        match self.version {
            1 => Ok(WORKER_DOMAIN),
            2 => Ok(REVIEW_WORKER_DOMAIN),
            3 => Ok(OWNER_WORKER_DOMAIN),
            _ => Err(invalid("unknown worker signing policy version")),
        }
    }
}
/// The same named reservation purposes consumed by the ordinary holder.
pub fn is_gc2_fee_packet(name: &str) -> bool {
    matches!(
        name,
        "gc2-preparation.packet" | "gc2-close.packet" | "gc2-consent.packet" | "gc2-batch.packet" | "gc2-certificate.packet"
    ) || name.starts_with("gc2-vss-")
        || name.starts_with("gc2-ready-")
}

impl CommonFeePlanV1 {
    pub fn validate(&self) -> io::Result<()> {
        if self.genesis == Hash64::default()
            || self.maximum_fee_sompi == 0
            || self.entries.is_empty()
            || self.entries.len() > OPERATION_MAX_ACTIONS
            || serde_json::to_vec(self)?.len() > 1024 * 1024
        {
            return Err(invalid("invalid bounded common fee plan"));
        }
        let mut packets = HashSet::new();
        let mut inputs = HashSet::new();
        for entry in &self.entries {
            if entry.packet.is_empty()
                || entry.packet.len() > 255
                || !entry.packet.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'.')
                || !packets.insert((entry.assignment, entry.packet.as_str()))
            {
                return Err(invalid("common fee plan repeats or omits an exact packet scope"));
            }
            if entry.packet == super::duty_keys::ISOLATED_SPLIT_FEE_TOKEN {
                if entry.assignment == Hash64::default() || entry.outpoint != "ordinary-policy" || self.entries.len() != 1 {
                    return Err(invalid("split ROLE requires a dedicated isolated mandate"));
                }
                continue;
            }
            match entry.outpoint.as_str() {
                "ordinary-policy" => {
                    if entry.assignment == Hash64::default()
                        || !matches!(
                            entry.packet.as_str(),
                            "fast-cycle-resident.packet"
                                | "resident-job-v2.packet"
                                | "resident-cycle-lease-v1.packet"
                                | "minimal-randomness-resident-v2.packet"
                                | "minimal-review-resident-v2.packet"
                                | "minimal-miner-resident-v2.packet"
                                | "resident-mining-group-v2.packet"
                                | "resident-role-publication-v1.packet"
                        )
                    {
                        return Err(invalid("unknown or empty resident fee authority"));
                    }
                }
                "service-income" if !is_gc2_fee_packet(&entry.packet) => (),
                "gc2-reservation" if is_gc2_fee_packet(&entry.packet) => (),
                "service-income" | "gc2-reservation" => {
                    return Err(invalid("common fee reservation differs from its named service purpose"));
                }
                _ => {
                    let (tx, index) = entry.outpoint.split_once(':').ok_or_else(|| invalid("invalid named fee source"))?;
                    let transaction_id: Hash64 = tx.parse().map_err(|_| invalid("invalid fee transaction id"))?;
                    let index: u32 = index.parse().map_err(|_| invalid("invalid fee output index"))?;
                    if !inputs.insert(TransactionOutpoint { transaction_id, index })
                        || kaspa_consensus_core::config::drill::palw_t12_public_genesis_txid_v1(&transaction_id)
                    {
                        return Err(invalid("common fee plan repeats or names an ineligible source"));
                    }
                }
            }
        }
        Ok(())
    }
    pub fn id(&self) -> io::Result<Hash64> {
        self.validate()?;
        let bytes = borsh::to_vec(self)?;
        Ok(Hash64::from_bytes(*blake2b_simd::blake2b(&[b"MISAKA/autonomous-fee-plan/v1".as_slice(), &bytes].concat()).as_array()))
    }
}
impl ManagedArchivePlanV1 {
    /// Native release proofs and the actual filesystem are still checked by
    /// the resident archive controller before any material may be reclaimed.
    pub fn validate(&self) -> io::Result<()> {
        if self.version != 1
            || self.genesis == Hash64::default()
            || self.maximum_total_claims == 0
            || self.maximum_total_claims > 4096
            || self.maximum_live_claims == 0
            || self.maximum_live_claims > 128
            || self.maximum_live_claims > self.maximum_total_claims
            || self.maximum_payload_bytes_per_claim == 0
            || self.pairs.is_empty()
            || self.pairs.len() > 8
        {
            return Err(invalid("invalid finite managed Court archive authority"));
        }
        let mut paths = HashSet::new();
        for pair in &self.pairs {
            for path in [&pair.directory, &pair.backup] {
                if path.as_os_str().is_empty() || !paths.insert(path) {
                    return Err(invalid("managed archive roots overlap or are empty"));
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod common_fee_plan_tests {
    use super::*;
    fn plan(packet: &str, source: &str) -> CommonFeePlanV1 {
        CommonFeePlanV1 {
            genesis: Hash64::from_u64_word(1),
            maximum_fee_sompi: 100,
            entries: vec![CommonFeeEntryV1 { assignment: Hash64::from_u64_word(2), packet: packet.into(), outpoint: source.into() }],
        }
    }
    #[test]
    fn old_gc2_reservation_prefix_remains_valid_in_extended_common_fee_plan() {
        let mut initial = plan("gc2-preparation.packet", "gc2-reservation");
        let old = plan("gc2-preparation.packet", "gc2-reservation").entries;
        initial.entries.push(CommonFeeEntryV1 {
            assignment: Hash64::from_u64_word(3),
            packet: "resident-job-v2.packet".into(),
            outpoint: "ordinary-policy".into(),
        });
        assert!(initial.entries.starts_with(&old));
        assert!(initial.validate().is_ok());
        assert!(initial.id().is_ok());
        assert!(plan("gc2-ready-0.packet", "gc2-reservation").validate().is_ok());
    }
    #[test]
    fn isolated_split_is_explicit_and_cannot_mix_with_other_services() {
        let token = super::super::duty_keys::ISOLATED_SPLIT_FEE_TOKEN;
        let mut split = plan(token, "ordinary-policy");
        let old = plan("resident-role-publication-v1.packet", "ordinary-policy");
        assert_ne!(split.id().unwrap(), old.id().unwrap());
        assert!(plan(token, "service-income").validate().is_err());
        split.entries.extend(old.entries);
        assert!(split.validate().is_err());
    }

    #[test]
    fn native_role_publication_requires_its_exact_new_payer_plan_scope() {
        let mut next = plan("resident-role-publication-v1.packet", "ordinary-policy");
        next.validate().unwrap();
        assert_ne!(next.id().unwrap(), plan("resident-cycle-lease-v1.packet", "ordinary-policy").id().unwrap());
        assert_ne!(next.id().unwrap(), plan("fast-cycle-resident.packet", "ordinary-policy").id().unwrap());
        next.entries[0].assignment = Hash64::default();
        assert!(next.validate().is_err());
        assert!(plan("resident-role-publication-v1.packet", "gc2-reservation").validate().is_err());
        assert!(plan("resident-role-publication-v2.packet", "ordinary-policy").validate().is_err());
    }
    #[test]
    fn fee_plan_rejects_reservation_purpose_changes_and_unnamed_resident_authority() {
        for (packet, source) in [
            ("gc2-preparation.packet", "service-income"),
            ("ready.packet", "gc2-reservation"),
            ("arbitrary.packet", "ordinary-policy"),
            ("../ready.packet", "service-income"),
        ] {
            assert!(plan(packet, source).validate().is_err(), "{packet}: {source}");
        }
        assert!(plan("ready.packet", "service-income").validate().is_ok());
    }
}
