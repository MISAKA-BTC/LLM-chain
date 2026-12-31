//! Exact pre-EXEC terms and native candidate snapshot for the minimal pair.
//! The snapshot excludes its own commitment and the eventual Original; its
//! numerical rule is the already authorized job.gc2.rule, not a registration ID.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MinimalReviewJobTermsV1 {
    pub version: u16,
    pub policy: Hash64,
    pub candidate_snapshot: Hash64,
    pub snapshot_parent: Hash64,
    pub miner_bond: PalwBondKeyV2,
    pub original_deadline_ms: u64,
    pub original_deadline_daa: u64,
    pub role_fee_cap_sompi: [u64; 2],
    pub role_liability_sompi: [u64; 2],
    pub fee_input: crate::tx::TransactionOutpoint,
    pub fee_maximum_sompi: u64,
    pub fee_envelope: crate::palw_native_carriage_v22::NativeCarrierEnvelopeV22,
    pub fee_transaction_maximum_sompi: u64,
    pub role_fee_sompi: [u64; 2],
    pub replacement_fee_sompi: [u64; 2],
    /// Last accepting DAA whose actual fixed service payment enters reimbursement.
    pub fee_finalization_daa: u64,
}
impl MinimalReviewJobTermsV1 {
    /// Preparation may omit only the candidate commitment. All bounds remain
    /// fixed before the native candidate derivation and owner signatures.
    pub fn validate_draft(&self) -> io::Result<()> {
        if self.version != VERSION
            || [self.policy, self.snapshot_parent, self.miner_bond.0.transaction_id].contains(&Hash64::default())
            || self.original_deadline_ms == 0
            || self.original_deadline_ms == u64::MAX
            || self.original_deadline_daa == 0
            || self.original_deadline_daa == u64::MAX
            || self.fee_finalization_daa < self.original_deadline_daa
            || self.fee_finalization_daa == u64::MAX
            || self.role_fee_cap_sompi.contains(&0)
            || self.role_liability_sompi.contains(&0)
            || self.fee_input.transaction_id == Hash64::default()
            || self.fee_maximum_sompi == 0
            || self.fee_transaction_maximum_sompi == 0
            || self.role_fee_sompi.contains(&0)
            || self.fee_envelope.max_inputs != 1
            || self.fee_envelope.max_outputs != 2
            || self.fee_envelope.max_payload_bytes < super::fees::PAYLOAD_BYTES as u64
            || self.fee_envelope.max_sig_ops != 1
            || self.fee_envelope.max_signature_script_bytes == 0
            || self.fee_envelope.max_output_script_bytes == 0
            || (0..2).any(|i| self.role_fee_sompi[i] > self.role_fee_cap_sompi[i])
        {
            return Err(invalid("minimal review job has incomplete finite signed terms"));
        }
        Ok(())
    }
    pub fn validate(&self) -> io::Result<()> {
        self.validate_draft()?;
        if self.candidate_snapshot == Hash64::default() {
            return Err(invalid("minimal review job has no native candidate commitment"));
        }
        Ok(())
    }
    pub fn check_policy(&self, policy: &MinimalReviewPolicyV1) -> io::Result<()> {
        self.validate_draft()?;
        policy.validate().map_err(invalid)?;
        if self.policy != policy.id()
            || self.role_fee_cap_sompi != policy.role_fee_cap_sompi
            || self.role_liability_sompi != policy.role_liability_sompi
        {
            return Err(invalid("minimal review job changes profile funding or policy"));
        }
        if (0..2).any(|i| {
            self.replacement_fee_sompi[i] > policy.replacement_fee_cap_sompi[i]
                || policy.max_replacements > 0 && self.replacement_fee_sompi[i] == 0
        }) {
            return Err(invalid("replacement service price lacks explicit consent within the original caps"));
        }
        let initial = self.role_fee_sompi[0].checked_add(self.role_fee_sompi[1]);
        let replacements = self.replacement_fee_sompi[0]
            .checked_add(self.replacement_fee_sompi[1])
            .and_then(|n| n.checked_mul(u64::from(policy.max_replacements)));
        let carriers = u64::from(policy.max_replacements)
            .checked_add(1)
            .and_then(|n| n.checked_mul(2))
            .and_then(|n| n.checked_mul(self.fee_transaction_maximum_sompi));
        let required = initial
            .zip(replacements)
            .and_then(|(a, b)| a.checked_add(b))
            .zip(carriers)
            .and_then(|(a, b)| a.checked_add(b))
            .ok_or_else(|| invalid("review service and transaction fee budget overflows"))?;
        if self.fee_maximum_sompi < required {
            return Err(invalid("review fee source budget does not cover the full signed replacement envelope"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct MinimalCandidateSnapshotV1 {
    pub version: u16,
    pub network: Hash64,
    pub profile: Hash64,
    pub lease: Hash64,
    pub job_scope: Hash64,
    pub miner_signing_key: [u8; 2592],
    pub miner_owner_key: [u8; 2592],
    pub model: Hash64,
    pub execution_contract: Hash64,
    pub policy: MinimalReviewPolicyV1,
    pub parent: PalwBlockContextV2,
    pub miner_bond: PalwBondKeyV2,
    pub miner_operator: Hash64,
    pub miner_control_group: Hash64,
    pub original_deadline_ms: u64,
    pub original_deadline_daa: u64,
    pub candidates: Vec<MinimalCandidateV1>,
}
impl MinimalCandidateSnapshotV1 {
    pub fn id(&self) -> Hash64 {
        digest(b"MISAKA/PALW/MinimalGC2/native-candidate-snapshot/v1", self)
    }
    pub fn commitment(&self) -> Hash64 {
        candidate_commitment(
            self.policy.id(),
            self.original_deadline_ms,
            self.original_deadline_daa,
            self.miner_control_group,
            &self.candidates,
        )
    }
    pub fn validate(&self) -> io::Result<()> {
        self.policy.validate().map_err(invalid)?;
        if self.version != VERSION
            || [
                self.network,
                self.profile,
                self.lease,
                self.job_scope,
                self.model,
                self.execution_contract,
                self.parent.block,
                self.miner_bond.0.transaction_id,
                self.miner_operator,
                self.miner_control_group,
            ]
            .contains(&Hash64::default())
            || self.original_deadline_daa <= self.parent.daa_score
            || self.original_deadline_daa == u64::MAX
            || self.original_deadline_ms == 0
            || self.original_deadline_ms == u64::MAX
            || self.miner_signing_key == [0; 2592]
            || self.miner_owner_key == [0; 2592]
            || self.candidates.len() < 2
            || self.candidates.len() > usize::from(self.policy.max_candidates)
            || self.candidates.windows(2).any(|c| c[0].panel_id >= c[1].panel_id)
        {
            return Err(invalid("invalid finite native pre-EXEC candidate snapshot"));
        }
        let mut operators = std::collections::BTreeSet::new();
        let mut controls = std::collections::BTreeSet::new();
        let mut bonds = std::collections::BTreeSet::new();
        let mut keys = std::collections::BTreeSet::new();
        for c in &self.candidates {
            c.validate()?;
            if c.model != self.model
                || c.execution_contract != self.execution_contract
                || c.role_mask != 3
                || c.operator_id == self.miner_operator
                || c.control_group == self.miner_control_group
                || c.responsibility_source == self.miner_bond
                || c.signing_key == self.miner_signing_key
                || c.signing_key == self.miner_owner_key
                || !operators.insert(c.operator_id)
                || !controls.insert(c.control_group)
                || !bonds.insert(c.responsibility_source)
                || !keys.insert(&c.signing_key)
                || (0..2).any(|i| {
                    c.liability_sompi[i] < self.policy.role_liability_sompi[i]
                        || c.fee_cap_sompi[i] < self.policy.role_fee_cap_sompi[i].max(self.policy.replacement_fee_cap_sompi[i])
                })
            {
                return Err(invalid("native candidates repeat control or lack the signed common dual-role capability"));
            }
        }
        Ok(())
    }
}
crate::palw_native_resource_v1::native_struct!(MinimalReviewJobTermsV1;version,policy,candidate_snapshot,snapshot_parent,miner_bond,original_deadline_ms,original_deadline_daa,role_fee_cap_sompi,role_liability_sompi,fee_input,fee_maximum_sompi,fee_envelope,fee_transaction_maximum_sompi,role_fee_sompi,replacement_fee_sompi,fee_finalization_daa);
crate::palw_native_resource_v1::wire::wire_struct!(MinimalReviewJobTermsV1;u16,Hash64,Hash64,Hash64,PalwBondKeyV2,u64,u64,[u64;2],[u64;2],crate::tx::TransactionOutpoint,u64,crate::palw_native_carriage_v22::NativeCarrierEnvelopeV22,u64,[u64;2],[u64;2],u64);
crate::palw_native_resource_v1::native_struct!(MinimalCandidateSnapshotV1;version,network,profile,lease,job_scope,miner_signing_key,miner_owner_key,model,execution_contract,policy,parent,miner_bond,miner_operator,miner_control_group,original_deadline_ms,original_deadline_daa,candidates);
crate::palw_native_resource_v1::wire::wire_struct!(MinimalCandidateSnapshotV1;u16,Hash64,Hash64,Hash64,Hash64,[u8;2592],[u8;2592],Hash64,Hash64,MinimalReviewPolicyV1,PalwBlockContextV2,PalwBondKeyV2,Hash64,Hash64,u64,u64,Vec<MinimalCandidateV1>);
