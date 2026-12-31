//! Native ROLE-selected key bindings using an explicit, finite two-owner policy.
//! Only existing operator keys are opened; no recovery or key generation runs here.
pub(super) mod deferred;
mod owner;
mod worker_split;
use super::{funding::bounded_packet, handover_votes, retain_once};
use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    config::params::Params,
    palw_state_v2::PalwChainStateV2,
    palw_tb1::{
        common_keys::{self, CommonDutyKeyBinding},
        rebootstrap::RecoveryPurpose,
        split_contract::{
            self,
            default_schedule::{self, DefaultScheduleProposal},
        },
        vss_public::successor_ready::CommonVssEpoch,
    },
};
use misaka_palw_remote::tb1_exposure::resident_authority::g14_transition;
use misaka_palw_remote::tb1_exposure::{
    common_keys as local_keys,
    resident_authority::{
        duty_keys::{DUTY_KEY_POLICY_FILE, DutyKeyPolicyTermsV1, SignedDutyKeyPolicyV1},
        successor_generation,
    },
};
pub(super) use owner::serve_owner;
use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
};

fn invalid(s: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s.to_string())
}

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
    pub(super) fn wire_format(&self) -> (&'static [u8; 8], usize) {
        if self.proposal.is_empty() {
            (common_keys::TAG, common_keys::PAYLOAD_LEN)
        } else {
            (common_keys::SCHEDULE_TAG, common_keys::SCHEDULE_PAYLOAD_LEN)
        }
    }
    pub(super) fn quote_packet(&self) -> Vec<u8> {
        let (tag, size) = self.wire_format();
        let mut out = vec![0; size];
        out[..8].copy_from_slice(tag);
        out
    }
}

pub(super) struct Worker {
    root: PathBuf,
    journal: PathBuf,
    params: Params,
    terms: DutyKeyPolicyTermsV1,
    id: Hash64,
    keys: [[u8; 2592]; 2],
    pub(super) transition: Option<g14_transition::Verified>,
    activation: Option<deferred::Cut>,
    intents: Vec<Intent>,
    pub(super) role_cursor: usize,
    pub(super) role_references: BTreeMap<(Hash64, u8), Option<Hash64>>,
}

/// Recheck the native contract at the selected point as well as on startup.
/// Never reinterpret the V7 or fast-final authority as a public KEY02 grant.
fn ordinary_scope(params: &Params, profile: Hash64, daa: u64) -> bool {
    use kaspa_consensus_core::{
        config::genesis::PALW_T12_GENESIS,
        network::{NetworkId, NetworkType},
        palw_tb1::stage_capacity::TESTNET12_INITIAL_POLICY,
    };
    params.net == NetworkId::with_suffix(NetworkType::Testnet, 12)
        && params.genesis.hash == PALW_T12_GENESIS.hash
        && params.palw_fast_final600.is_none()
        && params.isolated_gc2_profile().is_none()
        && params.palw_common_recovery_active_at(daa)
        && params.palw_tb1_common_roles_active_at(daa)
        && profile == TESTNET12_INITIAL_POLICY.id()
        && params.palw_tb1_stage_capacity_policy().is_some_and(|policy| policy.id() == profile)
}

fn check_profile(params: &Params, terms: &DutyKeyPolicyTermsV1) -> io::Result<()> {
    if terms.genesis != params.genesis.hash
        || terms.consensus_params != params.consensus_params_id()
        || terms.consensus_schedule != params.consensus_schedule_id()
        || match terms.version {
            1 => params.palw_fast_final600.is_none_or(|p| p.id() != terms.profile),
            2 => !params.is_paid_rolling_court_v7() || params.palw_fast_final600.is_some() || terms.profile != terms.genesis,
            3 => !ordinary_scope(params, terms.profile, terms.not_before_daa),
            4 => terms.check_isolated_generation(params, terms.not_before_daa).is_err(),
            _ => true,
        }
    {
        return Err(invalid("duty key authority changes its exact native profile"));
    }
    Ok(())
}

// The separate owner reopens custody on each poll. On an identical retry
// keep the directory sync (a previous persist may have been interrupted),
// without creating, writing and syncing a throwaway file on every tick.
fn retain_duty_record(directory: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    match bounded_packet(&directory.join(name), bytes.len())? {
        None => retain_once(directory, name, bytes),
        Some(saved) if saved == bytes => std::fs::File::open(directory)?.sync_all(),
        Some(_) => Err(invalid("conflicting stored duty record")),
    }
}

impl Worker {
    pub(super) fn open(root: &Path, params: &Params) -> io::Result<Option<Self>> {
        Self::open_in(root, root, params)
    }
    pub(super) fn open_in(root: &Path, journal: &Path, params: &Params) -> io::Result<Option<Self>> {
        let Some(raw) = bounded_packet(&journal.join(DUTY_KEY_POLICY_FILE), 65536)? else {
            return Ok(None);
        };
        let signed: SignedDutyKeyPolicyV1 = serde_json::from_slice(&raw)?;
        let keys = signed.verify()?;
        let id = signed.terms.id()?;
        let transition = if signed.terms.version == 3
            && params.palw_t12_g14_roles.is_some()
            && signed.terms.consensus_params != params.consensus_params_id()
        {
            let raw = bounded_packet(&journal.join(g14_transition::FILE), 1 << 20)?
                .ok_or_else(|| invalid("G14 change requires consent of incumbent owner, worker and payer"))?;
            let certificate: g14_transition::Supplement = serde_json::from_slice(&raw)?;
            let verified = certificate.verify(params, &signed)?;
            let mut prior = params.clone();
            prior.palw_t12_g14_roles = None;
            check_profile(&prior, &signed.terms)?;
            if !verified.permits(params, id, verified.operation())
                || bounded_packet(&journal.join("resident-duty-key-authority-v1"), 64)?.as_deref() != Some(id.as_byte_slice())
            {
                return Err(invalid("G14 transition requires the original retained duty"));
            }
            Some(verified)
        } else {
            check_profile(params, &signed.terms)?;
            None
        };
        signed.terms.check_replacement(params, Some(&keys[1]))?;
        let terms = signed.terms;
        retain_duty_record(journal, "resident-duty-key-authority-v1", id.as_byte_slice())?;
        let mut me = Self {
            root: root.into(),
            journal: journal.into(),
            params: params.clone(),
            terms,
            id,
            keys,
            transition,
            activation: deferred::restored_cut(journal)?,
            intents: Vec::new(),
            role_cursor: 0,
            role_references: BTreeMap::new(),
        };
        me.restore_intents()?;
        if let Some(scope) = transition {
            if me.intents.len() < usize::from(scope.checkpoint().bindings) {
                return Err(invalid("G14 transition lost a signed duty intent"));
            }
            retain_duty_record(journal, "resident-g14-transition-id-v1", scope.id().as_byte_slice())?;
        }
        Ok(Some(me))
    }
    fn restore_intents(&mut self) -> io::Result<()> {
        let root = &self.journal;
        let mut gap = false;
        for index in 0..self.terms.maximum_bindings {
            let Some(bytes) = bounded_packet(&root.join(self.name(usize::from(index), "intent")), 2048)? else {
                gap = true;
                if bounded_packet(&root.join(self.name(usize::from(index), "packet")), common_keys::SCHEDULE_PAYLOAD_LEN)?.is_some()
                    || self.key02_request(usize::from(index))?.is_some()
                    || bounded_packet(&root.join(self.name(usize::from(index), "worker-split")), 64)?.is_some()
                {
                    return Err(invalid("SigningStateUncertain: duty packet or request has no original intent"));
                }
                continue;
            };
            if gap {
                return Err(invalid("SigningStateUncertain: duty key journal has a gap"));
            }
            let intent: Intent = borsh::from_slice(&bytes)?;
            self.check_shape(&intent)?;
            if self.intents.iter().any(|old| old.parent_authority == intent.parent_authority || old.assignment == intent.assignment) {
                return Err(invalid("SigningStateUncertain: duty key journal repeats a predecessor"));
            }
            self.intents.push(intent);
        }
        Ok(())
    }
    pub(super) fn id(&self) -> Hash64 {
        self.id
    }
    pub(super) fn t12_standby_keys(&self) -> io::Result<[Hash64; 5]> {
        if self.terms.version != 3 || !self.edge_binding_allowed(self.terms.not_before_daa) {
            return Err(invalid("standby requires a public EDGE mandate"));
        }
        self.check_staged_custody()?;
        let [exec, panel, role] = self.terms.channels;
        Ok([common_keys::channel_commitment(&self.keys[0]), self.endpoint_id(), exec, panel, role])
    }
    pub(super) fn initial_fee_scope(&self) -> (Hash64, Hash64, Hash64) {
        (self.id(), self.terms.initial_assignment, self.terms.initial_authority)
    }
    pub(super) fn isolated_generation(&self) -> bool {
        self.terms.version == 4
    }
    pub(super) fn endpoint_id(&self) -> Hash64 {
        common_keys::channel_commitment(&self.keys[1])
    }
    pub(super) fn matches_operational_keys(&self, key: &[u8], channels: &[Hash64; 3]) -> bool {
        self.keys[1].as_slice() == key && &self.terms.channels == channels
    }
    pub(super) fn uses_v7_fee_pools(&self) -> bool {
        self.terms.version == 2
    }
    pub(super) fn original_binding(&self) -> bool {
        self.terms.version == 2 || self.staged_duty()
    }
    fn name(&self, index: usize, suffix: &str) -> String {
        format!("resident-duty-key-{}-{index}.{suffix}", self.id)
    }
    fn time(&self, daa: u64, fresh: bool) -> io::Result<()> {
        let end = if fresh { self.terms.expires_daa } else { self.terms.drain_until_daa };
        if !(self.terms.not_before_daa..end).contains(&daa) {
            return Err(invalid("finite duty key authority is outside its original DAA interval"));
        }
        Ok(())
    }
    pub(super) fn check_staged_funding(
        &self,
        mandates: &std::collections::HashSet<Hash64>,
        isolated_pools: bool,
        payer_window: Option<std::ops::Range<u64>>,
    ) -> io::Result<()> {
        if !self.staged_duty() {
            return Ok(());
        }
        if isolated_pools || self.activation.is_some() || !mandates.contains(&self.id) {
            return Err(invalid("staged duty requires its own payer mandate without isolated ROLE reserves"));
        }
        if let Some(scope) = self.terms.check_replacement(&self.params, Some(&self.keys[1]))?
            && payer_window.as_ref().is_none_or(|window| window.start > scope.service_from || window.end < scope.service_until)
        {
            return Err(invalid("replacement payer does not cover the new service window"));
        }
        if payer_window.is_none_or(|window| window.start.max(self.terms.not_before_daa) >= window.end.min(self.terms.expires_daa)) {
            return Err(invalid("staged duty and payer have no shared admission interval"));
        }
        Ok(())
    }
    /// The archive gate applies to new signatures, including interrupted intents.
    /// A saved payload may drain, but is still verified against the selected state.
    fn check_signing_window(&self, daa: u64, admission: bool, saved: bool) -> io::Result<()> {
        if self.staged_duty() && !saved && !admission {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        self.time(daa, self.original_binding() && !saved)
    }
    pub(super) fn check_standby_authority(&self, daa: u64, generation: u64) -> io::Result<()> {
        self.time(daa, true)?;
        self.terms.check_isolated_generation(&self.params, daa)?;
        if generation == 0
            || generation > u64::from(self.terms.maximum_successor_generations)
            || self.intents.len() >= usize::from(self.terms.maximum_bindings)
        {
            return Err(invalid("no remaining successor binding allowance"));
        }
        self.check_staged_custody()
    }
    pub(super) fn check_staged_custody(&self) -> io::Result<()> {
        if self.staged_duty() {
            super::read_key(&self.root.join("common-87-keys/storage.key"))?;
            self.check_local_keys()?;
        }
        Ok(())
    }
    pub(super) fn staged_duty(&self) -> bool {
        matches!(self.terms.version, 3 | 4)
    }
    fn edge_binding_allowed(&self, daa: u64) -> bool {
        use kaspa_consensus_core::palw_tb1::common_role::handover::generation::Rules;
        self.staged_scope(daa)
            && (self.isolated_generation()
                || (self.terms.version == 3
                    && self.terms.not_before_daa <= daa
                    && Rules::public_edge_active_at(&self.params, self.terms.not_before_daa)
                    && self.transition.map_or_else(
                        || check_profile(&self.params, &self.terms).is_ok(),
                        |scope| scope.permits(&self.params, self.id, scope.operation()),
                    )))
    }
    fn staged_scope(&self, daa: u64) -> bool {
        match self.terms.version {
            3 => ordinary_scope(&self.params, self.terms.profile, daa),
            4 => self.terms.check_isolated_generation(&self.params, daa).is_ok(),
            _ => false,
        }
    }
    fn check_local_keys(&self) -> io::Result<()> {
        use libcrux_ml_dsa::ml_dsa_87;
        if !self.split_worker()? {
            let owner = ml_dsa_87::generate_key_pair(local_keys::read_operator_seed(&self.root.join("resident-duty-owner-87.seed"))?);
            if owner.verification_key.as_slice() != self.keys[0] {
                return Err(invalid("existing owner or worker key differs from the finite duty policy"));
            }
        }
        let worker = ml_dsa_87::generate_key_pair(super::read_key(&self.root.join("common-87-keys/common-signing-87.seed"))?);
        if worker.verification_key.as_slice() != self.keys[1] {
            return Err(invalid("existing owner or worker key differs from the finite duty policy"));
        }
        for (index, purpose) in ["EXEC", "PANEL", "ROLE"].iter().enumerate() {
            let key = ml_dsa_87::generate_key_pair(super::read_key(
                &self.root.join(format!("common-87-keys/common-channel-{purpose}-87.seed")),
            )?);
            if common_keys::channel_commitment(key.verification_key.as_ref()) != self.terms.channels[index] {
                return Err(invalid("existing channel key differs from the finite duty policy"));
            }
        }
        Ok(())
    }
    fn check_shape(&self, intent: &Intent) -> io::Result<()> {
        if intent.seat >= 4
            || intent.generation == 0
            || intent.generation > self.terms.maximum_successor_generations
            || [intent.parent_assignment, intent.parent_authority, intent.assignment].contains(&Hash64::default())
        {
            return Err(invalid("duty intent changes its finite native scope"));
        }
        if self.original_binding() {
            if intent.terms != Hash64::default() || !intent.proposal.is_empty() {
                return Err(invalid("original duty intent cannot contain split terms or a proposal"));
            }
            return Ok(());
        }
        if intent.terms == Hash64::default() || intent.proposal.len() != default_schedule::PROPOSAL_BYTES {
            return Err(invalid("duty intent requires its complete authenticated proposal"));
        }
        let proposal: DefaultScheduleProposal = borsh::from_slice(&intent.proposal)?;
        if proposal.source_parent == Hash64::default() {
            return Err(invalid("duty intent lacks its selected source"));
        }
        Ok(())
    }
    fn permitted_generation(&self, state: &PalwChainStateV2, assignment: Hash64) -> io::Result<Option<u16>> {
        successor_generation(
            state,
            self.terms.initial_assignment,
            self.terms.initial_authority,
            assignment,
            self.terms.maximum_successor_generations,
        )
    }
    fn check_duty(&self, state: &PalwChainStateV2, assignment: Hash64, seat: usize, daa: u64) -> io::Result<()> {
        let duty = state
            .tb1_common_service_duty(assignment)
            .map_err(invalid)?
            .ok_or_else(|| invalid("successor has no native funded service duty"))?;
        let (operator, bond) = duty.seats.get(seat).ok_or_else(|| invalid("invalid successor seat"))?;
        let owner = state.bond(bond).ok_or_else(|| invalid("successor duty owner Bond unavailable"))?;
        if let Some(cut) = &self.activation {
            if cut.assignment != assignment || usize::from(cut.seat) != seat || cut.bond != bond.0 {
                return Err(invalid("selected duty differs from the retained activation"));
            }
        }
        if owner.operator_id != *operator
            || owner.pubkey.as_slice() != self.keys[0]
            || duty.exposure_sompi == 0
            || duty.exposure_sompi > self.terms.maximum_role_exposure_sompi
            || duty.service_until_exclusive > self.terms.maximum_service_until_daa
            || duty.evidence_until_exclusive > self.terms.maximum_evidence_until_daa
            || daa >= duty.service_until_exclusive
        {
            return Err(invalid("successor owner, exposure or original duty horizon exceeds its signed authority"));
        }
        Ok(())
    }
    // HCR acceptance uses the earlier predecessor boundary. A successor's
    // much longer liability window cannot authorize a late binding. Recompute
    // on every selected view, including when draining a restored intent.
    fn binding_end(&self, state: &PalwChainStateV2, epoch: &CommonVssEpoch) -> io::Result<Option<u64>> {
        if !self.staged_duty() {
            return Ok(None);
        }
        let duty = state
            .tb1_common_service_duty(epoch.assignment)
            .map_err(invalid)?
            .ok_or_else(|| invalid("missing ROLE predecessor duty"))?;
        Ok(Some(epoch.plan.rounds[2].deadline_exclusive_daa.min(duty.service_until_exclusive)))
    }
    pub(super) fn binding_open(end: Option<u64>, selected: u64, candidate: u64) -> io::Result<()> {
        if end.is_some_and(|until| selected >= until || candidate >= until) {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "ROLE predecessor certification window closed; retain original duty intent and await selected-state recovery",
            ));
        }
        Ok(())
    }
    /// After the last predecessor window, only the certified incoming duty can
    /// authorize an ordinary holder's epoch-start fee. Never extend the old duty.
    pub(super) fn incoming_phase(&self, deadlines: [u64; 3], daa: u64) -> bool {
        self.staged_duty() && deadlines.into_iter().all(|end| daa >= end)
    }
    fn incoming_seat(
        &self,
        generation: Option<u16>,
        assignment: Hash64,
        bindings: &[CommonDutyKeyBinding],
    ) -> io::Result<Option<usize>> {
        let Some(generation) = generation else {
            return Ok(None);
        };
        if !self.staged_duty()
            || generation == 0
            || generation > self.terms.maximum_successor_generations
            || bindings.len() != 4
            || assignment == Hash64::default()
        {
            return Err(invalid("incoming epoch outside the ordinary successor authority"));
        }
        let mut seat = None;
        for (index, binding) in bindings.iter().enumerate() {
            if binding.assignment != assignment || usize::from(binding.seat) != index {
                return Err(invalid("incoming key roster changed assignment or seat"));
            }
            if binding.signing_key != self.keys[1] {
                continue;
            }
            if binding.channels != self.terms.channels || seat.replace(index).is_some() {
                return Err(invalid("incoming worker has conflicting channels or multiple seats"));
            }
        }
        Ok(seat)
    }
    pub(super) fn incoming_epoch_start(
        &self,
        native: &dyn ConsensusApi,
        tip: Hash64,
        import: u64,
        epoch: &CommonVssEpoch,
        daa: u64,
    ) -> io::Result<Option<(usize, u16, Vec<u8>)>> {
        use kaspa_consensus_core::palw_tb1::common_role::handover;
        handover_votes::current(native, tip, import)?;
        self.time(daa, false)?;
        if !self.staged_scope(daa) || !self.incoming_phase(epoch.plan.rounds.each_ref().map(|r| r.deadline_exclusive_daa), daa) {
            return Ok(None);
        }
        let Some(parent) = epoch.authority_id else {
            return Ok(None);
        };
        // The native builder verifies the retained certificate, full signed
        // opening, service start, Blue lead, all four bindings and allocation.
        let Some(packet) = native.palw_tb1_epoch_start_payload(tip, epoch.assignment)? else {
            return Ok(None);
        };
        let round = epoch.round_ref(RecoveryPurpose::Role);
        if packet.len() != 8 + 64 + handover::authorization::OPENING_BYTES
            || !packet.starts_with(handover::TAG)
            || &packet[8..72] != round.as_byte_slice()
        {
            return Err(invalid("incoming epoch packet differs from the selected ROLE round"));
        }
        let mut checked = None;
        native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
            if checked.is_some()
                || state.last_point().is_none_or(|p| p.block != tip)
                || state.tb1_cohort_authority(epoch.assignment)? != Some(parent)
                || CommonVssEpoch::from_state(state)?.is_none_or(|current| {
                    current.assignment != epoch.assignment
                        || current.authority_id != Some(parent)
                        || current.activated_at != epoch.activated_at
                })
            {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            let [next, authority, _] = state.tb1_cohort_successor(parent)?.ok_or(io::ErrorKind::WouldBlock)?;
            let selected = state.tb1_common_role_assignment(round)?.ok_or(io::ErrorKind::WouldBlock)?;
            if state.tb1_cohort_authority(next)? != Some(authority) || selected.round != round || selected.freeze != next {
                return Err(invalid("incoming activation lost its certified parent or ROLE selection"));
            }
            checked = Some(None);
            let Some(generation) = self.permitted_generation(state, next)? else {
                return Ok(());
            };
            let mut bindings = Vec::with_capacity(4);
            for (i, elected) in selected.seats.iter().enumerate() {
                let binding = state.tb1_common_duty_keys(next, i as u8)?.ok_or(io::ErrorKind::WouldBlock)?;
                if binding.operator != elected.operator || binding.bond != elected.bond {
                    return Err(invalid("incoming key differs from the selected operator or Bond"));
                }
                bindings.push(binding);
            }
            let Some(seat) = self.incoming_seat(Some(generation), next, &bindings)? else {
                return Ok(());
            };
            self.check_duty(state, next, seat, daa)?;
            if state
                .tb1_mining_duty_backed(next, seat, daa, |p| native.get_virtual_utxo_entry(*p).map(|u| u.amount))
                .map_err(invalid)?
            {
                checked = Some(Some((seat, generation)));
            }
            Ok(())
        })?;
        handover_votes::current(native, tip, import)?;
        if native.get_virtual_daa_score() != daa {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(checked.ok_or(io::ErrorKind::WouldBlock)?.map(|(seat, generation)| (seat, generation, packet)))
    }
    pub(super) fn current_generation(
        &self,
        native: &dyn ConsensusApi,
        tip: Hash64,
        import: u64,
        epoch: &CommonVssEpoch,
    ) -> io::Result<Option<u16>> {
        handover_votes::current(native, tip, import)?;
        self.time(native.get_virtual_daa_score(), false)?;
        let Some(seat) = epoch.keys.iter().position(|k| k == &self.keys[1]) else {
            return Ok(None);
        };
        if !self.matches_operational_keys(&epoch.keys[seat], &epoch.channels[seat]) {
            return Err(invalid("current ROLE channels differ from authorized custody"));
        }
        let mut permitted = None;
        native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
            if permitted.is_some() {
                return Err(invalid("duplicate native role publication source"));
            }
            let allowed = self.permitted_generation(state, epoch.assignment)?;
            if allowed.is_some() {
                self.check_duty(state, epoch.assignment, seat, native.get_virtual_daa_score())?;
            }
            permitted = Some(allowed);
            Ok(())
        })?;
        handover_votes::current(native, tip, import)?;
        permitted.ok_or_else(|| io::ErrorKind::WouldBlock.into())
    }
    /// Only the first unbound seat proposes; subsequent seats open its native
    /// enrolled proposal. A moving tip cannot make four different schedules.
    pub(super) fn next_intent(
        &self,
        native: &dyn ConsensusApi,
        tip: Hash64,
        import: u64,
        new_payload_allowed: bool,
    ) -> io::Result<Option<Intent>> {
        handover_votes::current(native, tip, import)?;
        let mut found = None;
        let mut end = None;
        let mut edge_rules = None;
        let mut called = false;
        native.palw_tb1_read_schedule_state(tip, tip, &mut |state| {
            if called {
                return Err(invalid("duplicate duty key source"));
            }
            called = true;
            if state.last_point().is_none_or(|point| point.block != tip) {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            let Some(epoch) = CommonVssEpoch::from_state(state)? else {
                return Ok(());
            };
            let Some(generation) = self.permitted_generation(state, epoch.assignment)? else {
                return Ok(());
            };
            if generation >= self.terms.maximum_successor_generations {
                return Ok(());
            }
            let Some(parent_authority) = epoch.authority_id else {
                return Ok(());
            };
            let round = epoch.round_ref(RecoveryPurpose::Role);
            let Some(selected) = state.tb1_common_role_assignment(round)? else {
                return Ok(());
            };
            if selected.round != round || state.tb1_cohort_authority(epoch.assignment)? != Some(parent_authority) {
                return Err(invalid("successor selection differs from its active ROLE authority"));
            }
            let assignment = selected.freeze;
            let seats: Vec<_> = selected
                .seats
                .iter()
                .enumerate()
                .filter(|(_, s)| {
                    state.bond(&s.bond).is_some_and(|b| b.operator_id == s.operator && b.pubkey.as_slice() == self.keys[0])
                })
                .map(|(i, _)| i)
                .collect();
            if seats.is_empty() {
                return Ok(());
            }
            if seats.len() != 1 {
                return Err(invalid("one local owner cannot bind multiple selected ROLE seats"));
            }
            let seat = seats[0];
            if let Some(binding) = state.tb1_common_duty_keys(assignment, seat as u8)? {
                if binding.assignment != assignment
                    || usize::from(binding.seat) != seat
                    || binding.operator != selected.seats[seat].operator
                    || binding.bond != selected.seats[seat].bond
                    || !self.matches_operational_keys(&binding.signing_key, &binding.channels)
                {
                    return Err(invalid("native successor already bound different authorized keys"));
                }
                return Ok(());
            }
            // A predecessor certificate commits to all four keys. If this seat
            // appears unbound, never repair the discrepancy by signing again.
            if state.tb1_cohort_successor(parent_authority)?.is_some() {
                return Err(invalid("certified ROLE successor lacks its expected key binding"));
            }
            end = self.binding_end(state, &epoch)?;
            use kaspa_consensus_core::palw_tb1::common_role::{RoleSource, handover::generation::edge_contract::anchor::role_lock};
            let source = RoleSource::Common(epoch);
            if role_lock::applies(&self.params, state, &source)? {
                edge_rules = Some(self.params.palw_tb1_generation.ok_or(io::ErrorKind::WouldBlock)?.id());
            }
            let RoleSource::Common(epoch) = source else { return Err(io::ErrorKind::InvalidData.into()) };
            if let Some((index, old)) = self.intents.iter().enumerate().find(|(_, i)| i.parent_authority == parent_authority) {
                if old.assignment != assignment
                    || old.seat != seat as u8
                    || old.parent_assignment != epoch.assignment
                    || old.generation != generation + 1
                {
                    return Err(invalid("SigningStateUncertain: native successor differs from its original key intent"));
                }
                self.check_original_packet(index, old)?;
                let daa = native.get_virtual_daa_score();
                self.time(daa, false)?;
                let drain_only = !new_payload_allowed || daa >= self.terms.expires_daa;
                if self.staged_duty()
                    && (self.terms.version == 3 || drain_only)
                    && bounded_packet(&self.journal.join(self.name(index, "packet")), common_keys::PAYLOAD_LEN)?.is_none()
                {
                    if drain_only {
                        return Ok(());
                    }
                    match self.split_reply(index, old, false) {
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(()),
                        Err(e) => return Err(e),
                        Ok(_) => (),
                    }
                }
                found = Some(old.clone());
                return Ok(());
            }
            if !new_payload_allowed {
                return Ok(());
            }
            if !(self.terms.not_before_daa..self.terms.expires_daa).contains(&native.get_virtual_daa_score()) {
                return Ok(());
            }
            if self.intents.len() >= usize::from(self.terms.maximum_bindings) {
                return Err(invalid("finite successor key binding count exhausted"));
            }
            let point = state.last_point().filter(|p| p.block == tip).ok_or(io::ErrorKind::WouldBlock)?;
            self.check_duty(state, assignment, seat, native.get_virtual_daa_score())?;
            if self.original_binding() {
                self.check_original(state, assignment, point.daa_score)?;
                let intent = Intent {
                    parent_assignment: epoch.assignment,
                    parent_authority,
                    generation: generation + 1,
                    assignment,
                    seat: seat as u8,
                    terms: Hash64::default(),
                    proposal: Vec::new(),
                };
                self.check_unsigned_key02(&intent)?;
                found = Some(intent);
                return Ok(());
            }
            if !default_schedule::required_for_assignment(&self.params, state, assignment, point.daa_score)? {
                return Err(invalid("resident successor binding requires the adopted TB1KEY06 native schedule"));
            }
            for earlier in 0..seat {
                if state.tb1_common_duty_keys(assignment, earlier as u8)?.is_none() {
                    return Ok(());
                }
            }
            let proposal = default_schedule::derive(&self.params, state, assignment, point.daa_score)?;
            let terms = split_contract::proposal_signing_terms(&self.params, state, assignment, point.daa_score, &proposal, None)?;
            found = Some(Intent {
                parent_assignment: epoch.assignment,
                parent_authority,
                generation: generation + 1,
                assignment,
                seat: seat as u8,
                terms,
                proposal: borsh::to_vec(&proposal)?,
            });
            Ok(())
        })?;
        handover_votes::current(native, tip, import)?;
        if !called {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        // Both the operator and separate owner must reopen the same selected
        // booking before creating or replaying a KEY02 intent. No new authority
        // is inferred from the presence of a timing projection.
        if let Some(intent) = &found {
            if edge_rules.is_some() && !self.edge_binding_allowed(native.get_virtual_daa_score()) {
                return Ok(None);
            }
            if !super::edge_review::successor_binding(
                native,
                tip,
                import,
                intent.parent_assignment,
                intent.parent_authority,
                intent.assignment,
                edge_rules,
            )? {
                return Ok(None);
            }
        }
        if found.is_some() && end.is_some() {
            let (_, candidate) = native.palw_tb1_candidate_clock(tip)?;
            Self::binding_open(end, native.get_virtual_daa_score(), candidate)?;
            handover_votes::current(native, tip, import)?;
        }
        Ok(found)
    }
    fn check_original(&self, state: &PalwChainStateV2, assignment: Hash64, daa: u64) -> io::Result<()> {
        let valid = match self.terms.version {
            2 => self.params.is_paid_rolling_court_v7(),
            3 | 4 => self.staged_scope(daa),
            _ => false,
        };
        if !valid
            || common_keys::BindingConsent::requested(&self.params, state, assignment, daa, None)?
                != common_keys::BindingConsent::Original
        {
            return Err(invalid("native duty does not accept the original contract"));
        }
        Ok(())
    }
    fn check_live(
        &self,
        native: &dyn ConsensusApi,
        state: &PalwChainStateV2,
        intent: &Intent,
        proposal: Option<&DefaultScheduleProposal>,
        source: &PalwChainStateV2,
        candidate: Option<u64>,
    ) -> io::Result<()> {
        self.check_shape(intent)?;
        self.time(native.get_virtual_daa_score(), false)?;
        let Some(epoch) = CommonVssEpoch::from_state(state)? else {
            return Err(io::ErrorKind::WouldBlock.into());
        };
        if self.staged_duty() {
            Self::binding_open(
                self.binding_end(state, &epoch)?,
                native.get_virtual_daa_score(),
                candidate.ok_or(io::ErrorKind::WouldBlock)?,
            )?;
        }
        if epoch.assignment != intent.parent_assignment
            || epoch.authority_id != Some(intent.parent_authority)
            || self.permitted_generation(state, epoch.assignment)?.and_then(|n| n.checked_add(1)) != Some(intent.generation)
        {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let selected = state.tb1_common_role_assignment(epoch.round_ref(RecoveryPurpose::Role))?.ok_or(io::ErrorKind::WouldBlock)?;
        if selected.freeze != intent.assignment || selected.round != epoch.round_ref(RecoveryPurpose::Role) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let elected = &selected.seats[usize::from(intent.seat)];
        if state.bond(&elected.bond).is_none_or(|b| b.operator_id != elected.operator || b.pubkey.as_slice() != self.keys[0]) {
            return Err(invalid("native ROLE selection lost the authorized owner"));
        }
        if self.terms.version == 3
            && state
                .tb1_common_service_duty(intent.assignment)
                .map_err(invalid)?
                .is_none_or(|duty| duty.seats[usize::from(intent.seat)] != (elected.operator, elected.bond))
        {
            return Err(invalid("KEY02 service duty differs from the elected ROLE operator or Bond"));
        }
        if self.staged_duty() {
            let generation = self.permitted_generation(state, epoch.assignment)?.and_then(|g| g.checked_add(1));
            if generation != Some(intent.generation)
                || state.tb1_cohort_successor(intent.parent_authority)?.is_some()
                || state.tb1_common_duty_keys(intent.assignment, intent.seat)?.is_some()
            {
                return Err(invalid("staged duty intent no longer matches an unbound authorized generation"));
            }
        }
        self.check_duty(state, intent.assignment, usize::from(intent.seat), native.get_virtual_daa_score())?;
        if !state
            .tb1_mining_duty_backed(intent.assignment, usize::from(intent.seat), native.get_virtual_daa_score(), |p| {
                native.get_virtual_utxo_entry(*p).map(|u| u.amount)
            })
            .map_err(invalid)?
        {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let daa = state.last_point().ok_or(io::ErrorKind::WouldBlock)?.daa_score;
        let Some(proposal) = proposal else {
            return self.check_original(state, intent.assignment, daa);
        };
        if split_contract::proposal_signing_terms(&self.params, state, intent.assignment, daa, proposal, Some(source))? != intent.terms
        {
            return Err(invalid("successor schedule changed after its original duty intent"));
        }
        Ok(())
    }
    fn reserve_intent(&mut self, intent: &Intent, daa: u64) -> io::Result<usize> {
        self.check_shape(intent)?;
        if let Some(index) = self.intents.iter().position(|old| old.parent_authority == intent.parent_authority) {
            self.time(daa, false)?;
            return if self.intents[index] == *intent {
                Ok(index)
            } else {
                Err(invalid("SigningStateUncertain: successor key intent already differs"))
            };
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
        {
            return Err(invalid("finite duty key signature or retained-byte allowance exhausted"));
        }
        let index = self.intents.len();
        retain_once(&self.journal, &self.name(index, "intent"), &borsh::to_vec(intent)?)?;
        self.intents.push(intent.clone());
        Ok(index)
    }
    // An isolated v4 intent is the last durable boundary before invoking the
    // owner and worker. Never recreate either signature after a crash. Check
    // before selecting/pinning any payment, and again at the signing boundary.
    fn check_original_packet(&self, index: usize, intent: &Intent) -> io::Result<()> {
        if !self.isolated_generation() {
            return Ok(());
        }
        let (tag, len) = intent.wire_format();
        let packet = bounded_packet(&self.journal.join(self.name(index, "packet")), len)?;
        if packet.is_none_or(|raw| raw.len() != len || !raw.starts_with(tag))
            || bounded_packet(&self.journal.join(self.name(index, "intent")), 2048)? != Some(borsh::to_vec(intent)?)
        {
            return Err(invalid("SigningStateUncertain: retain original duty reservation until custody reconciles the packet"));
        }
        Ok(())
    }
    // Serialize local v3 Holders sharing custody across the check, both
    // signing stages and publication of the only original packet.
    fn lock_key02(&self) -> io::Result<Option<std::fs::File>> {
        use std::os::fd::AsRawFd;
        if self.terms.version != 3 {
            return Ok(None);
        }
        let directory = std::fs::File::open(&self.root)?;
        // SAFETY: the returned File owns the descriptor until the guard drops.
        if unsafe { libc::flock(directory.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Some(directory))
    }
    // Only requests produced here are passed to the owner. A file left by
    // a prior attempt is evidence for reconciliation, never signing input.
    fn key02_request(&self, index: usize) -> io::Result<Option<Vec<u8>>> {
        if self.terms.version != 3 {
            return Ok(None);
        }
        bounded_packet(&self.journal.join(self.name(index, "request")), local_keys::COMMON_ROLE_KEY_PROOF_BYTES)
    }
    fn check_owner_request(&self, index: usize, intent: &Intent, binding: &CommonDutyKeyBinding, request: &[u8]) -> io::Result<()> {
        if self.terms.version != 3
            || self.intents.get(index) != Some(intent)
            || binding.assignment != intent.assignment
            || binding.seat != intent.seat
            || !self.matches_operational_keys(&binding.signing_key, &binding.channels)
            || bounded_packet(&self.journal.join(self.name(index, "intent")), 2048)? != Some(borsh::to_vec(intent)?)
            || self.key02_request(index)?.as_deref() != Some(request)
            || bounded_packet(&self.journal.join(self.name(index, "packet")), common_keys::PAYLOAD_LEN)?.is_some()
        {
            return Err(invalid("SigningStateUncertain: KEY02 owner request differs from the retained duty"));
        }
        Ok(())
    }
    // The common key helper syncs the body in custody immediately before
    // signing. A v3 intent alone can resume, but after that write a missing
    // packet cannot be distinguished from the loss of a signed original.
    fn check_unsigned_key02(&self, intent: &Intent) -> io::Result<()> {
        if self.terms.version == 3 {
            let name = format!("common-role-keys-{}-{}", intent.assignment, intent.seat);
            let index = self.intents.iter().position(|old| old == intent).unwrap_or(self.intents.len());
            if bounded_packet(&self.root.join(name), common_keys::BODY_LEN)?.is_some() || self.key02_request(index)?.is_some() {
                return Err(invalid("SigningStateUncertain: retained KEY02 body or request requires its original signed packet"));
            }
        }
        Ok(())
    }
    fn signing_record(&mut self, intent: &Intent, daa: u64, admission: bool) -> io::Result<(usize, Option<Vec<u8>>)> {
        let existing = self.intents.iter().position(|old| old == intent);
        if let Some(index) = existing {
            self.check_original_packet(index, intent)?;
        } else if self.staged_duty() {
            self.check_signing_window(daa, admission, false)?;
            self.check_unsigned_key02(intent)?;
            self.check_staged_custody()?;
        }
        let index = self.reserve_intent(intent, daa)?;
        if self.staged_duty() && bounded_packet(&self.journal.join(self.name(index, "intent")), 2048)? != Some(borsh::to_vec(intent)?)
        {
            return Err(invalid("SigningStateUncertain: original duty intent missing or changed"));
        }
        let saved = bounded_packet(&self.journal.join(self.name(index, "packet")), common_keys::SCHEDULE_PAYLOAD_LEN)?;
        if self.isolated_generation() && existing.is_some() != saved.is_some() {
            return Err(invalid("SigningStateUncertain: inconsistent isolated duty packet and intent"));
        }
        self.check_signing_window(daa, admission, saved.is_some())?;
        if saved.is_none() {
            // Even a complete exchange packet is fresh intake until it has
            // passed the native checks and is durable in the private journal.
            return Ok((index, self.split_reply(index, intent, true)?));
        }
        Ok((index, saved))
    }
    /// The caller prices an actual spendable fee input before this method.
    /// A saved intent owns its proposal after restart or a moving selected tip.
    pub(super) fn sign(
        &mut self,
        native: &dyn ConsensusApi,
        tip: Hash64,
        import: u64,
        intent: &Intent,
        admission: bool,
        clock: super::funding::CandidateGuard,
    ) -> io::Result<Vec<u8>> {
        clock.check(native)?;
        let candidate = if self.staged_duty() { Some(native.palw_tb1_candidate_clock(tip)?.1) } else { None };
        clock.check(native)?;
        let proposal: Option<DefaultScheduleProposal> =
            if intent.proposal.is_empty() { None } else { Some(borsh::from_slice(&intent.proposal)?) };
        let expected = proposal.as_ref().map(|_| intent.terms);
        let mut result = None;
        let mut sign_at = |state: &PalwChainStateV2, source: &PalwChainStateV2| {
            if result.is_some() {
                return Err(invalid("duplicate duty signing source"));
            }
            if self.terms.version == 3 && state.last_point().is_none_or(|point| point.block != tip) {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            self.check_live(native, state, intent, proposal.as_ref(), source, candidate)?;
            handover_votes::current(native, tip, import)?;
            clock.check(native)?;
            let (index, saved) = self.signing_record(intent, native.get_virtual_daa_score(), admission)?;
            let _custody_guard = if saved.is_none() { self.lock_key02()? } else { None };
            let payload = if let Some(payload) = &saved {
                let network = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
                    self.params.net.to_string().as_bytes(),
                    Some(self.params.genesis.hash),
                );
                let checked = CommonDutyKeyBinding::verify_at_with_source(
                    &self.params,
                    payload,
                    state,
                    network,
                    state.last_point().ok_or(io::ErrorKind::WouldBlock)?.daa_score,
                    proposal.as_ref().map(|_| source),
                )
                .map_err(invalid)?;
                let binding = checked.binding();
                if !payload.starts_with(intent.wire_format().0)
                    || binding.assignment != intent.assignment
                    || binding.seat != intent.seat
                    || binding.signing_key != self.keys[1]
                    || binding.channels != self.terms.channels
                    || self.key02_request(index)?.is_some_and(|req| !local_keys::matches_key02_request(&req, payload))
                {
                    return Err(invalid("saved duty key packet changes its signed intent or request"));
                }
                payload.clone()
            } else {
                if self.staged_duty() {
                    self.check_staged_custody()?;
                } else {
                    self.check_local_keys()?;
                }
                let separate = self.arm_split(index, intent)?;
                handover_votes::current(native, tip, import)?;
                self.check_signing_window(native.get_virtual_daa_score(), admission, false)?;
                clock.check(native)?;
                let owner = self.root.join("resident-duty-owner-87.seed");
                let payload = if self.terms.version == 3 {
                    // Both modes first retain exactly the same proofs of possession.
                    let request =
                        local_keys::prepare_common_role_key_proofs(&self.params, state, intent.assignment, intent.seat, &self.root)
                            .map_err(invalid)?;
                    retain_once(&self.journal, &self.name(index, "request"), &request)?;
                    if separate {
                        self.check_live(native, state, intent, None, state, candidate)?;
                        handover_votes::current(native, tip, import)?;
                        self.check_signing_window(native.get_virtual_daa_score(), admission, false)?;
                        clock.check(native)?;
                        // Even a response already present must re-enter the
                        // saved-payload verification path on the next tick.
                        self.split_reply(index, intent, true)?;
                        return Err(io::ErrorKind::WouldBlock.into());
                    }
                    if self.split_worker()? {
                        return Err(invalid("duty custody changed during preparation"));
                    }
                    local_keys::authorize_checked_key02(
                        &self.params,
                        state,
                        intent.assignment,
                        intent.seat,
                        &owner,
                        &self.root,
                        &request,
                        |binding| {
                            self.check_owner_request(index, intent, binding, &request)?;
                            self.check_live(native, state, intent, None, state, candidate)?;
                            handover_votes::current(native, tip, import)?;
                            self.check_signing_window(native.get_virtual_daa_score(), admission, false)?;
                            clock.check(native)
                        },
                    )
                    .map_err(invalid)?
                } else {
                    local_keys::sign_common_role_keys_with_proposal(
                        &self.params,
                        state,
                        intent.assignment,
                        intent.seat,
                        &owner,
                        &self.root,
                        expected,
                        proposal.as_ref(),
                        proposal.as_ref().map(|_| source),
                    )
                    .map_err(invalid)?
                };
                // The existing helper checks actual native Bond ownership;
                // the policy also pins all four existing operational keys.
                let body: CommonDutyKeyBinding = borsh::from_slice(&payload[8..8 + common_keys::BODY_LEN])?;
                if body.signing_key != self.keys[1] || body.channels != self.terms.channels {
                    return Err(invalid("runtime keyset differs from explicit duty policy"));
                }
                payload
            };
            // A verified read may itself report a view change after the callback.
            // Preserve the only signed copy before returning control to it.
            retain_duty_record(&self.journal, &self.name(index, "packet"), &payload)?;
            result = Some(payload);
            Ok(())
        };
        if let Some(bound) = &proposal {
            native.palw_tb1_read_schedule_state(tip, bound.source_parent, &mut |source| {
                native.palw_tb1_read_schedule_state(tip, tip, &mut |state| sign_at(state, source))
            })?;
        } else {
            native.palw_tb1_read_schedule_state(tip, tip, &mut |state| sign_at(state, state))?;
        }
        let payload = result.ok_or(io::ErrorKind::WouldBlock)?;
        handover_votes::current(native, tip, import)?;
        if !native.palw_tb1_check_duty_key_packet(tip, intent.assignment, intent.seat, &payload)? {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        clock.check(native)?;
        Ok(payload)
    }
}

#[cfg(test)]
pub(super) mod tests;
