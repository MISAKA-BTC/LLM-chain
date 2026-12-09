//! Immutable CCU profiles accepted through the ordinary MAD2 opening/YES path.
use super::*;
use crate::palw_canonical_ccu_v1::admission::VerifiedModelWorkOpeningV1;
use crate::palw_canonical_ccu_v1::{CanonicalMeterPolicyV1, ModelWorkAdmissionV1, VERSION, VerifiedModelWorkV1};
use crate::palw_kernel_route_v1::PalwKernelRouteStateV1;
use crate::palw_native_resource_v1::{NativeCoverageV1, NativeHeapV1, NativeWireReaderV1, NativeWireScanV1, NativeWireShapeV1};
use crate::palw_tb1::mad2_admission::{AdmissionDecision, AdmissionProposal, registration::RegistrationOpening};
use borsh::{BorshDeserialize, BorshSerialize};
use std::io;
const TABLE: u8 = super::qf1_terminal_court::TABLE;
pub const PREFIX: &[u8] = b"CanonicalCCU/v1/";
const OPENING: &[u8] = b"CanonicalCCU/v1/model-opening/";
mod job;
pub use job::{CanonicalOriginalObservationV1, AcceptedCanonicalJobWorkV1};
pub(super) use job::{observation_in_block, retain_job_work, retained_job_bytes};
const INVALID: PalwStateV2Error = PalwStateV2Error::DeltaMismatch("canonical CCU model authority differs");
fn invalid(s: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s)
}
fn key(anchor: Hash64) -> Vec<u8> {
    [OPENING, anchor.as_byte_slice()].concat()
}
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct AcceptedModelWorkOpeningV1 {
    pub version: u16,
    pub body: ModelWorkAdmissionV1,
    pub policy: CanonicalMeterPolicyV1,
    pub proposal_id: Hash64,
    pub generation: u64,
    pub registered_hex64: bool,
    pub accepted: PalwBlockContextV2,
}
fn read(route: &PalwKernelRouteStateV1, anchor: Hash64) -> io::Result<Option<AcceptedModelWorkOpeningV1>> {
    route.aux.get(&(TABLE, key(anchor))).map(|raw| borsh::from_slice(raw)).transpose()
}
fn shape(row: &AcceptedModelWorkOpeningV1) -> io::Result<()> {
    row.policy.validate().map_err(invalid)?;
    row.body.model.validate(&row.policy)?;
    if row.version != VERSION
        || row.body.version != VERSION
        || row.accepted.block == Hash64::default()
        || row.proposal_id == Hash64::default()
        || row.body.network_profile == Hash64::default()
        || row.body.base_registration == Hash64::default()
    {
        return Err(invalid("malformed immutable CCU opening"));
    }
    Ok(())
}
fn matches_proposal(row: &AcceptedModelWorkOpeningV1, p: &AdmissionProposal) -> io::Result<()> {
    shape(row)?;
    row.body.check_proposal(p, &row.policy)?;
    if row.proposal_id != p.proposal_id || row.generation != p.generation {
        return Err(invalid("CCU opening BFT generation differs"));
    }
    Ok(())
}
pub(super) fn record_opening(
    builder: &mut TransitionBuilder<'_>,
    point: &PalwBlockContextV2,
    p: &AdmissionProposal,
    opening: &RegistrationOpening,
) -> Result<(), PalwStateV2Error> {
    let RegistrationOpening::CanonicalWork(v) = opening else { return Ok(()) };
    let VerifiedModelWorkOpeningV1 { body, policy, registered_hex64 } = v.as_ref();
    let row = AcceptedModelWorkOpeningV1 {
        version: VERSION,
        body: *body,
        policy: *policy,
        proposal_id: p.proposal_id,
        generation: p.generation,
        registered_hex64: *registered_hex64,
        accepted: *point,
    };
    matches_proposal(&row, p).map_err(|_| INVALID)?;
    if builder.state.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, key(point.block)))).is_some() {
        return Err(INVALID);
    }
    builder.write_kernel_row_encoded_v1(TABLE, &key(point.block), Some(&row))
}
/// Preserve original registration bytes; only the new ref has a work-profile envelope.
pub(super) fn matches_registration(
    state: &PalwChainStateV2,
    vote: &AdmissionDecision,
    object: &PalwConsensusObjectV2,
    kernel: Hash64,
) -> bool {
    let Some(route) = &state.kernel_route else { return false };
    match read(route, vote.anchor) {
        Ok(None) => vote.proposal.matches_registration(object, kernel),
        Ok(Some(row)) => {
            if row.registered_hex64 || matches_proposal(&row, &vote.proposal).is_err() {
                return false;
            }
            let mut base = vote.proposal;
            base.registration_ref = row.body.base_registration;
            if !base.matches_registration(object, kernel) {
                return false;
            }
            let PalwConsensusObjectV2::ClassRegisteredTirV1 { admission, .. } = object else { return false };
            admission.class.tokenizer_id == row.body.model.tokenizer
                && row.body.model.check_program(&row.policy, &admission.class.program).is_ok()
        }
        Err(_) => false,
    }
}

impl PalwChainStateV2 {
    /// Historical contract reader: a later stop does not rewrite prior terms.
    pub(crate) fn model_work_for_decision(&self, model: Hash64, decision: Hash64) -> io::Result<Option<VerifiedModelWorkV1>> {
        let Some(vote) = self.common_admission_decision(decision) else { return Ok(None) };
        let Some(route) = &self.kernel_route else { return Ok(None) };
        let Some(row) = read(route, vote.anchor)? else { return Ok(None) };
        matches_proposal(&row, &vote.proposal)?;
        if !vote.yes || vote.proposal.model != model {
            return Err(invalid("CCU model lacks exact BFT YES"));
        }
        let registered = self.class(&model).ok_or_else(|| invalid("CCU YES has no normal model registration"))?;
        let record = self.tir_class_v1(&model).ok_or_else(|| invalid("CCU model has no canonical TIR record"))?;
        if registered.artifact_root != row.body.model.artifact || record.tokenizer_id != row.body.model.tokenizer {
            return Err(invalid("registered model identity differs from BFT CCU profile"));
        }
        record.check_program_v1().map_err(|_| invalid("registered TIR bytes are invalid"))?;
        row.body.model.check_program(&row.policy, record.program.as_ref())?;
        Ok(Some(VerifiedModelWorkV1 {
            model: row.body.model,
            policy: row.policy,
            decision,
            generation: row.generation,
            opening: row.accepted.block,
        }))
    }
    /// New-job authority requires the current selected eligible generation.
    pub fn verified_model_work(
        &self,
        params: &crate::config::params::Params,
        model: Hash64,
        accepted_model: Hash64,
        daa: u64,
    ) -> io::Result<Option<VerifiedModelWorkV1>> {
        let Some(profile) = params.palw_fast_final600_at(daa) else { return Ok(None) };
        let Some(policy) = profile.meter else { return Ok(None) };
        let Some((decision, vote)) = self.effective_admission_receipt_at_cut(model, daa, None) else { return Ok(None) };
        if decision != accepted_model
            || !vote.yes
            || self.common_admission_conflict(vote.anchor).is_some()
            || !self.common_model_mining_authorized(model, daa)
        {
            return Err(invalid("CCU job uses a stale, stopped or conflicted model generation"));
        }
        let Some(verified) = self.model_work_for_decision(model, accepted_model)? else { return Ok(None) };
        if *verified.policy() != policy {
            return Err(invalid("model was not admitted under the active common CCU meter"));
        }
        let network = crate::palw_attempt_v2::palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
        if verified.model().network != network {
            return Err(invalid("model CCU authorization belongs to another network"));
        }
        Ok(Some(verified))
    }
}
/// Every row must be owned by a genuine pending opening or retained decision.
fn check_row(state: &PalwChainStateV2, anchor: Hash64) -> io::Result<()> {
    let route = state.kernel_route.as_ref().ok_or_else(|| invalid("CCU row lacks native route"))?;
    let row = read(route, anchor)?.ok_or_else(|| invalid("missing CCU opening"))?;
    shape(&row)?;
    if row.accepted.block != anchor
        || state.last_point().is_none_or(|p| row.accepted.blue_score > p.blue_score || row.accepted.daa_score > p.daa_score)
    {
        return Err(invalid("CCU opening has no accepted selected-history point"));
    }
    let pending: Option<AdmissionProposal> = route.aux_row(TABLE, &super::qf1_terminal_court::key(b'j', &anchor.as_bytes()));
    let proposal = if let Some(p) = pending {
        p
    } else {
        let decision: Hash64 = route
            .aux_row(TABLE, &[super::common_admission::FIRST_DECISION, anchor.as_byte_slice()].concat())
            .ok_or_else(|| invalid("CCU opening has no ordinary BFT authority"))?;
        state
            .common_admission_decision(decision)
            .filter(|v| v.anchor == anchor)
            .ok_or_else(|| invalid("CCU opening decision index differs"))?
            .proposal
    };
    matches_proposal(&row, &proposal)
}
pub(super) fn validate_restored_state(state: &PalwChainStateV2) -> Result<(), PalwStateV2Error> {
    let Some(route) = &state.kernel_route else { return Ok(()) };
    for ((table, k), _) in route.aux.range((TABLE, PREFIX.to_vec())..) {
        if *table != TABLE || !k.starts_with(PREFIX) {
            break;
        }
        if k.starts_with(job::JOB) || k.starts_with(job::TIME) {
            continue;
        }
        let suffix = k.strip_prefix(OPENING).ok_or(INVALID)?;
        let anchor = Hash64::from_bytes(suffix.try_into().map_err(|_| INVALID)?);
        check_row(state, anchor).map_err(|_| INVALID)?;
    }
    job::validate_restored_state(state)
}
pub(super) fn check_delta(delta: &PalwStateDeltaV2) -> Result<(), PalwStateV2Error> {
    job::check_delta(delta)?;
    for entry in &delta.entries {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, old, new } = entry else { continue };
        if !k.starts_with(PREFIX) || k.starts_with(job::JOB) || k.starts_with(job::TIME) {
            continue;
        }
        let suffix = k.strip_prefix(OPENING).ok_or(INVALID)?;
        if old.is_some() {
            return Err(INVALID);
        }
        let row: AcceptedModelWorkOpeningV1 = borsh::from_slice(new.as_ref().ok_or(INVALID)?).map_err(|_| INVALID)?;
        shape(&row).map_err(|_| INVALID)?;
        if suffix != row.accepted.block.as_byte_slice() || row.accepted != delta.point {
            return Err(INVALID);
        }
    }
    Ok(())
}
pub(super) fn finish_delta(state: &PalwChainStateV2, delta: &PalwStateDeltaV2) -> Result<(), PalwStateV2Error> {
    job::finish_delta(state, delta)?;
    for entry in &delta.entries {
        let PalwDeltaEntryV2::KernelRouteRow { table: TABLE, key: k, .. } = entry else { continue };
        if let Some(suffix) = k.strip_prefix(OPENING) {
            let anchor = Hash64::from_bytes(suffix.try_into().map_err(|_| INVALID)?);
            if state.kernel_route.as_ref().is_some_and(|r| r.aux.contains_key(&(TABLE, k.clone()))) {
                check_row(state, anchor).map_err(|_| INVALID)?;
            }
        }
    }
    Ok(())
}
pub(crate) fn scan_row<R: io::Read>(key: &[u8], frame: &mut NativeWireReaderV1<R>) -> io::Result<NativeWireShapeV1> {
    if let Some(result) = job::scan(key, frame) {
        return result;
    }
    if key.strip_prefix(OPENING).is_some_and(|s| s.len() == 64) {
        AcceptedModelWorkOpeningV1::scan_native_wire_v1(frame)
    } else {
        Err(invalid("unknown native CCU model row"))
    }
}
crate::palw_native_resource_v1::native_struct!(AcceptedModelWorkOpeningV1;version,body,policy,proposal_id,generation,registered_hex64,accepted);
crate::palw_native_resource_v1::wire::wire_struct!(AcceptedModelWorkOpeningV1;u16,ModelWorkAdmissionV1,CanonicalMeterPolicyV1,Hash64,u64,bool,PalwBlockContextV2);

#[cfg(test)]
mod tests;
