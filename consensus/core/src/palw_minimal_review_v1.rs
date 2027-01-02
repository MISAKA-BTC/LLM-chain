//! Independently assigned full G14 and Gate C replays for minimal-GC2 work.
//! Signed results carry responsibility; they grant neither Final nor credit.
use crate::palw_native_resource_v1::{NativeCoverageV1, NativeHeapV1};
use crate::{
    Hash64,
    palw_canonical_ccu_v1::{CanonicalJobSourceV1, VerifiedCanonicalJobWorkV1, WorkAccountingBindingV1},
    palw_state_v2::{PalwBlockContextV2, PalwBondKeyV2},
};
use borsh::{BorshDeserialize, BorshSerialize};
use sha3::{Digest, Sha3_512};
use std::io;
pub const VERSION: u16 = 2;
pub const CANDIDATES_TAG: &[u8; 8] = b"MNRCAN02";
pub const APPROVAL_TAG: &[u8; 8] = b"MNRAPR02";
pub const MAX_CANDIDATES: usize = 64;
pub const APPROVAL_SIGNATURE_BYTES: usize = crate::mldsa87_primitives::MLDSA87_SIGNATURE_LEN;
pub const MAX_APPROVAL_BYTES: usize = 4096 + APPROVAL_SIGNATURE_BYTES;
pub fn invalid(s: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s)
}
pub fn digest<T: BorshSerialize>(domain: &[u8], value: &T) -> Hash64 {
    Hash64::from_bytes(
        Sha3_512::new().chain_update(domain).chain_update(borsh::to_vec(value).expect("bounded minimal review")).finalize().into(),
    )
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize, serde::Serialize, serde::Deserialize)]
pub enum ReviewRoleV1 {
    G14,
    GateC,
}
impl ReviewRoleV1 {
    pub fn index(self) -> usize {
        match self {
            Self::G14 => 0,
            Self::GateC => 1,
        }
    }
    pub fn domain(self) -> &'static [u8] {
        match self {
            Self::G14 => b"MISAKA/PALW/MinimalGC2/G14/full-replay-ccu/v2",
            Self::GateC => b"MISAKA/PALW/MinimalGC2/GateC/full-replay-ccu/v2",
        }
    }
}
/// Prospective policy preimage; no deployment preset supplies these choices.
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MinimalReviewPolicyV1 {
    pub version: u16,
    pub clock_policy: Hash64,
    pub operator_boundary_policy: Hash64,
    pub candidate_rules: Hash64,
    pub max_candidates: u16,
    pub max_active_reviews: u32,
    pub max_registered_operators: u32,
    pub max_operator_registrations: u32,
    pub randomness: crate::palw_minimal_randomness_v1::ReviewRandomnessPolicyV1,
    pub supply: supply::MinimalSupplyPolicyV1,
    pub max_replacements: u16,
    pub response_timeout_ms: u64,
    pub role_liability_sompi: [u64; 2],
    pub role_fee_cap_sompi: [u64; 2],
    pub replacement_fee_cap_sompi: [u64; 2],
    pub max_retained_bytes: u64,
}
impl MinimalReviewPolicyV1 {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.version != VERSION
            || self.clock_policy == Hash64::default()
            || self.operator_boundary_policy != operator::boundary_policy_id()
            || self.candidate_rules != hash_order_rule_id()
            || self.max_candidates < 2
            || usize::from(self.max_candidates) > MAX_CANDIDATES
            || self.max_active_reviews == 0
            || self.max_registered_operators < 3
            || self.max_operator_registrations < self.max_registered_operators
            || self.max_replacements >= self.max_candidates
            || self.response_timeout_ms == 0
            || self.role_liability_sompi.contains(&0)
            || self.role_fee_cap_sompi.contains(&0)
            || self.max_retained_bytes == 0
            || self.max_retained_bytes == u64::MAX
        {
            return Err("minimal review requires finite explicit clock/operator/replacement/funding terms");
        }
        self.randomness.validate()?;
        self.supply.validate()?;
        for i in 0..2 {
            self.replacement_fee_cap_sompi[i]
                .checked_mul(u64::from(self.max_replacements))
                .and_then(|n| n.checked_add(self.role_fee_cap_sompi[i]))
                .ok_or("minimal review fees overflow")?;
        }
        Ok(())
    }
    pub fn id(&self) -> Hash64 {
        digest(b"MISAKA/PALW/MinimalGC2/review-policy/v1", self)
    }
}
/// Bound to an actual naturally winning Original admission. This is not a
/// per-cycle winner selection and does not replace the fixed Ticket target.
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct SelectedMinimalWorkV1 {
    pub version: u16,
    pub network: Hash64,
    pub profile: Hash64,
    pub original_admission: Hash64,
    pub claim: Hash64,
    pub original_block: Hash64,
    pub registration_id: Hash64,
    pub model: Hash64,
    pub review_policy: Hash64,
    pub review_candidates: Hash64,
    pub work_key: Hash64,
    pub execution_contract: Hash64,
    pub four_roots: [Hash64; 4],
    pub result_commitment: Hash64,
    pub miner_operator: Hash64,
    pub work: WorkAccountingBindingV1,
    pub accepted: PalwBlockContextV2,
}
impl SelectedMinimalWorkV1 {
    pub fn accounting_source(&self) -> CanonicalJobSourceV1 {
        CanonicalJobSourceV1 {
            network: self.network,
            profile: self.profile,
            registration_id: self.registration_id,
            claim: self.claim,
            work_key: self.work_key,
            original_block: self.original_block,
            execution_contract: self.execution_contract,
            model: self.model,
            four_roots: self.four_roots,
        }
    }
    pub fn validate(&self) -> io::Result<()> {
        if self.version != VERSION
            || [
                self.network,
                self.profile,
                self.original_admission,
                self.claim,
                self.original_block,
                self.registration_id,
                self.model,
                self.review_policy,
                self.review_candidates,
                self.work_key,
                self.execution_contract,
                self.result_commitment,
                self.miner_operator,
                self.accepted.block,
            ]
            .contains(&Hash64::default())
            || self.four_roots.contains(&Hash64::default())
            || [self.work.model_version, self.work.meter, self.work.work_profile, self.work.facts].contains(&Hash64::default())
            || self.work.ccu == 0
            || self.work.ccu > self.work.job_max
        {
            return Err(invalid("minimal review lacks native Original/work-accounting identity"));
        }
        Ok(())
    }
    pub fn id(&self) -> Hash64 {
        digest(b"MISAKA/PALW/MinimalGC2/admitted-work-ccu/v2", self)
    }
}
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct MinimalCandidateV1 {
    pub panel_id: Hash64,
    pub operator_id: Hash64,
    pub control_group: Hash64,
    pub signing_key: [u8; 2592],
    pub payout_payload: Hash64,
    pub model: Hash64,
    pub execution_contract: Hash64,
    pub ability_commitment: Hash64,
    pub responsibility_source: PalwBondKeyV2,
    pub role_mask: u8,
    pub liability_sompi: [u64; 2],
    pub fee_cap_sompi: [u64; 2],
}
impl MinimalCandidateV1 {
    pub fn id(&self) -> Hash64 {
        digest(b"MISAKA/PALW/MinimalGC2/candidate/v1", self)
    }
    pub fn validate(&self) -> io::Result<()> {
        if [
            self.panel_id,
            self.operator_id,
            self.control_group,
            self.payout_payload,
            self.model,
            self.execution_contract,
            self.ability_commitment,
        ]
        .contains(&Hash64::default())
            || self.signing_key == [0; 2592]
            || self.role_mask == 0
            || self.role_mask > 3
        {
            return Err(invalid("invalid minimal replay candidate"));
        }
        for role in [ReviewRoleV1::G14, ReviewRoleV1::GateC] {
            if self.role_mask & (1 << role.index()) != 0
                && (self.liability_sompi[role.index()] == 0 || self.fee_cap_sompi[role.index()] == 0)
            {
                return Err(invalid("candidate lacks role liability or fee cap"));
            }
        }
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct MinimalCandidateSetV1 {
    pub version: u16,
    pub source: SelectedMinimalWorkV1,
    pub policy: MinimalReviewPolicyV1,
    pub frozen_at: PalwBlockContextV2,
    pub original_deadline_ms: u64,
    pub original_deadline_daa: u64,
    pub miner_control_group: Hash64,
    pub candidates: Vec<MinimalCandidateV1>,
}
impl MinimalCandidateSetV1 {
    pub fn validate(&self) -> io::Result<()> {
        self.source.validate()?;
        self.policy.validate().map_err(invalid)?;
        if self.version != VERSION
            || self.policy.id() != self.source.review_policy
            || self.frozen_at.block == Hash64::default()
            || self.frozen_at.blue_score <= self.source.accepted.blue_score
            || self.frozen_at.daa_score < self.source.accepted.daa_score
            || self.original_deadline_daa <= self.frozen_at.daa_score
            || self.original_deadline_daa == u64::MAX
            || self.original_deadline_ms == 0
            || self.original_deadline_ms == u64::MAX
            || self.miner_control_group == Hash64::default()
            || self.candidates.len() < 2
            || self.candidates.len() > usize::from(self.policy.max_candidates)
            || self.candidates.windows(2).any(|r| r[0].panel_id >= r[1].panel_id)
        {
            return Err(invalid("candidate set is not a finite canonical prior freeze"));
        }
        if self.commitment() != self.source.review_candidates {
            return Err(invalid("candidate set changes the original signed commitment"));
        }
        let mut operators = std::collections::BTreeSet::new();
        let mut controls = std::collections::BTreeSet::new();
        let mut sources = std::collections::BTreeSet::new();
        let mut signing_keys = std::collections::BTreeSet::new();
        for c in &self.candidates {
            c.validate()?;
            if !operators.insert(c.operator_id)
                || !controls.insert(c.control_group)
                || !sources.insert(c.responsibility_source)
                || !signing_keys.insert(&c.signing_key)
            {
                return Err(invalid("candidate aliases repeat an operator, control group, signing key or funding source"));
            }
            if c.model != self.source.model
                || c.execution_contract != self.source.execution_contract
                || c.operator_id == self.source.miner_operator
                || c.control_group == self.miner_control_group
            {
                return Err(invalid("candidate is not independent of the original Miner"));
            }
        }
        Ok(())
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
    pub fn id(&self) -> Hash64 {
        digest(b"MISAKA/PALW/MinimalGC2/frozen-candidates/v1", self)
    }
}
pub fn candidate_commitment(
    policy: Hash64,
    deadline_ms: u64,
    deadline_daa: u64,
    miner_control: Hash64,
    candidates: &[MinimalCandidateV1],
) -> Hash64 {
    digest(b"MISAKA/PALW/MinimalGC2/prior-candidates/v1", &(policy, deadline_ms, deadline_daa, miner_control, candidates))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct MinimalRandomnessV1 {
    pub version: u16,
    pub role: ReviewRoleV1,
    pub candidate_set: Hash64,
    pub round: Hash64,
    pub certificate: Hash64,
    pub commitment: Hash64,
    pub seed: [u8; 32],
    pub accepted: PalwBlockContextV2,
}
/// This prospective rule must be explicitly selected by the signed policy.
pub fn hash_order_rule_id() -> Hash64 {
    digest(b"MISAKA/PALW/MinimalGC2/candidate-order-rule/v1", &1u16)
}
pub fn candidate_order(
    set: &MinimalCandidateSetV1,
    random: &MinimalRandomnessV1,
    excluded_control: Option<Hash64>,
) -> io::Result<Vec<Hash64>> {
    set.validate()?;
    let set_id = set.id();
    if set.policy.candidate_rules != hash_order_rule_id()
        || random.version != VERSION
        || random.candidate_set != set_id
        || random.accepted.blue_score <= set.frozen_at.blue_score
        || random.accepted.daa_score < set.frozen_at.daa_score
        || [random.round, random.certificate, random.commitment, random.accepted.block].contains(&Hash64::default())
    {
        return Err(invalid("randomness is not independently published after the fixed set"));
    }
    let mut ranked: Vec<_> = set
        .candidates
        .iter()
        .filter(|c| c.role_mask & (1 << random.role.index()) != 0 && Some(c.control_group) != excluded_control)
        .map(|c| {
            (
                digest(
                    b"MISAKA/PALW/MinimalGC2/candidate-rank/v1",
                    &(set_id, set.source.original_admission, random.role, random.round, random.seed, c.panel_id),
                ),
                c.panel_id,
            )
        })
        .collect();
    ranked.sort_unstable();
    Ok(ranked.into_iter().map(|(_, id)| id).collect())
}
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct MinimalAllocationV1 {
    pub version: u16,
    pub claim: Hash64,
    pub original_admission: Hash64,
    pub role: ReviewRoleV1,
    pub candidate_set: Hash64,
    pub randomness: MinimalRandomnessV1,
    pub ordered_candidates: Vec<Hash64>,
    pub position: u16,
    pub original_deadline_ms: u64,
    pub original_deadline_daa: u64,
    pub accepted: PalwBlockContextV2,
    pub liability_lot: u64,
    pub responsibility_source: PalwBondKeyV2,
}
impl MinimalAllocationV1 {
    pub fn id(&self) -> Hash64 {
        digest(b"MISAKA/PALW/MinimalGC2/allocation/v1", self)
    }
    pub fn selected(&self) -> Option<Hash64> {
        self.ordered_candidates.get(usize::from(self.position)).copied()
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub enum ReplayVerdictV1 {
    Matches,
    Mismatch,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct MinimalReplayApprovalV1 {
    pub version: u16,
    pub network: Hash64,
    pub registration_id: Hash64,
    pub model: Hash64,
    pub work: WorkAccountingBindingV1,
    pub profile: Hash64,
    pub original_admission: Hash64,
    pub claim: Hash64,
    pub original_block: Hash64,
    pub work_key: Hash64,
    pub execution_contract: Hash64,
    pub four_roots: [Hash64; 4],
    pub result_commitment: Hash64,
    pub role: ReviewRoleV1,
    pub allocation: Hash64,
    pub panel_id: Hash64,
    pub operator_id: Hash64,
    pub selected_position: u16,
    pub verdict: ReplayVerdictV1,
}
impl MinimalReplayApprovalV1 {
    pub fn id(&self) -> Hash64 {
        digest(b"MISAKA/PALW/MinimalGC2/replay-approval-ccu/v2", self)
    }
    pub fn matches_source(&self, source: &SelectedMinimalWorkV1) -> bool {
        self.version == VERSION
            && self.network == source.network
            && self.registration_id == source.registration_id
            && self.model == source.model
            && self.work == source.work
            && self.profile == source.profile
            && self.original_admission == source.original_admission
            && self.claim == source.claim
            && self.original_block == source.original_block
            && self.work_key == source.work_key
            && self.execution_contract == source.execution_contract
            && self.four_roots == source.four_roots
            && self.result_commitment == source.result_commitment
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct MinimalProvisionalApprovalV1 {
    pub version: u16,
    pub network: Hash64,
    pub registration_id: Hash64,
    pub model: Hash64,
    pub work: WorkAccountingBindingV1,
    pub profile: Hash64,
    pub original_admission: Hash64,
    pub claim: Hash64,
    pub original_block: Hash64,
    pub work_key: Hash64,
    pub execution_contract: Hash64,
    pub four_roots: [Hash64; 4],
    pub result_commitment: Hash64,
    pub operators: [Hash64; 3],
    pub allocations: [Hash64; 2],
    pub approval_ids: [Hash64; 2],
    pub accepted: PalwBlockContextV2,
}
impl MinimalProvisionalApprovalV1 {
    pub fn id(&self) -> Hash64 {
        digest(b"MISAKA/PALW/MinimalGC2/provisional-approval-ccu/v2", self)
    }
}
pub fn approval_message(row: &MinimalReplayApprovalV1) -> Vec<u8> {
    [APPROVAL_TAG.as_slice(), &borsh::to_vec(row).expect("fixed minimal approval")].concat()
}
pub fn decode_approval(payload: &[u8]) -> io::Result<(MinimalReplayApprovalV1, &[u8; APPROVAL_SIGNATURE_BYTES])> {
    if payload.len() > MAX_APPROVAL_BYTES {
        return Err(invalid("minimal approval exceeds fixed wire bound"));
    }
    let body = payload.strip_prefix(APPROVAL_TAG).ok_or_else(|| invalid("wrong minimal approval domain"))?;
    let n = body.len().checked_sub(APPROVAL_SIGNATURE_BYTES).ok_or_else(|| invalid("short minimal approval"))?;
    let row: MinimalReplayApprovalV1 = borsh::from_slice(&body[..n])?;
    if row.version != VERSION {
        return Err(invalid("unknown minimal approval version"));
    }
    Ok((row, body[n..].try_into().expect("fixed signature tail")))
}
pub fn verify_approval(payload: &[u8], key: &[u8; 2592]) -> io::Result<MinimalReplayApprovalV1> {
    use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
    let (row, signature) = decode_approval(payload)?;
    // Only an actual reopening inside the selected fold spends this
    // additional allowance. Admission reserves the source independently.
    crate::pq_accounts::auth_limits::rechecks::minimal::approval(row.role)?;
    if !crate::palw_tb1::signatures::verify(
        &MLDSA87VerificationKey::new(*key),
        signature,
        &payload[..payload.len() - APPROVAL_SIGNATURE_BYTES],
        row.role.domain(),
    ) {
        return Err(invalid("minimal replay signature or role domain differs"));
    }
    Ok(row)
}

crate::palw_native_resource_v1::native_struct!(SelectedMinimalWorkV1;version,network,profile,original_admission,claim,original_block,
    registration_id,model,review_policy,review_candidates,work_key,execution_contract,four_roots,result_commitment,miner_operator,work,accepted);
crate::palw_native_resource_v1::wire::wire_struct!(SelectedMinimalWorkV1;u16,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,
    Hash64,Hash64,Hash64,Hash64,[Hash64;4],Hash64,Hash64,WorkAccountingBindingV1,PalwBlockContextV2);
crate::palw_native_resource_v1::native_struct!(MinimalProvisionalApprovalV1;version,network,registration_id,model,work,profile,original_admission,claim,original_block,
    work_key,execution_contract,four_roots,result_commitment,operators,allocations,approval_ids,accepted);
crate::palw_native_resource_v1::wire::wire_struct!(MinimalProvisionalApprovalV1;u16,Hash64,Hash64,Hash64,WorkAccountingBindingV1,Hash64,Hash64,Hash64,Hash64,Hash64,
    Hash64,[Hash64;4],Hash64,[Hash64;3],[Hash64;2],[Hash64;2],PalwBlockContextV2);

crate::palw_native_resource_v1::native_enum!(ReviewRoleV1;G14,GateC);
crate::palw_native_resource_v1::native_enum!(ReplayVerdictV1;Matches,Mismatch);
macro_rules! small_review_enum {
    ($ty:ty) => {
        impl crate::palw_native_resource_v1::NativeWireScanV1 for $ty {
            fn scan_native_wire_v1<R: io::Read>(
                reader: &mut crate::palw_native_resource_v1::NativeWireReaderV1<R>,
            ) -> io::Result<crate::palw_native_resource_v1::NativeWireShapeV1> {
                reader.step()?;
                match reader.byte()? {
                    0 | 1 => Ok(Default::default()),
                    _ => Err(invalid("unknown minimal review enum")),
                }
            }
        }
    };
}
small_review_enum!(ReviewRoleV1);
small_review_enum!(ReplayVerdictV1);
crate::palw_native_resource_v1::native_struct!(MinimalReviewPolicyV1;version,clock_policy,operator_boundary_policy,candidate_rules,
    max_candidates,max_active_reviews,max_registered_operators,max_operator_registrations,randomness,supply,max_replacements,response_timeout_ms,role_liability_sompi,role_fee_cap_sompi,
    replacement_fee_cap_sompi,max_retained_bytes);
crate::palw_native_resource_v1::wire::wire_struct!(MinimalReviewPolicyV1;u16,Hash64,Hash64,Hash64,u16,u32,u32,u32,crate::palw_minimal_randomness_v1::ReviewRandomnessPolicyV1,supply::MinimalSupplyPolicyV1,u16,u64,[u64;2],[u64;2],[u64;2],u64);
crate::palw_native_resource_v1::native_struct!(MinimalCandidateV1;panel_id,operator_id,control_group,signing_key,payout_payload,model,
    execution_contract,ability_commitment,responsibility_source,role_mask,liability_sompi,fee_cap_sompi);
crate::palw_native_resource_v1::wire::wire_struct!(MinimalCandidateV1;Hash64,Hash64,Hash64,[u8;2592],Hash64,Hash64,Hash64,Hash64,
    PalwBondKeyV2,u8,[u64;2],[u64;2]);
crate::palw_native_resource_v1::native_struct!(MinimalCandidateSetV1;version,source,policy,frozen_at,original_deadline_ms,
    original_deadline_daa,miner_control_group,candidates);
crate::palw_native_resource_v1::wire::wire_struct!(MinimalCandidateSetV1;u16,SelectedMinimalWorkV1,MinimalReviewPolicyV1,
    PalwBlockContextV2,u64,u64,Hash64,Vec<MinimalCandidateV1>);
crate::palw_native_resource_v1::native_struct!(MinimalRandomnessV1;version,role,candidate_set,round,certificate,commitment,seed,accepted);
crate::palw_native_resource_v1::wire::wire_struct!(MinimalRandomnessV1;u16,ReviewRoleV1,Hash64,Hash64,Hash64,Hash64,[u8;32],PalwBlockContextV2);
crate::palw_native_resource_v1::native_struct!(MinimalAllocationV1;version,claim,original_admission,role,candidate_set,randomness,
    ordered_candidates,position,original_deadline_ms,original_deadline_daa,accepted,liability_lot,responsibility_source);
crate::palw_native_resource_v1::wire::wire_struct!(MinimalAllocationV1;u16,Hash64,Hash64,ReviewRoleV1,Hash64,MinimalRandomnessV1,
    Vec<Hash64>,u16,u64,u64,PalwBlockContextV2,u64,PalwBondKeyV2);
crate::palw_native_resource_v1::native_struct!(MinimalReplayApprovalV1;version,network,registration_id,model,work,profile,original_admission,claim,original_block,work_key,
    execution_contract,four_roots,result_commitment,role,allocation,panel_id,operator_id,selected_position,verdict);
crate::palw_native_resource_v1::wire::wire_struct!(MinimalReplayApprovalV1;u16,Hash64,Hash64,Hash64,WorkAccountingBindingV1,Hash64,Hash64,Hash64,Hash64,Hash64,Hash64,
    [Hash64;4],Hash64,ReviewRoleV1,Hash64,Hash64,Hash64,u16,ReplayVerdictV1);

/// Check the two complete signed statements against already authenticated
/// sources, a checked Node CCU result and assignments. This pure calculation is NOT a native issuer:
/// callers must separately prove native Original admission, both randomness
/// certificates, operator-control identities and each actually reserved lot.
pub fn calculate_provisional_approval(
    set: &MinimalCandidateSetV1,
    allocations: &[MinimalAllocationV1; 2],
    signed: [&[u8]; 2],
    accepted: PalwBlockContextV2,
    clock_ms: u64,
    checked_work: &VerifiedCanonicalJobWorkV1,
) -> io::Result<MinimalProvisionalApprovalV1> {
    if set.source.work != checked_work.binding() || set.source.accounting_source().id() != checked_work.source_scope() {
        return Err(invalid("Original work facts or CCU differ from the Node's checked meter result"));
    }
    reconstruct_replay_receipt(set, allocations, signed, accepted, clock_ms)
}

/// Reconstruct a historical receipt from its exact signed pair. This is only
/// a consistency check on retained evidence. Issuance still requires the
/// Node's verified meter result and the selected native authority.
pub(crate) fn reconstruct_replay_receipt(
    set: &MinimalCandidateSetV1,
    allocations: &[MinimalAllocationV1; 2],
    signed: [&[u8]; 2],
    accepted: PalwBlockContextV2,
    clock_ms: u64,
) -> io::Result<MinimalProvisionalApprovalV1> {
    set.validate()?;
    if accepted.block == Hash64::default() || clock_ms >= set.original_deadline_ms || accepted.daa_score > set.original_deadline_daa {
        return Err(invalid("dual replay missed its unchanged original deadline"));
    }
    let mut operators = [set.source.miner_operator, Hash64::default(), Hash64::default()];
    let mut controls = [set.miner_control_group, Hash64::default(), Hash64::default()];
    let mut ids = [Hash64::default(); 2];
    for (i, role) in [ReviewRoleV1::G14, ReviewRoleV1::GateC].into_iter().enumerate() {
        let a = &allocations[i];
        let c = set
            .candidates
            .iter()
            .find(|c| Some(c.panel_id) == a.selected())
            .ok_or_else(|| invalid("selected replay candidate is absent"))?;
        if a.version != VERSION
            || a.claim != set.source.claim
            || a.original_admission != set.source.original_admission
            || a.role != role
            || a.randomness.role != role
            || a.candidate_set != set.id()
            || a.ordered_candidates != candidate_order(set, &a.randomness, (role == ReviewRoleV1::GateC).then_some(controls[1]))?
            || a.position > set.policy.max_replacements
            || a.original_deadline_ms != set.original_deadline_ms
            || a.original_deadline_daa != set.original_deadline_daa
            || a.responsibility_source != c.responsibility_source
            || a.accepted.block == Hash64::default()
            || a.accepted.blue_score <= a.randomness.accepted.blue_score
            || a.accepted.daa_score < a.randomness.accepted.daa_score
            || accepted.blue_score <= a.accepted.blue_score
            || accepted.daa_score < a.accepted.daa_score
            || c.liability_sompi[i] < set.policy.role_liability_sompi[i]
            || c.fee_cap_sompi[i]
                < if a.position == 0 { set.policy.role_fee_cap_sompi[i] } else { set.policy.replacement_fee_cap_sompi[i] }
        {
            return Err(invalid("replay assignment changed its source, role, order, funds or deadline"));
        }
        let row = verify_approval(signed[i], &c.signing_key)?;
        if !row.matches_source(&set.source)
            || row.verdict != ReplayVerdictV1::Matches
            || row.role != role
            || row.allocation != a.id()
            || row.panel_id != c.panel_id
            || row.operator_id != c.operator_id
            || row.selected_position != a.position
        {
            return Err(invalid("replay does not approve the exact selected Original result"));
        }
        operators[i + 1] = c.operator_id;
        controls[i + 1] = c.control_group;
        ids[i] = row.id();
    }
    let g = &allocations[0].randomness;
    let c = &allocations[1].randomness;
    if g.round == c.round
        || g.certificate == c.certificate
        || g.commitment == c.commitment
        || operators[0] == operators[1]
        || operators[0] == operators[2]
        || operators[1] == operators[2]
        || controls[0] == controls[1]
        || controls[0] == controls[2]
        || controls[1] == controls[2]
    {
        return Err(invalid("Miner, G14 and Gate C are not independently assigned"));
    }
    let source = &set.source;
    Ok(MinimalProvisionalApprovalV1 {
        version: VERSION,
        network: source.network,
        registration_id: source.registration_id,
        model: source.model,
        work: source.work,
        profile: source.profile,
        original_admission: source.original_admission,
        claim: source.claim,
        original_block: source.original_block,
        work_key: source.work_key,
        execution_contract: source.execution_contract,
        four_roots: source.four_roots,
        result_commitment: source.result_commitment,
        operators,
        allocations: [allocations[0].id(), allocations[1].id()],
        approval_ids: ids,
        accepted,
    })
}

/// Necessary immutable-scope checks for a replacement. Eligibility of the
/// departure/timeout evidence and the newly funded lot are native concerns;
/// this function cannot authorize a replacement or charge any money.
pub fn check_replacement_scope(
    policy: &MinimalReviewPolicyV1,
    prior: &MinimalAllocationV1,
    next: &MinimalAllocationV1,
) -> io::Result<()> {
    policy.validate().map_err(invalid)?;
    if prior.position >= next.position
        || next.position > policy.max_replacements
        || next.selected().is_none()
        || next.accepted.block == Hash64::default()
        || next.accepted.blue_score <= prior.accepted.blue_score
        || next.accepted.daa_score < prior.accepted.daa_score
        || next.accepted.daa_score > prior.original_deadline_daa
    {
        return Err(invalid("replacement does not advance within the bounded original candidate order"));
    }
    let mut permitted = prior.clone();
    permitted.position = next.position;
    permitted.responsibility_source = next.responsibility_source;
    permitted.liability_lot = next.liability_lot;
    permitted.accepted = next.accepted;
    if permitted != *next {
        return Err(invalid("replacement changed the original work, randomness, order or deadline"));
    }
    Ok(())
}
pub mod fees;
pub mod job;
pub mod operator;
pub mod supply;
pub use job::{MinimalCandidateSnapshotV1, MinimalReviewJobTermsV1};
pub mod court;
pub mod miner;
#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) fn test_candidate_fixture(
    keys: [[u8; 2592]; 2],
) -> (MinimalCandidateSetV1, [MinimalAllocationV1; 2], VerifiedCanonicalJobWorkV1) {
    tests::fixture(keys)
}
