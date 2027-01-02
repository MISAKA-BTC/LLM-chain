//! Public producer proposal. Its bytes never restore an accepted GC2 link,
//! a DerivedInput, a certified Original, or any economic/credit capability.
use super::*;
use crate::{block::Block, config::params::Params};
use serde::{Deserialize, Serialize};

const WORK_CONTEXT_BYTES: usize = 20 * 64 + 8 + 33;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkProposalV1 {
    pub version: u16,
    pub selected_header: Hash64,
    pub selected_point: Hash64,
    pub selected_root: Hash64,
    pub selected_daa: u64,
    pub selected_blue: u64,
    pub accepted_child: Hash64,
    pub execution_close: Hash64,
    pub reservation: Hash64,
    pub protocol_profile: Hash64,
    pub genesis: Hash64,
    pub open_daa: u64,
    pub deadline_exclusive_daa: u64,
    pub work_context: String,
    pub authenticated_exec: Hash64,
}

impl WorkProposalV1 {
    /// The native read owner supplies its independently checked anchor. The
    /// serializable result is only a work proposal for an ordinary worker.
    pub fn from_native(
        params: &Params,
        state: &PalwChainStateV2,
        selected_header: Hash64,
        accepted_child: Hash64,
        anchor: &AnchoredWorkContext,
        registration: &ExecRegistration<'_>,
    ) -> Result<Self, RuntimeError> {
        let point = state.last_point().ok_or(RuntimeError::History)?;
        let selected_root = crate::palw_fork_choice_rule_e_leaf_v3::PalwCommittedOpeningV2::of(state, params)
            .ok_or(RuntimeError::History)?
            .committed_root();
        let work = anchor.work();
        let bytes = borsh::to_vec(work).map_err(|_| RuntimeError::Encoding)?;
        if bytes.len() != WORK_CONTEXT_BYTES || registration.gc2_terms.is_none() {
            return Err(RuntimeError::Binding);
        }
        Ok(Self {
            version: 1,
            selected_header,
            selected_point: point.block,
            selected_root,
            selected_daa: point.daa_score,
            selected_blue: point.blue_score,
            accepted_child,
            execution_close: work.execution_anchor,
            reservation: anchor.reservation(),
            protocol_profile: work.protocol_profile,
            genesis: work.genesis_hash,
            open_daa: registration.open_daa,
            deadline_exclusive_daa: registration.deadline_exclusive_daa,
            work_context: faster_hex::hex_string(&bytes),
            authenticated_exec: authenticated_exec(work, state)?,
        })
    }

    pub fn context(&self) -> Result<WorkContext, RuntimeError> {
        if self.version != 1 || self.work_context.len() != 2 * WORK_CONTEXT_BYTES {
            return Err(RuntimeError::Encoding);
        }
        let mut bytes = [0; WORK_CONTEXT_BYTES];
        faster_hex::hex_decode(self.work_context.as_bytes(), &mut bytes).map_err(|_| RuntimeError::Encoding)?;
        borsh::from_slice(&bytes).map_err(|_| RuntimeError::Encoding)
    }

    /// Bind the proposal to the worker's independently pinned parent opening,
    /// original signed registration, exact close and slot. This remains a
    /// producer check; normal Node admission reconstructs every authority.
    #[allow(clippy::too_many_arguments)]
    pub fn check_selected(
        &self,
        params: &Params,
        state: &PalwChainStateV2,
        selected_header: Hash64,
        close: &Block,
        registration: &ExecRegistration<'_>,
        slot: u64,
        reservation: Hash64,
    ) -> Result<WorkContext, RuntimeError> {
        let profile = params.isolated_gc2_profile_at(registration.open_daa).ok_or(RuntimeError::Profile)?;
        let terms = registration.gc2_terms.ok_or(RuntimeError::Binding)?;
        terms.check_profile(profile, registration).map_err(|_| RuntimeError::Profile)?;
        let point = state.last_point().ok_or(RuntimeError::History)?;
        let root = crate::palw_fork_choice_rule_e_leaf_v3::PalwCommittedOpeningV2::of(state, params)
            .ok_or(RuntimeError::History)?
            .committed_root();
        let work = self.context()?;
        if self.selected_header != selected_header
            || self.selected_point != point.block
            || self.selected_root != root
            || self.selected_daa != point.daa_score
            || self.selected_blue != point.blue_score
            || self.protocol_profile != profile.id()
            || self.genesis != params.genesis.hash
            || self.execution_close != close.hash()
            || self.reservation != reservation
            || self.accepted_child == close.hash()
            || self.accepted_child == Hash64::default()
            || self.open_daa != registration.open_daa
            || self.deadline_exclusive_daa != registration.deadline_exclusive_daa
            || work.genesis_hash != params.genesis.hash
            || work.network_id != profile.manifest().network
            || work.protocol_profile != profile.id()
            || work.registration_id != Hash64::from_bytes(registration.key)
            || work.exec_slot != slot
            || work.execution_anchor != close.hash()
            || work.registration_slot_key
                != Hash64::from_bytes(crate::palw_model_market_v1::moe2::settlement::Moe2ExecSlot::consent_ref(registration.key, slot))
            || work.execution_anchor_order != close.header.gc2_extension.ordered_acceptance_root
            || work.protocol_profile != close.header.gc2_extension.contract_id
            || work.attempt_context_key(self.authenticated_exec).is_err()
            || authenticated_exec(&work, state)? != self.authenticated_exec
        {
            return Err(RuntimeError::Binding);
        }
        Ok(work)
    }
}

/// Candidate work owned by the ordinary producer. There is deliberately no
/// conversion from this type to DerivedInput or VerifiedOriginalInput.
pub struct ProposedInput {
    pub(super) inner: DerivedInput,
}
impl ProposedInput {
    pub fn context_id(&self) -> Hash64 {
        self.inner.context_id()
    }
    pub fn canonical_attempt(&self) -> Hash64 {
        self.inner.canonical_attempt()
    }
    pub fn work_key(&self) -> Hash64 {
        self.inner.work_key()
    }
    pub fn tokens(&self) -> &[u32] {
        self.inner.tokens()
    }
    pub fn container_label(&self) -> [u8; 32] {
        self.inner.container_label()
    }
}
