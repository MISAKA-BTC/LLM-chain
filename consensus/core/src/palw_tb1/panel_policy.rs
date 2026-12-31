//! Genesis-pinned independent PANEL policy for isolated QF1 execution.
//! The service provider signs the material assignment for each admitted
//! Original. These assignments carry no claim credit or monetary debit.
use super::{
    exec_close_carrier::ExecCloseCarrier,
    panel_close::{PanelCloseInputs, PanelCloseReceipt, indexed_panel_close},
    panel_reply_carrier::{PanelReplayCut, PanelReplayDuty, actor_id, replay_policy_id},
    publication::PanelCertificateReceipt,
    release_batch_carrier::SIGNATURE_BYTES,
    releases::Tb1BeaconSeed,
    signatures,
};
use crate::{
    Hash64,
    api::ConsensusApi,
    block::Block,
    palw_panel_v2::PALW_DRAW_WEIGHT_MAX_MSK_V1,
    palw_state_v2::{PalwChainStateV2, Qf1PanelOriginal},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
};
use borsh::{BorshDeserialize, BorshSerialize};
use libcrux_ml_dsa::ml_dsa_87::{MLDSA87Signature, MLDSA87VerificationKey};
use sha3::{Digest, Sha3_512};
use std::io;

pub mod t12_roles;

pub const PANEL_CLOSE_TAG: &[u8; 8] = b"TB1PNC01";
pub const MAX_ORIGINALS: usize = 16;
const ASSIGNMENT_BYTES: usize = 64 + SIGNATURE_BYTES;
pub const MATERIAL_DOMAIN: &[u8] = b"MISAKA/private/TB1/PANEL/material-assignment/v1";

#[derive(Clone, Debug, BorshDeserialize, BorshSerialize)]
pub struct Tb1PanelPolicy {
    pub candidates: [(Hash64, u64); 3],
    pub seats: u32,
    pub material_provider: [u8; crate::mldsa87_primitives::MLDSA87_PUBKEY_LEN],
    pub max_originals: u8,
}

/// Only the authenticated draw inputs survive until certificate acceptance.
#[derive(Clone, BorshDeserialize, BorshSerialize)]
pub struct RetainedPanelDraw {
    policy_id: Hash64,
    candidates: [(Hash64, u64); 3],
    seats: u32,
    originals: u8,
}

impl RetainedPanelDraw {
    fn eligible_candidates(&self, winner: bool, excluded: Option<(Hash64, Option<Hash64>)>) -> io::Result<Vec<(Hash64, u64)>> {
        if winner && !matches!(excluded, Some((_, Some(_)))) {
            return Err(invalid("winner G14 duty missing registered executor or producer identity"));
        }
        let Some((executor, producer)) = excluded else { return Ok(self.candidates.to_vec()) };
        if self.seats != 1 {
            return Err(invalid("current G14 Original requires one full replay seat"));
        }
        Ok(self.candidates.iter().copied().filter(|(actor, _)| *actor != executor && Some(*actor) != producer).collect())
    }
}

impl Tb1PanelPolicy {
    pub(crate) fn valid_winner_profile(&self) -> bool {
        let provider = actor_id(&MLDSA87VerificationKey::new(self.material_provider));
        self.seats == 1
            && (1..=MAX_ORIGINALS).contains(&usize::from(self.max_originals))
            && self.material_provider != [0; 2592]
            && self.candidates.windows(2).all(|pair| pair[0].0 < pair[1].0)
            && self.candidates.iter().all(|(actor, weight)| {
                *actor != Hash64::default() && *actor != provider && (1..=PALW_DRAW_WEIGHT_MAX_MSK_V1).contains(weight)
            })
    }

    pub fn id(&self) -> Hash64 {
        Hash64::from_bytes(
            Sha3_512::new()
                .chain_update(b"MISAKA/private/TB1/PANEL/isolated-policy/v1")
                .chain_update(borsh::to_vec(self).expect("fixed PANEL policy encoding"))
                .finalize()
                .into(),
        )
    }

    pub fn carrier(&self, close: Hash64, assignments: &[(Hash64, &MLDSA87Signature)]) -> Vec<u8> {
        let policy = borsh::to_vec(self).expect("fixed PANEL policy encoding");
        let mut bytes = [PANEL_CLOSE_TAG.as_slice(), close.as_byte_slice(), &policy].concat();
        for (material, signature) in assignments {
            bytes.extend_from_slice(material.as_byte_slice());
            bytes.extend_from_slice(signature.as_slice());
        }
        bytes
    }

    pub fn material_message(
        &self,
        chain: [u8; 64],
        exec_close: Hash64,
        original: Hash64,
        row: &Qf1PanelOriginal,
        material: Hash64,
    ) -> [u8; 64] {
        Sha3_512::new()
            .chain_update(MATERIAL_DOMAIN)
            .chain_update(chain)
            .chain_update(self.id().as_bytes())
            .chain_update(exec_close.as_bytes())
            .chain_update(original.as_bytes())
            .chain_update(row.original_block.as_bytes())
            .chain_update(row.registration.as_bytes())
            .chain_update(row.funding_ref.as_bytes())
            .chain_update(row.deadline.to_be_bytes())
            .chain_update(material.as_bytes())
            .finalize()
            .into()
    }
}

fn invalid(why: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

pub fn testnet12_panel_policy() -> io::Result<Tb1PanelPolicy> {
    Tb1PanelPolicy::try_from_slice(include_bytes!("testnet12-panel-policy.borsh"))
}

/// Resolve the published preimage from the same chain profile as its commitment.
pub fn public_panel_policy(params: &crate::config::params::Params, daa: u64) -> io::Result<Tb1PanelPolicy> {
    let id = params.palw_tb1_panel_policy_at(daa).ok_or_else(|| invalid("missing public PANEL commitment"))?;
    public_panel_policy_by_id(params, id)
}

pub fn public_panel_policy_by_id(params: &crate::config::params::Params, id: Hash64) -> io::Result<Tb1PanelPolicy> {
    let policy = if params.net.network_type() == crate::network::NetworkType::Mainnet {
        params.mainnet_paid_tb1_profile().ok_or_else(|| invalid("missing mainnet paid profile"))?.panel.clone()
    } else {
        #[cfg(feature = "private-integration-config")]
        let local = params.paid_devnet_manifest().map(|manifest| manifest.panel());
        #[cfg(not(feature = "private-integration-config"))]
        let local: Option<Tb1PanelPolicy> = None;
        let mut policy = match local {
            Some(policy) => policy,
            None if params.is_palw_testnet12_genesis() && params.palw_t12_g14_roles.is_some_and(|stage| stage.policy == id) => {
                t12_roles::policy()?
            }
            None => testnet12_panel_policy()?,
        };
        if params.is_palw_testnet12_genesis() && id == crate::config::params::Params::palw_t12_winner_panel_policy_id() {
            policy.candidates.sort_by_key(|(actor, _)| *actor);
        }
        policy
    };
    if policy.id() != id {
        return Err(invalid("PANEL preimage differs from the active network commitment"));
    }
    Ok(policy)
}

/// Check the published policy preimage before admitting a winner-only EXEC batch.
pub(super) fn check_registration_capacity(policy: &Tb1PanelPolicy, policy_id: Option<Hash64>, originals: usize) -> io::Result<()> {
    let limit = usize::from(policy.max_originals);
    if Some(policy.id()) != policy_id || !policy.valid_winner_profile() {
        return Err(invalid("missing matching one-seat PANEL capacity policy"));
    }
    if originals > limit {
        return Err(invalid("all registered Originals must fit the pinned PANEL policy"));
    }
    Ok(())
}

/// The winner assignment is written with the funded public EXEC close and restored
/// from the same selected-branch state on replay. A later cut cannot upgrade old work.
pub fn panel_policy_for_accepted_exec(state: &PalwChainStateV2, close: Hash64, current: Hash64) -> Hash64 {
    use crate::config::params::Params;
    // Only a new, funded EXEC gets this marker. A PANEL or certificate may
    // straddle activation. Its roster always follows that original EXEC.
    let current = if current == t12_roles::policy_id() {
        if let Some(pinned) = state.tb1_exec_panel_role_policy(close) {
            return pinned;
        }
        Params::palw_t12_winner_panel_policy_id()
    } else {
        current
    };
    if current == Params::palw_t12_winner_panel_policy_id() && state.tb1_winner_close_assignment(close).is_none() {
        Params::palw_t12_public_panel_policy_id_v1()
    } else {
        current
    }
}

fn pinned_panel_carrier(
    block: &Block,
    policy_for: impl FnOnce(Hash64) -> Hash64,
) -> io::Result<Option<(Hash64, Tb1PanelPolicy, &[u8])>> {
    let mut carriers = block.transactions.iter().filter_map(|tx| {
        (tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE).then_some(())?;
        tx.payload.strip_prefix(PANEL_CLOSE_TAG)
    });
    let Some(payload) = carriers.next() else { return Ok(None) };
    if carriers.next().is_some() {
        return Err(invalid("multiple QF1 PANEL close carriers"));
    }
    let close = payload.first_chunk::<64>().ok_or_else(|| invalid("short QF1 PANEL close carrier"))?;
    decode_panel_payload(payload, policy_for(Hash64::from_bytes(*close))).map(Some)
}

pub(crate) fn decode_panel_payload(payload: &[u8], policy_id: Hash64) -> io::Result<(Hash64, Tb1PanelPolicy, &[u8])> {
    let (close, mut payload) = payload.split_first_chunk::<64>().ok_or_else(|| invalid("short QF1 PANEL close carrier"))?;
    let close = Hash64::from_bytes(*close);
    let policy = Tb1PanelPolicy::deserialize(&mut payload).map_err(|_| invalid("invalid QF1 PANEL policy encoding"))?;
    let cap = usize::from(policy.max_originals);
    if policy.id() != policy_id
        || cap == 0
        || cap > MAX_ORIGINALS
        || payload.len() % ASSIGNMENT_BYTES != 0
        || payload.len() / ASSIGNMENT_BYTES > cap
        || policy.seats == 0
        || policy.seats as usize > policy.candidates.len()
        || policy
            .candidates
            .iter()
            .any(|(actor, weight)| *actor == Hash64::default() || *weight == 0 || *weight > PALW_DRAW_WEIGHT_MAX_MSK_V1)
        || policy.candidates.windows(2).any(|pair| pair[0].0 >= pair[1].0)
    {
        return Err(invalid("QF1 PANEL policy differs from its pinned capacity or population"));
    }
    Ok((close, policy, payload))
}

fn checked_material_assignments(
    state: &PalwChainStateV2,
    parent: Hash64,
    chain: [u8; 64],
    close: Hash64,
    policy: &Tb1PanelPolicy,
    payload: &[u8],
    daa: u64,
) -> io::Result<Vec<(Hash64, Hash64)>> {
    let provider = MLDSA87VerificationKey::new(policy.material_provider);
    let mut intake = state.qf1_panel_intake(close, parent).ok_or_else(|| invalid("missing QF1 PANEL intake index"))?;
    let mut materials = Vec::new();
    for bytes in payload.chunks_exact(ASSIGNMENT_BYTES) {
        let (_, original, row) =
            intake.next().ok_or_else(|| invalid("extra QF1 PANEL material assignment"))?.map_err(io::Error::other)?;
        let (material, signature) = bytes.split_first_chunk::<64>().unwrap();
        let material = Hash64::from_bytes(*material);
        let message = policy.material_message(chain, close, original, &row, material);
        if material == Hash64::default() || row.deadline <= daa || !signatures::verify(&provider, signature, &message, MATERIAL_DOMAIN)
        {
            return Err(invalid("invalid QF1 PANEL material assignment"));
        }
        materials.push((original, material));
    }
    if intake.next().is_some() {
        return Err(invalid("missing QF1 PANEL material assignment"));
    }

    Ok(materials)
}

/// Check a provider's entire signed packet against the selected common G14 intake
/// before funding or relay. Edge contracts additionally require parent replay.
pub fn review_common_panel_close(
    state: &PalwChainStateV2,
    parent: Hash64,
    chain: [u8; 64],
    policy_id: Hash64,
    packet: &[u8],
    tip_blue: u64,
    daa: u64,
) -> io::Result<(Hash64, u64, Vec<(Hash64, Hash64)>)> {
    let payload = packet.strip_prefix(PANEL_CLOSE_TAG).ok_or_else(|| invalid("missing PANEL close tag"))?;
    let (close, policy, assignments) = decode_panel_payload(payload, policy_id)?;
    let target = common_panel_window(state, parent, chain, close, &policy, tip_blue, daa)?;
    let materials = checked_material_assignments(state, parent, chain, close, &policy, assignments, daa)?;
    Ok((close, target, materials))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PanelEdge {
    pub floor: u64,
    pub blue: u64,
    pub daa: u64,
    pub due: bool,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct SelectedPanelIntake {
    pub tip: Hash64,
    pub committed_root: Hash64,
    pub tip_daa: u64,
    pub review_daa: u64,
    pub close: Hash64,
    pub policy: Hash64,
    pub target_blue: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge: Option<PanelEdge>,
    pub assignments: Option<Vec<(Hash64, Hash64)>>,
    pub rows: Vec<(u64, Hash64, Qf1PanelOriginal)>,
}

impl SelectedPanelIntake {
    pub fn require_due(&self) -> io::Result<()> {
        if let Some(edge) = self.edge
            && (!edge.due || edge.blue < edge.floor || edge.blue != self.target_blue || edge.daa < self.tip_daa)
        {
            return Err(invalid("PANEL first selected close is not due"));
        }
        Ok(())
    }

    /// Direct-parent membership alone is ambiguous for a multi-parent template.
    /// The PALW state commitment includes the selected state's last block.
    pub fn check_close_template(&self, header: &crate::header::Header) -> io::Result<()> {
        self.require_due()?;
        if self.edge.is_some_and(|e| e.daa != header.daa_score) {
            return Err(invalid("PANEL candidate DAA changed after selected-edge review"));
        }
        if !header.direct_parents().contains(&self.tip) || header.palw_state_root != self.committed_root {
            return Err(invalid("PANEL template does not commit the reviewed selected parent state"));
        }
        if header.daa_score != self.review_daa || header.blue_score != self.target_blue {
            return Err(invalid("PANEL template scores differ from the reviewed close window"));
        }
        Ok(())
    }
}

/// Read the exact ordered intake for an operator preparing the common G14 close.
pub fn common_panel_intake(
    state: &PalwChainStateV2,
    parent: Hash64,
    chain: [u8; 64],
    close: Hash64,
    policy: Tb1PanelPolicy,
    tip_blue: u64,
    daa: u64,
) -> io::Result<(Tb1PanelPolicy, u64, Vec<(u64, Hash64, Qf1PanelOriginal)>)> {
    let target = common_panel_window(state, parent, chain, close, &policy, tip_blue, daa)?;
    let intake = state.qf1_panel_intake(close, parent).ok_or_else(|| invalid("missing selected PANEL intake"))?;
    let mut rows = Vec::new();
    for entry in intake {
        let (slot, claim, row) = entry.map_err(io::Error::other)?;
        if rows.len() >= usize::from(policy.max_originals) || daa >= row.deadline {
            return Err(invalid("PANEL intake exceeds policy capacity or contains an expired Original"));
        }
        rows.push((slot, claim, row));
    }
    Ok((policy, target, rows))
}

fn common_panel_window(
    state: &PalwChainStateV2,
    parent: Hash64,
    chain: [u8; 64],
    close: Hash64,
    policy: &Tb1PanelPolicy,
    tip_blue: u64,
    daa: u64,
) -> io::Result<u64> {
    let receipt = state.tb1_exec_close_receipt(close).ok_or_else(|| invalid("missing accepted EXEC close"))?;
    let epoch = state.tb1_common_prepared_epoch(receipt.preparation)?.ok_or_else(|| invalid("missing common preparation"))?;
    let pair = state.tb1_prepared_mining_pair(receipt.preparation, parent)?.ok_or_else(|| invalid("missing prepared PANEL round"))?;
    let panel = pair.panel();
    if panel.chain_id != chain
        || policy.seats != 1
        || replay_policy_id(1) != epoch.plan.rounds[1].freeze_policy
        || state.tb1_exec_certificate(close).is_none()
        || state.tb1_pending_exec_roots(close).is_none()
        || (!epoch.has_selected_joint() && tip_blue >= panel.close_blue_score)
        || daa >= panel.release_from_daa
        || policy.candidates.iter().any(|(id, _)| *id == actor_id(&MLDSA87VerificationKey::new(policy.material_provider)))
    {
        return Err(invalid("common G14 policy, selected EXEC or remaining close window differs"));
    }
    Ok(panel.close_blue_score)
}

/// Public closes can straddle activation. Their EXEC roots are retained only
/// when the EXEC close itself was processed under the new rules.
#[derive(Clone, Copy)]
pub enum PanelExecSource<'a> {
    History(&'a dyn ConsensusApi),
    Retained,
    RetainedOrHistorical(&'a dyn ConsensusApi),
}

pub fn verify_pinned_panel_close(
    clock: (&dyn ConsensusApi, &crate::config::params::Params),
    exec_source: PanelExecSource<'_>,
    policy_id: Hash64,
    chain: [u8; 64],
    parent: Hash64,
    state: &PalwChainStateV2,
    candidate: &Block,
    max_bytes: usize,
) -> io::Result<Option<(PanelCloseReceipt, RetainedPanelDraw)>> {
    pinned_panel_close(clock, exec_source, policy_id, chain, parent, state, candidate, max_bytes)?
        .map(|(close, draw)| Ok((close.verify_marker(candidate)?, draw)))
        .transpose()
}

pub fn pinned_panel_template_marker(
    clock: (&dyn ConsensusApi, &crate::config::params::Params),
    exec_source: PanelExecSource<'_>,
    policy_id: Hash64,
    chain: [u8; 64],
    parent: Hash64,
    state: &PalwChainStateV2,
    candidate: &Block,
    max_bytes: usize,
) -> io::Result<Option<[u8; 64]>> {
    Ok(pinned_panel_close(clock, exec_source, policy_id, chain, parent, state, candidate, max_bytes)?
        .map(|(close, _)| close.closure().commitment(parent)))
}

fn pinned_panel_close(
    clock: (&dyn ConsensusApi, &crate::config::params::Params),
    exec_source: PanelExecSource<'_>,
    policy_id: Hash64,
    chain: [u8; 64],
    parent: Hash64,
    state: &PalwChainStateV2,
    candidate: &Block,
    max_bytes: usize,
) -> io::Result<Option<(PanelCloseReceipt, RetainedPanelDraw)>> {
    let Some((close, policy, payload)) =
        pinned_panel_carrier(candidate, |close| panel_policy_for_accepted_exec(state, close, policy_id))?
    else {
        return Ok(None);
    };
    let policy_id = policy.id();
    let receipt = state.tb1_exec_close_receipt(close).ok_or_else(|| invalid("missing QF1 PANEL EXEC close"))?;
    let pair = state.tb1_prepared_mining_pair(receipt.preparation, parent)?.ok_or_else(|| invalid("missing QF1 PANEL preparation"))?;
    if pair.panel().chain_id != chain
        || pair.panel().close_blue_score > candidate.header.blue_score
        || candidate.header.daa_score >= pair.panel().release_from_daa
        || state.tb1_exec_certificate(close).is_none()
    {
        return Err(invalid("QF1 PANEL close outside the prepared round"));
    }
    if let Some(recovery) = state.tb1_initial_recovery()?
        && pair.panel().schedule_id == recovery.statement.successor.as_bytes()
        && (policy.seats != 1 || replay_policy_id(policy.seats) != recovery.plan.rounds[1].freeze_policy)
    {
        return Err(invalid("PANEL close differs from the signed successor G14 freeze policy"));
    }
    let provider = MLDSA87VerificationKey::new(policy.material_provider);
    let provider_id = actor_id(&provider);
    let is_candidate = |id| policy.candidates.iter().any(|&(actor, _)| actor == id);
    if is_candidate(provider_id) {
        return Err(invalid("QF1 PANEL provider also appears in candidate set"));
    }
    if let Some(epoch) = state.tb1_common_prepared_epoch(receipt.preparation)? {
        if policy.seats != 1 || replay_policy_id(policy.seats) != epoch.plan.rounds[1].freeze_policy {
            return Err(invalid("common PANEL policy differs from authorized G14 freeze"));
        }
        // The common cohort is drawn from eligible operators across roles.
        // Its VSS keys do not represent G14 identities. The draw checks the
        // Original's producer exclusion using the pinned PANEL policy.
    } else {
        let (exec, panel) =
            state.tb1_exec_panel_preparation(receipt.preparation, parent).ok_or_else(|| invalid("missing historical PANEL roster"))?;
        let exec_q = exec.qualification();
        let panel_q = panel.qualification();
        if exec_q
            .roster()
            .holder_keys
            .iter()
            .chain(panel_q.roster().holder_keys)
            .map(actor_id)
            .any(|id| is_candidate(id) || id == provider_id)
        {
            return Err(invalid("QF1 PANEL policy reuses a holder or provider identity"));
        }
    }
    let materials = checked_material_assignments(state, parent, chain, close, &policy, payload, candidate.header.daa_score)?;
    for &(original, _) in &materials {
        if state.gc2_common_g14_pool(original)?.is_some_and(|(_, pool)| pool.iter().any(|(actor, _)| *actor == provider_id)) {
            return Err(invalid("G14 material provider reuses a common Panel identity"));
        }
    }

    let legacy_history = match exec_source {
        PanelExecSource::History(native) => Some(native),
        PanelExecSource::Retained => None,
        PanelExecSource::RetainedOrHistorical(native) => state.tb1_pending_exec_roots(close).is_none().then_some(native),
    };
    let closure = if let Some(native) = legacy_history {
        let origin = native.get_block(close).map_err(io::Error::other)?;
        if origin.hash() != close {
            return Err(invalid("QF1 PANEL EXEC body differs from its close"));
        }
        ExecCloseCarrier::closure_from_block(&origin, max_bytes).map_err(|_| invalid("invalid QF1 PANEL EXEC carrier"))?
    } else {
        let roots = state.tb1_pending_exec_roots(close).ok_or_else(|| io::Error::other("missing pending EXEC roots"))?;
        super::freeze::Tb1MiningClosure {
            round: *pair.exec(),
            qual_root: pair.exec_qual(),
            consumer_set_root: roots.consumer_set,
            policy_root: roots.policy,
        }
    };
    let receipt = indexed_panel_close(
        Some(clock),
        parent,
        state,
        candidate,
        close,
        &closure,
        PanelCloseInputs { materials: &materials, candidates: &policy.candidates, draw_policy: replay_policy_id(policy.seats) },
    )?;
    let draw = RetainedPanelDraw {
        policy_id,
        candidates: policy.candidates,
        seats: policy.seats,
        originals: materials.len() as u8, // pinned_panel_carrier bounds this by MAX_ORIGINALS
    };
    Ok(Some((receipt, draw)))
}

/// Recover duties from the accepted close policy and the verified PANEL seed.
/// The indexed intake is frozen at the earlier close score.
pub fn draw_pinned_panel(
    legacy_history: Option<&dyn ConsensusApi>,
    policy_id: Hash64,
    state: &PalwChainStateV2,
    cert: &PanelCertificateReceipt,
    candidate_daa: u64,
) -> io::Result<Vec<PanelReplayDuty>> {
    let close = state.tb1_panel_close(cert.close).ok_or_else(|| invalid("missing accepted QF1 PANEL close"))?;
    let policy_id = panel_policy_for_accepted_exec(state, close.exec_close, policy_id);
    let draw = if let Some(native) = legacy_history {
        let block = native.get_block(cert.close).map_err(io::Error::other)?;
        let (exec_close, policy, assignments) =
            pinned_panel_carrier(&block, |_| policy_id)?.ok_or_else(|| invalid("accepted QF1 PANEL close has no pinned policy"))?;
        if block.hash() != cert.close || close.exec_close != exec_close {
            return Err(invalid("QF1 PANEL body differs from the accepted close"));
        }
        RetainedPanelDraw {
            policy_id,
            candidates: policy.candidates,
            seats: policy.seats,
            originals: (assignments.len() / ASSIGNMENT_BYTES) as u8,
        }
    } else {
        state.tb1_panel_draw_inputs(cert.close).ok_or_else(|| io::Error::other("missing retained QF1 PANEL draw inputs"))?
    };
    if draw.policy_id != policy_id
        || close.closure.commitment(close.parent) != cert.freeze_id
        || close.closure.policy_root != replay_policy_id(draw.seats).as_bytes()
    {
        return Err(invalid("QF1 PANEL draw differs from the accepted close"));
    }

    let mut intake = state.qf1_panel_intake(close.exec_close, cert.parent).ok_or_else(|| invalid("missing QF1 PANEL intake index"))?;
    let seed = Tb1BeaconSeed::from_retained(cert.seed);
    let mut draws = Vec::new();
    for _ in 0..draw.originals {
        let (_, original, row) =
            intake.next().ok_or_else(|| invalid("QF1 PANEL draw intake is incomplete"))?.map_err(io::Error::other)?;
        if candidate_daa >= row.deadline {
            continue;
        }
        // These exclusions belong to the Original's admission generation, even if
        // its certificate arrives after a protocol change.
        let common = state.gc2_common_g14_pool(original)?;
        let uses_common = common.is_some();
        let candidates = match common {
            Some((_, candidates)) if draw.seats == 1 => candidates,
            Some(_) => return Err(invalid("P2 Original requires one G14 replay seat")),
            None => {
                draw.eligible_candidates(state.qf1_winner_trace_descriptor(original).is_some(), state.g14_excluded_actors(original))?
            }
        };
        draws.push(
            PanelReplayCut {
                closure: &close.closure,
                close: cert.close,
                freeze_id: cert.freeze_id,
                original,
                original_block: row.original_block,
                deadline: row.deadline,
                candidates: &candidates,
                seats: draw.seats,
            }
            .draw_with_capital(cert.certificate, seed, uses_common)?,
        );
    }
    if intake.next().is_some() {
        return Err(invalid("QF1 PANEL draw intake differs from the recorded close"));
    }
    Ok(draws)
}

#[cfg(test)]
mod registration_capacity_tests {
    use super::*;

    #[test]
    fn winner_cannot_draw_from_the_historical_population_when_identity_is_missing() {
        let id = Hash64::from_u64_word;
        let draw = RetainedPanelDraw { policy_id: id(9), candidates: [(id(1), 2), (id(2), 3), (id(3), 4)], seats: 1, originals: 1 };
        assert!(draw.eligible_candidates(true, None).is_err());
        assert!(draw.eligible_candidates(true, Some((id(1), None))).is_err());
        assert_eq!(draw.eligible_candidates(true, Some((id(2), Some(id(1))))).unwrap(), vec![(id(3), 4)]);
        assert_eq!(draw.eligible_candidates(false, None).unwrap(), draw.candidates.to_vec());
        assert_eq!(draw.eligible_candidates(false, Some((id(1), None))).unwrap(), vec![(id(2), 3), (id(3), 4)]);
    }

    #[test]
    fn empty_panel_carrier_commits_the_close_and_has_no_material_assignments() {
        use crate::{header::Header, tx::Transaction};

        let mut policy = testnet12_panel_policy().unwrap();
        policy.candidates.sort_by_key(|(actor, _)| *actor);
        let pinned = policy.id();
        let close = Hash64::from_u64_word(17);
        let block = |payload| {
            let tx = Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload);
            Block::new(Header::from_precomputed_hash(Hash64::from_u64_word(18), vec![close]), vec![tx])
        };
        let payload = policy.carrier(close, &[]);
        let empty = block(payload.clone());
        let (actual, decoded, assignments) = pinned_panel_carrier(&empty, |_| pinned).unwrap().unwrap();
        assert_eq!(actual, close);
        assert_eq!(decoded.id(), pinned);
        assert!(assignments.is_empty());
        assert!(pinned_panel_carrier(&empty, |_| Hash64::default()).is_err());

        let mut truncated_assignment = payload;
        truncated_assignment.push(0);
        assert!(pinned_panel_carrier(&block(truncated_assignment), |_| pinned).is_err());
    }

    #[test]
    fn registration_requires_a_population_that_panel_close_can_accept() {
        let policy_id = crate::config::params::Params::palw_t12_public_panel_policy_id_v1();
        let mut policy = testnet12_panel_policy().unwrap();
        assert_eq!(policy.id(), policy_id);
        let close = Hash64::from_u64_word(17);
        let decode = |policy: &Tb1PanelPolicy| {
            let payload = policy.carrier(close, &[]);
            decode_panel_payload(&payload[PANEL_CLOSE_TAG.len()..], policy.id()).is_ok()
        };
        assert!(!decode(&policy));
        assert!(check_registration_capacity(&policy, Some(policy_id), 1).is_err());
        policy.candidates.sort_by_key(|(actor, _)| *actor);
        assert!(decode(&policy));
        for slots in [0, 1, 16] {
            check_registration_capacity(&policy, Some(policy.id()), slots).unwrap();
        }
        assert!(check_registration_capacity(&policy, Some(policy.id()), 17).is_err());
        assert!(check_registration_capacity(&policy, None, 1).is_err());
        assert!(check_registration_capacity(&policy, Some(policy_id), 1).is_err());
    }
}

#[cfg(test)]
mod selected_intake_tests {
    use super::*;

    #[test]
    fn multi_parent_template_must_commit_the_reviewed_state() {
        let id = Hash64::from_u64_word;
        let review = SelectedPanelIntake {
            tip: id(1),
            tip_daa: 10,
            review_daa: 11,
            committed_root: id(3),
            close: id(4),
            policy: id(5),
            target_blue: 20,
            edge: None,
            rows: vec![],
            assignments: Some(vec![]),
        };
        let mut header = crate::header::Header::from_precomputed_hash(id(6), vec![id(2), review.tip]);
        header.daa_score = review.review_daa;
        header.blue_score = review.target_blue;
        header.palw_state_root = id(7);
        assert!(review.check_close_template(&header).is_err());
        header.palw_state_root = review.committed_root;
        assert!(review.check_close_template(&header).is_ok());
        header.blue_score += 1;
        assert!(review.check_close_template(&header).is_err());
        let mut review = review;
        review.edge = Some(PanelEdge { floor: 20, blue: 21, daa: 11, due: false });
        review.target_blue = 21;
        assert!(review.check_close_template(&header).is_err());
        review.edge.as_mut().unwrap().due = true;
        assert!(review.check_close_template(&header).is_ok());
        review.edge.as_mut().unwrap().daa += 1;
        assert!(review.check_close_template(&header).is_err());
    }
}
