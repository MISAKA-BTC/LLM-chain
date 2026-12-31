//! Private RFC-0053 control preflight. The caller supplies the selected-prefix
//! row, the native carrier position and the fee remaining after senior charges.
//! A successful preflight has no ledger or coinbase effect on its own.
use super::*;

crate::palw_native_resource_v1::native_struct!(Receipt; state, operation);
crate::palw_native_resource_v1::native_struct!(FundedControl; predecessor, receipt, charge, collectible, quorum_evidence);
use crate::{subnets::SUBNETWORK_ID_PALW_LIFECYCLE, tx::ValidatedTransaction};
use libcrux_ml_dsa::ml_dsa_87::{self, MLDSA87Signature, MLDSA87VerificationKey};
use sha3::{Digest, Sha3_512};

const TAG: &[u8; 8] = b"MBPAUS01";
pub const RESUME_DOMAIN: &[u8] = b"MISAKA/private/model-burn-resume/v1";

#[derive(Clone, Copy, Debug, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub struct Control {
    pub network: Hash64,
    pub policy: Hash64,
    pub intent: ModelPauseIntentV1,
    pub predecessor: Hash64,
    pub burn: u64,
    pub maximum_burn: u64,
    pub deadline_exclusive: u64,
}

impl Control {
    pub fn payload(&self, registrant_signature: &[u8]) -> Vec<u8> {
        let mut payload = TAG.to_vec();
        borsh::to_writer(&mut payload, self).expect("fixed model pause control");
        payload.extend_from_slice(registrant_signature);
        payload
    }

    /// Resolve a prospective quorum resume against the same rooted control and
    /// funded fee policy used by the acceptance path.
    pub fn bft_resume_terms(
        &self,
        state: &PalwChainStateV2,
        params: &crate::config::params::Params,
    ) -> Option<(crate::palw_tb1::mad2_authority::AdmissionAuthorityReceipt, Hash64)> {
        let point = state.last_point()?;
        let profile = state.model_governance_profile_at(params, point.daa_score)?;
        let burn_policy = profile.burn_policy()?;
        let authority = state.mad2_admission_authority()?;
        let expected_network =
            crate::palw_attempt_v2::palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
        let previous = state.model_burn_receipt(self.intent.class)?;
        if self.intent.action != ModelPauseActionV1::Resume
            || !previous.paused()
            || self.network != expected_network
            || self.policy != authority.policy
            || self.predecessor != previous.operation
            || self.intent.expected_generation != previous.generation()
            || self.intent.artifact_root != state.class(&self.intent.class)?.artifact_root
            || point.daa_score >= self.deadline_exclusive
            || self.deadline_exclusive > profile.service_until_exclusive
            || self.burn != burn_policy.resume.get()
            || self.maximum_burn < self.burn
        {
            return None;
        }
        Some((authority, profile.resume_assignment))
    }

    pub fn resume_message(&self) -> [u8; 64] {
        Sha3_512::digest(self.payload(&[])).into()
    }
}

pub fn initial_predecessor(network: Hash64, class: Hash64) -> Hash64 {
    Hash64::from_bytes(
        Sha3_512::new()
            .chain_update(b"MISAKA/private/model-burn/initial/v1")
            .chain_update(network.as_bytes())
            .chain_update(class.as_bytes())
            .finalize()
            .into(),
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, borsh::BorshSerialize, borsh::BorshDeserialize)]
pub struct Receipt {
    state: ModelPauseStateV1,
    pub operation: Hash64,
}

impl Receipt {
    pub fn class(&self) -> Hash64 {
        self.state.class
    }
    pub fn paused(&self) -> bool {
        self.state.mode == ModelPauseModeV1::Paused
    }
    pub fn generation(&self) -> u64 {
        self.state.generation
    }
}

/// Bound for the isolated native fee profile, across the entire accepting mergeset.
pub const MAX_FUNDED_CONTROLS: usize = 16;

pub fn control_class(tx: &crate::tx::Transaction) -> Option<Hash64> {
    if tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE {
        return None;
    }
    let mut bytes = tx.payload.strip_prefix(TAG)?;
    Some(<Control as borsh::BorshDeserialize>::deserialize(&mut bytes).ok()?.intent.class)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FundedControl {
    pub(crate) predecessor: Option<Receipt>,
    pub receipt: Receipt,
    pub charge: u64,
    pub collectible: u64,
    pub(crate) quorum_evidence: Option<(Hash64, Vec<u8>)>,
}

fn verify(key: &[u8], signature: &[u8], message: &[u8], context: &[u8]) -> Option<()> {
    let key = MLDSA87VerificationKey::new(key.try_into().ok()?);
    let signature = MLDSA87Signature::new(signature.try_into().ok()?);
    ml_dsa_87::verify(&key, message, context, &signature).ok()
}

/// A transaction's position in its source block, as retained in native
/// acceptance data. Multiple accepting tips may adopt the same source entry.
#[derive(Clone, Copy)]
pub struct CarrierPosition {
    block: crate::BlockHash,
    entry_id: crate::tx::TransactionId,
    index: u32,
}

impl CarrierPosition {
    pub fn from_entry(block: crate::BlockHash, entry: &crate::acceptance_data::AcceptedTxEntry) -> Self {
        Self { block, entry_id: entry.transaction_id, index: entry.index_within_block }
    }
}

pub fn preflight(
    state: &PalwChainStateV2,
    params: &PalwConsensusParamsV2,
    network: Hash64,
    policy_id: Hash64,
    policy: ModelPauseBurnPolicyV1,
    previous: Option<&Receipt>,
    daa: u64,
    position: CarrierPosition,
    tx: &ValidatedTransaction<'_>,
    remaining_fee: u64,
) -> Result<FundedControl, &'static str> {
    if tx.tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE {
        return Err("wrong control subnetwork");
    }
    if !tx.tx.id_is_current() {
        return Err("stale control transaction id");
    }
    if tx.tx.id() != position.entry_id {
        return Err("acceptance entry differs from control transaction");
    }
    let inputs = tx.entries.iter().try_fold(0u64, |sum, entry| sum.checked_add(entry.amount)).ok_or("input total overflow")?;
    let outputs = tx.tx.outputs.iter().try_fold(0u64, |sum, out| sum.checked_add(out.value)).ok_or("output total overflow")?;
    if inputs.checked_sub(outputs) != Some(tx.calculated_fee) {
        return Err("control carrier fee differs from UTXOs");
    }
    let mut bytes = tx.tx.payload.strip_prefix(TAG).ok_or("missing model burn control")?;
    let body: Control = borsh::BorshDeserialize::deserialize(&mut bytes).map_err(|_| "malformed model burn control")?;
    if body.network != network
        || body.policy != policy_id
        || daa >= body.deadline_exclusive
        || body.predecessor != previous.map_or_else(|| initial_predecessor(network, body.intent.class), |row| row.operation)
    {
        return Err("wrong control scope, predecessor or deadline");
    }
    let plan = plan_model_pause_v1(state, params, daa, previous.map(|r| &r.state), &body.intent, policy)
        .map_err(|_| "control refused at selected prefix")?;
    if body.burn != plan.required_burn.get() || body.burn > body.maximum_burn || remaining_fee > tx.calculated_fee {
        return Err("wrong control burn");
    }
    let collectible = remaining_fee.checked_sub(body.burn).ok_or("insufficient remaining carrier fee")?;
    if tx.entries.len() != tx.tx.inputs.len() || crate::mldsa87_primitives::authenticated_first_payer(tx).is_none() {
        return Err("missing control payer signature");
    }
    let mut quorum_evidence = None;
    match plan.authorization {
        ModelPauseAuthorizationV1::AnyPayer if bytes.is_empty() => (),
        ModelPauseAuthorizationV1::Registrant(owner) => {
            let key = &state.bond(&owner).ok_or("missing registrant bond")?.pubkey;
            verify(key, bytes, &body.resume_message(), RESUME_DOMAIN).ok_or("invalid registrant signature")?;
        }
        ModelPauseAuthorizationV1::RegistrantOrQuorum(owner, assignment) => {
            if bytes.len() == 4627 {
                let key = &state.bond(&owner.ok_or("model has no registrant")?).ok_or("missing registrant bond")?.pubkey;
                verify(key, bytes, &body.resume_message(), RESUME_DOMAIN).ok_or("invalid registrant signature")?;
            } else {
                if policy.resume_assignment.is_none_or(|(_, until)| body.deadline_exclusive > until) {
                    return Err("quorum resume exceeds funded service term");
                }
                let authority = state.mad2_admission_authority().ok_or("missing governance enrollment")?;
                crate::palw_tb1::mad2_quorum::verify_burn_resume(
                    bytes,
                    network.as_bytes(),
                    authority,
                    assignment,
                    body.predecessor,
                    body.resume_message(),
                )
                .ok_or("invalid MODEL_BURN_RESUME quorum")?;
                quorum_evidence = Some((authority.block, tx.tx.payload.clone()));
            }
        }
        _ => return Err("surplus control signature"),
    }
    let operation = Hash64::from_bytes(
        Sha3_512::new()
            .chain_update(b"MISAKA/private/model-burn/operation/v2")
            .chain_update(network.as_bytes())
            .chain_update(tx.tx.id().as_bytes())
            .chain_update(position.block.as_bytes())
            .chain_update(position.index.to_be_bytes())
            .finalize()
            .into(),
    );
    Ok(FundedControl {
        predecessor: previous.copied(),
        receipt: Receipt { state: plan.next, operation },
        charge: body.burn,
        collectible,
        quorum_evidence,
    })
}
