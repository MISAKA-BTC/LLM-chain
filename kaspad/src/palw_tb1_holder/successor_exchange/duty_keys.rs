//! Native ROLE-selected key bindings using an explicit, finite two-owner policy.
//! Only existing operator keys are opened; no recovery or key generation runs here.
use super::{funding::bounded_packet, handover_votes, retain_once};
use kaspa_consensus_core::{Hash64, api::ConsensusApi, config::params::Params,
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{common_keys::{self, CommonDutyKeyBinding}, rebootstrap::RecoveryPurpose,
        split_contract::{self, default_schedule::{self, DefaultScheduleProposal}},
        vss_public::successor_ready::CommonVssEpoch}};
use misaka_palw_remote::tb1_exposure::{common_keys as local_keys,
    resident_authority::{successor_generation, duty_keys::{DutyKeyPolicyTermsV1, SignedDutyKeyPolicyV1, DUTY_KEY_POLICY_FILE}}};
use borsh::{BorshSerialize, BorshDeserialize};
use std::{collections::BTreeMap, io, path::{Path, PathBuf}};

fn invalid(s: impl std::fmt::Display) -> io::Error { io::Error::new(io::ErrorKind::InvalidData, s.to_string()) }

#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub(super) struct Intent {
    pub parent_assignment: Hash64,
    pub parent_authority: Hash64,
    pub generation: u16,
    pub assignment: Hash64,
    pub seat: u8,
    pub terms: Hash64,
    pub proposal: Vec<u8>,
}
impl Intent {
    pub(super) fn action(&self) -> io::Result<Hash64> {
        Ok(Hash64::from_bytes(*blake2b_simd::blake2b(&borsh::to_vec(self)?).as_array()))
    }
    pub(super) fn quote_packet(&self) -> Vec<u8> {
        let mut out = vec![0; common_keys::SCHEDULE_PAYLOAD_LEN];
        out[..8].copy_from_slice(common_keys::SCHEDULE_TAG);
        out
    }
}

pub(super) struct Worker {
    root: PathBuf,
    params: Params,
    terms: DutyKeyPolicyTermsV1,
    id: Hash64,
    keys: [[u8; 2592]; 2],
    intents: Vec<Intent>,
    pub(super) role_cursor: usize,
    pub(super) role_references: BTreeMap<(Hash64, u8), Option<Hash64>>,
}

impl Worker {
    pub(super) fn open(root: &Path, params: &Params) -> io::Result<Option<Self>> {
        let Some(raw) = bounded_packet(&root.join(DUTY_KEY_POLICY_FILE), 65536)? else { return Ok(None); };
        let signed: SignedDutyKeyPolicyV1 = serde_json::from_slice(&raw)?;
        let keys = signed.verify()?;
        let terms = signed.terms;
        if terms.genesis != params.genesis.hash || terms.consensus_params != params.consensus_params_id()
            || terms.consensus_schedule != params.consensus_schedule_id()
            || params.palw_fast_final600.is_none_or(|p| p.id() != terms.profile)
        { return Err(invalid("duty key authority changes its exact native profile")); }
        let id = terms.id()?;
        retain_once(root, "resident-duty-key-authority-v1", id.as_byte_slice())?;
        let mut me = Self { root: root.into(), params: params.clone(), terms, id, keys,
            intents: Vec::new(), role_cursor: 0, role_references: BTreeMap::new() };
        me.restore_intents()?;
        Ok(Some(me))
    }
    fn restore_intents(&mut self) -> io::Result<()> {
        let root = &self.root;
        let mut gap = false;
        for index in 0..self.terms.maximum_bindings {
            let Some(bytes) = bounded_packet(&root.join(self.name(usize::from(index), "intent")), 2048)? else {
                gap = true;
                if bounded_packet(&root.join(self.name(usize::from(index), "packet")), common_keys::SCHEDULE_PAYLOAD_LEN)?.is_some() {
                    return Err(invalid("SigningStateUncertain: duty packet has no original intent"));
                }
                continue;
            };
            if gap { return Err(invalid("SigningStateUncertain: duty key journal has a gap")); }
            let intent: Intent = borsh::from_slice(&bytes)?;
            self.check_shape(&intent)?;
            if self.intents.iter().any(|old| old.parent_authority == intent.parent_authority || old.assignment == intent.assignment) {
                return Err(invalid("SigningStateUncertain: duty key journal repeats a predecessor"));
            }
            self.intents.push(intent);
        }
        Ok(())
    }
    pub(super) fn id(&self) -> Hash64 { self.id }
    fn name(&self, index: usize, suffix: &str) -> String { format!("resident-duty-key-{}-{index}.{suffix}", self.id) }
    fn time(&self, daa: u64, fresh: bool) -> io::Result<()> {
        let end = if fresh { self.terms.expires_daa } else { self.terms.drain_until_daa };
        if !(self.terms.not_before_daa..end).contains(&daa) {
            return Err(invalid("finite duty key authority is outside its original DAA interval"));
        }
        Ok(())
    }
    fn check_local_keys(&self) -> io::Result<()> {
        use libcrux_ml_dsa::ml_dsa_87;
        let owner = ml_dsa_87::generate_key_pair(local_keys::read_operator_seed(&self.root.join("resident-duty-owner-87.seed"))?);
        let worker = ml_dsa_87::generate_key_pair(super::read_key(&self.root.join("common-87-keys/common-signing-87.seed"))?);
        if owner.verification_key.as_slice() != self.keys[0] || worker.verification_key.as_slice() != self.keys[1] {
            return Err(invalid("existing owner or worker key differs from the finite duty policy"));
        }
        for (index, purpose) in ["EXEC", "PANEL", "ROLE"].iter().enumerate() {
            let key = ml_dsa_87::generate_key_pair(super::read_key(&self.root.join(format!("common-87-keys/common-channel-{purpose}-87.seed")))?);
            if common_keys::channel_commitment(key.verification_key.as_ref()) != self.terms.channels[index] {
                return Err(invalid("existing channel key differs from the finite duty policy"));
            }
        }
        Ok(())
    }
    fn check_shape(&self, intent: &Intent) -> io::Result<()> {
        if intent.seat >= 4 || intent.generation == 0 || intent.generation > self.terms.maximum_successor_generations
            || [intent.parent_assignment, intent.parent_authority, intent.assignment, intent.terms].contains(&Hash64::default())
            || intent.proposal.len() != default_schedule::PROPOSAL_BYTES
        { return Err(invalid("duty intent changes its finite native scope")); }
        let proposal: DefaultScheduleProposal = borsh::from_slice(&intent.proposal)?;
        if proposal.source_parent == Hash64::default() { return Err(invalid("duty intent lacks its selected source")); }
        Ok(())
    }
    fn permitted_generation(&self, state: &PalwChainStateV2, assignment: Hash64) -> io::Result<Option<u16>> {
        successor_generation(state, self.terms.initial_assignment, self.terms.initial_authority,
            assignment, self.terms.maximum_successor_generations)
    }
    fn check_duty(&self, state: &PalwChainStateV2, assignment: Hash64, seat: usize, daa: u64) -> io::Result<()> {
        let duty = state.tb1_common_service_duty(assignment).map_err(invalid)?
            .ok_or_else(|| invalid("successor has no native funded service duty"))?;
        let (operator, bond) = duty.seats.get(seat).ok_or_else(|| invalid("invalid successor seat"))?;
        let owner = state.bond(bond).ok_or_else(|| invalid("successor duty owner Bond unavailable"))?;
        if owner.operator_id != *operator || owner.pubkey.as_slice() != self.keys[0]
            || duty.exposure_sompi == 0 || duty.exposure_sompi > self.terms.maximum_role_exposure_sompi
            || duty.service_until_exclusive > self.terms.maximum_service_until_daa
            || duty.evidence_until_exclusive > self.terms.maximum_evidence_until_daa
            || daa >= duty.service_until_exclusive
        { return Err(invalid("successor owner, exposure or original duty horizon exceeds its signed authority")); }
        Ok(())
    }
    pub(super) fn permits_current(&self, native: &dyn ConsensusApi, tip: Hash64, import: u64,
        epoch: &CommonVssEpoch) -> io::Result<bool> {
        handover_votes::current(native, tip, import)?;
        self.time(native.get_virtual_daa_score(), false)?;
        let Some(seat) = epoch.keys.iter().position(|k| k == &self.keys[1]) else { return Ok(false); };
        let mut permitted = None;
        native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
            if permitted.is_some() { return Err(invalid("duplicate native role publication source")); }
            let allowed = self.permitted_generation(state, epoch.assignment)?.is_some();
            if allowed { self.check_duty(state, epoch.assignment, seat, native.get_virtual_daa_score())?; }
            permitted = Some(allowed);
            Ok(())
        })?;
        handover_votes::current(native, tip, import)?;
        permitted.ok_or_else(|| io::ErrorKind::WouldBlock.into())
    }
    /// Only the first unbound seat proposes; subsequent seats open its native
    /// enrolled proposal. A moving tip cannot make four different schedules.
    pub(super) fn next_intent(&self, native: &dyn ConsensusApi, tip: Hash64, import: u64,
        new_payload_allowed: bool) -> io::Result<Option<Intent>> {
        handover_votes::current(native, tip, import)?;
        let mut found = None;
        let mut called = false;
        native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
            if called { return Err(invalid("duplicate duty key source")); } called = true;
            let Some(epoch) = CommonVssEpoch::from_state(state)? else { return Ok(()); };
            let Some(generation) = self.permitted_generation(state, epoch.assignment)? else { return Ok(()); };
            if generation >= self.terms.maximum_successor_generations { return Ok(()); }
            let Some(parent_authority) = epoch.authority_id else { return Ok(()); };
            let Some(selected) = state.tb1_common_role_assignment(epoch.round_ref(RecoveryPurpose::Role))? else { return Ok(()); };
            let assignment = selected.freeze;
            let seats: Vec<_> = selected.seats.iter().enumerate().filter(|(_, s)|
                state.bond(&s.bond).is_some_and(|b| b.operator_id == s.operator && b.pubkey.as_slice() == self.keys[0]))
                .map(|(i, _)| i).collect();
            if seats.is_empty() { return Ok(()); }
            if seats.len() != 1 { return Err(invalid("one local owner cannot bind multiple selected ROLE seats")); }
            let seat = seats[0];
            if let Some(binding) = state.tb1_common_duty_keys(assignment, seat as u8)? {
                if binding.signing_key != self.keys[1] || binding.channels != self.terms.channels {
                    return Err(invalid("native successor already bound different authorized keys"));
                }
                return Ok(());
            }
            if let Some(old) = self.intents.iter().find(|i| i.parent_authority == parent_authority) {
                if old.assignment != assignment || old.seat != seat as u8 || old.parent_assignment != epoch.assignment {
                    return Err(invalid("SigningStateUncertain: native successor differs from its original key intent"));
                }
                self.time(native.get_virtual_daa_score(), false)?;
                found = Some(old.clone());
                return Ok(());
            }
            if !new_payload_allowed { return Ok(()); }
            if !(self.terms.not_before_daa..self.terms.expires_daa).contains(&native.get_virtual_daa_score()) {
                return Ok(());
            }
            if self.intents.len() >= usize::from(self.terms.maximum_bindings) {
                return Err(invalid("finite successor key binding count exhausted"));
            }
            let point = state.last_point().filter(|p| p.block == tip).ok_or(io::ErrorKind::WouldBlock)?;
            self.check_duty(state, assignment, seat, native.get_virtual_daa_score())?;
            if !default_schedule::required_for_assignment(&self.params, state, assignment, point.daa_score)? {
                return Err(invalid("resident successor binding requires the adopted TB1KEY06 native schedule"));
            }
            for earlier in 0..seat {
                if state.tb1_common_duty_keys(assignment, earlier as u8)?.is_none() { return Ok(()); }
            }
            let proposal = default_schedule::derive(&self.params, state, assignment, point.daa_score)?;
            let terms = split_contract::proposal_signing_terms(&self.params, state, assignment,
                point.daa_score, &proposal, None)?;
            found = Some(Intent { parent_assignment: epoch.assignment, parent_authority, generation: generation + 1,
                assignment, seat: seat as u8, terms, proposal: borsh::to_vec(&proposal)? });
            Ok(())
        })?;
        handover_votes::current(native, tip, import)?;
        if !called { return Err(io::ErrorKind::WouldBlock.into()); }
        Ok(found)
    }
    fn check_live(&self, native: &dyn ConsensusApi, state: &PalwChainStateV2,
        intent: &Intent, proposal: &DefaultScheduleProposal, source: &PalwChainStateV2) -> io::Result<()> {
        self.check_shape(intent)?;
        self.time(native.get_virtual_daa_score(), false)?;
        let Some(epoch) = CommonVssEpoch::from_state(state)? else { return Err(io::ErrorKind::WouldBlock.into()); };
        if epoch.assignment != intent.parent_assignment || epoch.authority_id != Some(intent.parent_authority)
            || self.permitted_generation(state, epoch.assignment)?.and_then(|n| n.checked_add(1)) != Some(intent.generation)
        { return Err(io::ErrorKind::WouldBlock.into()); }
        let selected = state.tb1_common_role_assignment(epoch.round_ref(RecoveryPurpose::Role))?
            .ok_or(io::ErrorKind::WouldBlock)?;
        if selected.freeze != intent.assignment { return Err(io::ErrorKind::WouldBlock.into()); }
        self.check_duty(state, intent.assignment, usize::from(intent.seat), native.get_virtual_daa_score())?;
        if !state.tb1_mining_duty_backed(intent.assignment, usize::from(intent.seat),
            native.get_virtual_daa_score(), |p| native.get_virtual_utxo_entry(*p).map(|u| u.amount)).map_err(invalid)?
        { return Err(io::ErrorKind::WouldBlock.into()); }
        let daa = state.last_point().ok_or(io::ErrorKind::WouldBlock)?.daa_score;
        if split_contract::proposal_signing_terms(&self.params, state, intent.assignment, daa, proposal, Some(source))? != intent.terms {
            return Err(invalid("successor schedule changed after its original duty intent"));
        }
        Ok(())
    }
    fn reserve_intent(&mut self, intent: &Intent, daa: u64) -> io::Result<usize> {
        self.check_shape(intent)?;
        if let Some(index) = self.intents.iter().position(|old| old.parent_authority == intent.parent_authority) {
            self.time(daa, false)?;
            return if self.intents[index] == *intent { Ok(index) }
                else { Err(invalid("SigningStateUncertain: successor key intent already differs")) };
        }
        self.time(daa, true)?;
        if self.intents.iter().any(|old| old.assignment == intent.assignment) {
            return Err(invalid("SigningStateUncertain: successor assignment repeats another predecessor"));
        }
        if self.intents.len() >= usize::from(self.terms.maximum_bindings) {
            return Err(invalid("finite successor key binding count exhausted"));
        }
        let count = self.intents.len() as u64 + 1;
        let width = common_keys::SCHEDULE_PAYLOAD_LEN as u64;
        if count.checked_mul(width).is_none_or(|n| n > self.terms.maximum_signed_bytes)
            || count.checked_mul(2 * width).is_none_or(|n| n > self.terms.maximum_retained_bytes)
        { return Err(invalid("finite duty key signature or retained-byte allowance exhausted")); }
        let index = self.intents.len();
        retain_once(&self.root, &self.name(index, "intent"), &borsh::to_vec(intent)?)?;
        self.intents.push(intent.clone());
        Ok(index)
    }
    /// The caller prices an actual spendable fee input before this method.
    /// A saved intent owns its proposal after restart or a moving selected tip.
    pub(super) fn sign(&mut self, native: &dyn ConsensusApi, tip: Hash64, import: u64, intent: &Intent) -> io::Result<Vec<u8>> {
        let index = self.reserve_intent(intent, native.get_virtual_daa_score())?;
        let proposal: DefaultScheduleProposal = borsh::from_slice(&intent.proposal)?;
        let saved = bounded_packet(&self.root.join(self.name(index, "packet")), common_keys::SCHEDULE_PAYLOAD_LEN)?;
        let mut result = None;
        native.palw_tb1_read_schedule_state(tip, proposal.source_parent, &mut |source| {
            native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
                if result.is_some() { return Err(invalid("duplicate duty signing source")); }
                self.check_live(native, state, intent, &proposal, source)?;
                handover_votes::current(native, tip, import)?;
                let payload = if let Some(payload) = &saved {
                    let network = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
                        self.params.net.to_string().as_bytes(), Some(self.params.genesis.hash));
                    let checked = CommonDutyKeyBinding::verify_at_with_source(&self.params, payload, state, network,
                        state.last_point().ok_or(io::ErrorKind::WouldBlock)?.daa_score, Some(source)).map_err(invalid)?;
                    let binding = checked.binding();
                    if binding.assignment != intent.assignment || binding.seat != intent.seat
                        || binding.signing_key != self.keys[1] || binding.channels != self.terms.channels
                    { return Err(invalid("saved duty key packet changes its signed intent")); }
                    payload.clone()
                } else {
                    self.check_local_keys()?;
                    handover_votes::current(native, tip, import)?;
                    let payload = local_keys::sign_common_role_keys_with_proposal(
                        &self.params, state, intent.assignment, intent.seat, &self.root.join("resident-duty-owner-87.seed"),
                        &self.root, Some(intent.terms), Some(&proposal), Some(source)).map_err(invalid)?;
                    // The existing helper checks actual native Bond ownership;
                    // the policy also pins all four existing operational keys.
                    let body: CommonDutyKeyBinding = borsh::from_slice(&payload[8..8 + common_keys::BODY_LEN])?;
                    if body.signing_key != self.keys[1] || body.channels != self.terms.channels {
                        return Err(invalid("runtime keyset differs from explicit duty policy"));
                    }
                    payload
                };
                result = Some(payload);
                Ok(())
            })
        })?;
        let payload = result.ok_or(io::ErrorKind::WouldBlock)?;
        // Persist before checking a changing tip: recover the same signed bytes.
        retain_once(&self.root, &self.name(index, "packet"), &payload)?;
        handover_votes::current(native, tip, import)?;
        if !native.palw_tb1_check_duty_key_packet(tip, intent.assignment, intent.seat, &payload)? {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(payload)
    }
}

#[cfg(test)]
mod tests;
