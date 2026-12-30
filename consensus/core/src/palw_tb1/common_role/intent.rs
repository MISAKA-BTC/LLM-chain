//! Pre-draw ROLE consent. These signatures cannot authorize a duty or a payment.
pub mod succession;

use super::{CommonRoleSeat, CommonRoleTerms, RoleSource, digest, handover::generation::Rules};
use crate::{
    Hash64,
    config::params::Params,
    palw_state_v2::{PalwChainStateV2, palw_operator_id_v2},
    palw_tb1::{
        common_keys::{CommonDutyKeyBinding, channel_commitment},
        signatures,
    },
    tx::TransactionOutpoint,
};
use borsh::{BorshDeserialize, BorshSerialize};
use libcrux_ml_dsa::ml_dsa_87::MLDSA87VerificationKey;
use std::io;

pub const JOIN: &[u8; 8] = b"TB1RIN01";
pub const WITHDRAW: &[u8; 8] = b"TB1ROU01";
pub const OWNER: &[u8] = b"MISAKA/TB1/intent/owner/v1";
pub const OPERATOR: &[u8] = b"MISAKA/TB1/intent/operator/v1";
pub const PURPOSES: [&[u8]; 4] =
    [b"MISAKA/TB1/intent/duty/v1", b"MISAKA/TB1/intent/exec/v1", b"MISAKA/TB1/intent/panel/v1", b"MISAKA/TB1/intent/role/v1"];
const STATEMENT: usize = 8 + 64 * 2 + 164 + 132 + 4 * 64;
pub const WITHDRAW_LEN: usize = STATEMENT + 4627;
pub const JOIN_LEN: usize = WITHDRAW_LEN + 5 * (2592 + 4627);
pub(crate) const ROSTER: &[u8; 8] = b"TB1RIV01";
pub(crate) const LOCK: &[u8; 8] = b"TB1RIK01";

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid TB1 candidate consent or enrollment window")
}

pub fn is_control(payload: &[u8]) -> bool {
    payload.starts_with(JOIN) || payload.starts_with(WITHDRAW)
}

pub fn framed(payload: &[u8]) -> bool {
    (payload.starts_with(JOIN) && payload.len() == JOIN_LEN) || (payload.starts_with(WITHDRAW) && payload.len() == WITHDRAW_LEN)
}

/// One intent occupies the only lifecycle slot. The fee payer and actual
/// storage mass are checked separately by native transaction admission.
pub(super) fn fits_partition(params: &Params, limits: [u64; 6]) -> bool {
    use crate::palw_native_carriage_v22::{NativeCarriageMassParamsV22, NativeCarrierEnvelopeV22};
    let native = NativeCarriageMassParamsV22::from_consensus_params(params);
    let payload = JOIN_LEN as u64;
    let envelope =
        NativeCarrierEnvelopeV22 { max_payload_bytes: payload, ..crate::palw_tb1::winner_capacity::funded_control_envelope() };
    let Ok(mass) = native.non_contextual_envelope(&envelope) else { return false };
    mass.max() <= crate::palw_mode_v2::PALW_MIRRORED_STANDARD_TX_MASS
        && mass.max() <= native.max_block_mass
        && mass.compute_mass <= limits[0]
        && mass.transient_mass <= limits[1]
        && limits[2] >= 6
        && limits[3] >= payload
        && limits[4] >= payload
}

/// Both the vector (including withdrawn rows) and the four winning commitments
/// are charged against the same ROLE reserve as the generation and restart.
pub(crate) fn charge(max: u32) -> u64 {
    const FRAME: u64 = 1 + 4 + 8 + 64 + 4;
    2 * FRAME + 4 + u64::from(max) * (132 + 4 * 64 + 1) + 4 * 64
}

#[derive(Clone, BorshSerialize, BorshDeserialize)]
pub struct Statement {
    pub network: Hash64,
    pub round: Hash64,
    pub terms: CommonRoleTerms,
    pub participant: CommonRoleSeat,
    /// Duty signing key followed by the EXEC, PANEL and ROLE channel keys.
    pub keys: [Hash64; 4],
}

impl Statement {
    /// The tag is signed too. A withdrawal needs only the owner's signature,
    /// so a failed or uncooperative operator cannot block it.
    pub fn message(&self, withdrawing: bool) -> Vec<u8> {
        let mut out = if withdrawing { WITHDRAW } else { JOIN }.to_vec();
        self.serialize(&mut out).expect("fixed TB1 consent");
        out
    }
}

#[derive(Clone, PartialEq, Eq, BorshDeserialize, BorshSerialize)]
pub(crate) struct Entry {
    participant: CommonRoleSeat,
    keys: [Hash64; 4],
    withdrawn: bool,
}

impl Entry {
    pub(super) fn operator(&self) -> Hash64 {
        self.participant.operator
    }
    fn matches_candidate(&self, seat: CommonRoleSeat, keys: &[Hash64; 4]) -> bool {
        self.allows(seat) && &self.keys == keys
    }
    pub(super) fn allows(&self, seat: CommonRoleSeat) -> bool {
        !self.withdrawn && self.participant == seat
    }
}

fn reduce(rows: &mut Vec<Entry>, entry: Entry, max: u32) -> io::Result<()> {
    let index = rows.binary_search_by_key(&entry.participant.operator, |e| e.participant.operator);
    if entry.withdrawn {
        let old = &mut rows[index.map_err(|_| invalid())?];
        if !old.allows(entry.participant) || old.keys != entry.keys {
            return Err(invalid());
        }
        old.withdrawn = true;
    } else {
        let at = index.err().ok_or_else(invalid)?;
        if rows.len() >= max as usize
            || entry.keys.contains(&Hash64::default())
            || entry.keys.iter().enumerate().any(|(i, k)| entry.keys[..i].contains(k))
            || rows.iter().any(|e| e.participant.bond == entry.participant.bond || e.keys.iter().any(|key| entry.keys.contains(key)))
        {
            return Err(invalid());
        }
        rows.insert(at, entry);
    }
    Ok(())
}

pub fn key_id(keys: &[Hash64; 4]) -> Hash64 {
    digest(b"MISAKA/TB1/intent/keys/v1", &borsh::to_vec(keys).expect("four keys"))
}

pub fn binding_keys(binding: &CommonDutyKeyBinding) -> [Hash64; 4] {
    let [exec, panel, role] = binding.channels;
    [channel_commitment(&binding.signing_key), exec, panel, role]
}

pub(crate) fn matches(binding: &CommonDutyKeyBinding, locked: &[Hash64; 4]) -> bool {
    locked.get(usize::from(binding.seat)) == Some(&key_id(&binding_keys(binding)))
}

pub(crate) fn lock(rows: &[Entry], seats: &[CommonRoleSeat; 4]) -> io::Result<[Hash64; 4]> {
    let mut result = [Hash64::default(); 4];
    for (out, seat) in result.iter_mut().zip(seats) {
        *out = key_id(&rows.iter().find(|e| e.allows(*seat)).ok_or_else(invalid)?.keys);
    }
    Ok(result)
}

/// Reopen an intent-bound election for local signing or observation.
/// A missing lock must not select the earlier sequential KEY workflow.
/// The lock is derived in election order, not roster order. It grants
/// neither a signature nor a replacement for a missing selected receipt.
pub fn verify_elected_lock(state: &PalwChainStateV2, selected: &super::CommonRoleAssignment) -> io::Result<()> {
    let rows = state.tb1_role_intents(selected.round)?.ok_or_else(invalid)?;
    verify_lock(&rows, &selected.seats, state.tb1_role_key_lock(selected.freeze)?)
}

fn verify_lock(rows: &[Entry], seats: &[CommonRoleSeat; 4], saved: Option<[Hash64; 4]>) -> io::Result<()> {
    let saved = saved.ok_or_else(invalid)?;
    if rows.windows(2).any(|w| w[0].operator() >= w[1].operator())
        || seats.iter().enumerate().any(|(i, s)| seats[..i].iter().any(|p| p.operator == s.operator || p.bond == s.bond))
        || lock(rows, seats)? != saved
    {
        return Err(invalid());
    }
    Ok(())
}

#[derive(Clone)]
pub struct Verified {
    parent: Hash64,
    block: Hash64,
    blue: u64,
    daa: u64,
    round: Hash64,
    prior: Vec<Entry>,
    next: Vec<Entry>,
}

impl Verified {
    pub(crate) fn take(
        self,
        state: &PalwChainStateV2,
        parent: Option<Hash64>,
        block: Hash64,
        blue: u64,
        daa: u64,
    ) -> io::Result<(Hash64, Vec<Entry>)> {
        if parent != Some(self.parent)
            || (block, blue, daa) != (self.block, self.blue, self.daa)
            || state.tb1_common_role_freeze(self.round)?.is_some()
            || state.tb1_role_intents(self.round)?.unwrap_or_default() != self.prior
            || RoleSource::selected(state)?.is_none_or(|s| s.round() != self.round)
        {
            return Err(invalid());
        }
        Ok((self.round, self.next))
    }
}

fn check(key: &[u8; 2592], signature: &[u8], message: &[u8], domain: &[u8]) -> io::Result<()> {
    if *key == [0; 2592] || !signatures::verify(&MLDSA87VerificationKey::new(*key), signature, message, domain) {
        return Err(invalid());
    }
    Ok(())
}

pub const REQUEST_LEN: usize = JOIN_LEN - 4627;

impl Statement {
    pub fn id(&self) -> Hash64 {
        digest(b"MISAKA/TB1/intent/request/v1", &self.message(false))
    }

    /// A retained withdrawal closes this operator's slot on the selected branch.
    pub fn already_recorded(&self, state: &PalwChainStateV2) -> io::Result<bool> {
        Ok(state.tb1_role_intents(self.round)?.is_some_and(|rows| rows.iter().any(|e| e.operator() == self.participant.operator)))
    }

    /// Read only. Occupancy alone includes withdrawals and cannot identify
    /// the operator's original duty keys after a branch replacement.
    pub fn active_on(&self, state: &PalwChainStateV2) -> io::Result<bool> {
        Ok(state.tb1_role_intents(self.round)?.is_some_and(|rows| {
            rows.iter().any(|entry| entry.matches_candidate(self.participant, &self.keys))
        }))
    }

    fn transition(&self, state: &PalwChainStateV2, withdrawn: bool) -> io::Result<(Vec<Entry>, Vec<Entry>)> {
        if state.tb1_common_role_freeze(self.round)?.is_some() {
            return Err(invalid());
        }
        let prior = state.tb1_role_intents(self.round)?.unwrap_or_default();
        let mut next = prior.clone();
        reduce(&mut next, Entry { participant: self.participant, keys: self.keys, withdrawn }, self.terms.max_candidates)?;
        Ok((prior, next))
    }

    /// Static preflight for signers. Only the native reader can check unspent
    /// collateral after all candidate inputs and mint a Verified transition.
    pub fn review(&self, params: &Params, state: &PalwChainStateV2, blue: u64, daa: u64, withdrawn: bool) -> io::Result<()> {
        self.admit(params, state, blue, daa, withdrawn).map(|_| ())
    }

    fn admit(
        &self,
        params: &Params,
        state: &PalwChainStateV2,
        blue: u64,
        daa: u64,
        withdrawn: bool,
    ) -> io::Result<(Vec<Entry>, Vec<Entry>)> {
        let network = crate::palw_attempt_v2::palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
        let terms = &self.terms;
        if network != self.network || !params.palw_tb1_common_roles_active_at(daa) {
            return Err(invalid());
        }
        let source = RoleSource::selected(state)?.ok_or_else(invalid)?;
        let schedule = source.schedule();
        let rules = Rules::selected(params, state, &source, terms, daa)?.filter(|r| r.candidate_intent).ok_or_else(invalid)?;
        if source.round() != self.round
            || blue >= schedule.vss_and_freeze_blue[5]
            || !super::valid_terms(params, &source, terms, daa)
            || !super::generation_fits(params, &source, terms, rules)
        {
            return Err(invalid());
        }
        terms.check_candidate_storage(params).map_err(|_| invalid())?;
        terms.check_release_storage_at(params, daa).map_err(|_| invalid())?;
        let bond = state.bond(&self.participant.bond).ok_or_else(invalid)?;
        let point = state.last_point().ok_or_else(invalid)?;
        let owner = bond.pubkey.as_slice().try_into().map_err(|_| invalid())?;
        if self.keys.contains(&channel_commitment(owner))
            || bond.operator_id != self.participant.operator
            || (!withdrawn
                && !super::eligible_collateral(params, state, &self.participant.bond, bond, point.daa_score, terms.exposure_sompi))
        {
            return Err(invalid());
        }
        self.transition(state, withdrawn)
    }

    /// Authenticate a detached operator request before asking the owner to sign.
    pub fn request(bytes: &[u8]) -> io::Result<Self> {
        if bytes.len() != REQUEST_LEN || !bytes.starts_with(JOIN) {
            return Err(invalid());
        }
        let (message, proofs) = bytes.split_at(STATEMENT);
        let statement: Self = borsh::from_slice(&message[8..]).map_err(|_| invalid())?;
        statement.check_operator(message, proofs)?;
        Ok(statement)
    }

    fn check_operator(&self, message: &[u8], proofs: &[u8]) -> io::Result<()> {
        if proofs.len() != 5 * (2592 + 4627) {
            return Err(invalid());
        }
        let (signed_operator, workers) = proofs.split_at(2592 + 4627);
        let (operator, signature) = signed_operator.split_first_chunk::<2592>().ok_or_else(invalid)?;
        if palw_operator_id_v2(operator) != self.participant.operator || self.keys.contains(&channel_commitment(operator)) {
            return Err(invalid());
        }
        check(operator, signature, message, OPERATOR)?;
        self.check_workers(message, workers)
    }

    /// Detached possession bundle for a separate owner who also operates the
    /// bond. Never a valid registration until both other signatures are present.
    pub fn check_workers(&self, message: &[u8], rows: &[u8]) -> io::Result<()> {
        if rows.len() != 4 * (2592 + 4627) || message != self.message(false).as_slice() {
            return Err(invalid());
        }
        for ((row, key), domain) in rows.chunks_exact(2592 + 4627).zip(self.keys).zip(PURPOSES) {
            let (public, signature) = row.split_first_chunk::<2592>().ok_or_else(invalid)?;
            if channel_commitment(public) != key {
                return Err(invalid());
            }
            check(public, signature, message, domain)?;
        }
        Ok(())
    }
}

/// Branch-local counters. Only the actual freeze additionally checks live
/// outpoints. A withdrawal remains counted against the signed storage cap.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub round: Hash64,
    pub freeze_policy: Hash64,
    pub registered: usize,
    pub withdrawn: usize,
    pub live_consents: usize,
    pub frozen_candidates: Option<usize>,
    pub assigned: bool,
    pub registered_seat_keys: usize,
}

pub fn status(state: &PalwChainStateV2, round: Hash64) -> io::Result<Status> {
    let freeze = state.tb1_common_role_freeze(round)?;
    let policy = match &freeze {
        Some(f) => f.terms.policy_root(),
        None => RoleSource::selected(state)?.filter(|r| r.round() == round).ok_or_else(invalid)?.schedule().freeze_policy,
    };
    let rows = state.tb1_role_intents(round)?.unwrap_or_default();
    let withdrawn = rows.iter().filter(|e| e.withdrawn).count();
    let assignment = state.tb1_common_role_assignment(round)?;
    let mut registered_seat_keys = 0;
    if let Some(a) = &assignment {
        for seat in 0..4 {
            if state.tb1_common_duty_keys(a.freeze, seat)?.is_some() {
                registered_seat_keys += 1;
            }
        }
    }
    Ok(Status {
        round,
        freeze_policy: policy,
        registered: rows.len(),
        withdrawn,
        live_consents: rows.len() - withdrawn,
        frozen_candidates: freeze.map(|f| f.candidates.len()),
        assigned: assignment.is_some(),
        registered_seat_keys,
    })
}

/// Read-only policy for the currently selected ROLE round. A configured
/// generation rule alone cannot open the first round's policy commitment.
/// Accepted registrations (even withdrawn ones) witness the required policy,
/// never the live UTXO checks that only a freeze can perform.
pub fn selected_status(params: &Params, state: &PalwChainStateV2, round: Hash64) -> io::Result<(Option<bool>, Status)> {
    let daa = state.last_point().ok_or_else(invalid)?.daa_score;
    let source = RoleSource::selected(state)?.filter(|s| s.round() == round).ok_or_else(invalid)?;
    let row = status(state, round)?;
    let origin_daa = if let Some(start) = state.tb1_common_direct_start()? {
        start.validate(crate::palw_tb1::direct::Config::selected(params)?, params)?;
        start.daa
    } else {
        state.tb1_common_initial_recovery()?.ok_or_else(invalid)?.terms.valid_from_daa
    };
    let possible = params.palw_tb1_generation.is_some_and(|rule| {
        rule.candidate_intent && daa >= rule.activation_daa && origin_daa >= rule.activation_daa
    });
    let opened = if !possible {
        Some(false)
    } else {
        let terms = if let Some(freeze) = state.tb1_common_role_freeze(round)? {
            if freeze.round != round { return Err(invalid()); }
            Some(freeze.terms)
        } else if let Some(h) = state.tb1_common_handover(round)? {
            let prior = state.tb1_common_role_freeze(h.source_round)?.ok_or_else(invalid)?;
            if h.assignment != source.plan_id() || h.round() != round || prior.id() != h.assignment || prior.round != h.source_round {
                return Err(invalid());
            }
            h.opening.following_terms(state, h.assignment, &prior.terms)?
        } else {
            None
        };
        terms.map(|terms| {
            if terms.policy_root() != source.schedule().freeze_policy { return Err(invalid()); }
            Ok(Rules::selected(params, state, &source, &terms, daa)?.is_some_and(|r| r.candidate_intent))
        }).transpose()?
    };
    Ok((observed_requirement(opened, row.registered)?, row))
}

fn observed_requirement(opened: Option<bool>, registered: usize) -> io::Result<Option<bool>> {
    match (opened, registered) {
        (Some(false), 1..) => Err(invalid()),
        (None, 1..) => Ok(Some(true)),
        _ => Ok(opened),
    }
}

pub fn check_quorum(
    params: &Params,
    state: &PalwChainStateV2,
    source: &RoleSource,
    terms: &CommonRoleTerms,
    daa: u64,
) -> io::Result<()> {
    if let Some(rules) = Rules::selected(params, state, source, terms, daa)?.filter(|r| r.candidate_intent) {
        if !super::generation_fits(params, source, terms, rules) || status(state, source.round())?.live_consents < 4 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "ROLE needs four active consents and full generation storage before paying the freeze fee",
            ));
        }
    }
    Ok(())
}

/// Cheap parent-relative template hint. No signature or UTXO authority.
pub fn pending(state: &PalwChainStateV2, payload: &[u8]) -> io::Result<bool> {
    if !framed(payload) {
        return Ok(false);
    }
    let s: Statement = borsh::from_slice(&payload[8..STATEMENT]).map_err(|_| invalid())?;
    Ok(RoleSource::selected(state)?
        .is_some_and(|source| source.round() == s.round && source.schedule().freeze_policy == s.terms.policy_root())
        && s.transition(state, payload.starts_with(WITHDRAW)).is_ok())
}

/// For a bounded template, reject stale clocks before allocating the
/// lifecycle slot. No selected history IO or signature verification here.
pub fn pending_at(params: &Params, state: &PalwChainStateV2, blue: u64, daa: u64, payload: &[u8]) -> bool {
    if !framed(payload) { return false; }
    let Ok(statement) = borsh::from_slice::<Statement>(&payload[8..STATEMENT]) else { return false };
    statement.review(params, state, blue, daa, payload.starts_with(WITHDRAW)).is_ok()
}

/// Check the complete signed carrier before fee-bearing submission, without
/// issuing a consensus receipt or substituting a balance for a UTXO lookup.
pub fn review_packet(params: &Params, state: &PalwChainStateV2, blue: u64, daa: u64, payload: &[u8]) -> io::Result<()> {
    authenticated(params, state, blue, daa, payload).map(|_| ())
}

fn authenticated(
    params: &Params,
    state: &PalwChainStateV2,
    blue: u64,
    daa: u64,
    payload: &[u8],
) -> io::Result<(Statement, Vec<Entry>, Vec<Entry>)> {
    if !framed(payload) {
        return Err(invalid());
    }
    let (message, proofs) = payload.split_at(STATEMENT);
    let statement: Statement = borsh::from_slice(&message[8..]).map_err(|_| invalid())?;
    let withdrawn = payload.starts_with(WITHDRAW);
    let (prior, next) = statement.admit(params, state, blue, daa, withdrawn)?;
    let id = statement.participant.bond;
    let bond = state.bond(&id).ok_or_else(invalid)?;
    let (owner, proofs) = proofs.split_at(4627);
    check(bond.pubkey.as_slice().try_into().map_err(|_| invalid())?, owner, message, OWNER)?;
    if !withdrawn {
        statement.check_operator(message, proofs)?;
    }
    Ok((statement, prior, next))
}

#[allow(clippy::too_many_arguments)]
pub fn verify(
    params: &Params,
    state: &PalwChainStateV2,
    network: Hash64,
    block: Hash64,
    blue: u64,
    daa: u64,
    payload: &[u8],
    mut unspent: impl FnMut(&TransactionOutpoint) -> Option<u64>,
) -> io::Result<Verified> {
    let (statement, prior, next) = authenticated(params, state, blue, daa, payload)?;
    if statement.network != network {
        return Err(invalid());
    }
    if payload.starts_with(JOIN) {
        let id = statement.participant.bond;
        let bond = state.bond(&id).ok_or_else(invalid)?;
        if unspent(&id.0).is_none_or(|balance| balance < bond.collateral) {
            return Err(invalid());
        }
    }
    Ok(Verified { parent: state.last_point().ok_or_else(invalid)?.block, block, blue, daa, round: statement.round, prior, next })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_state_v2::PalwBondKeyV2;
    fn id(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }
    fn row(n: u64) -> Entry {
        Entry {
            participant: CommonRoleSeat { operator: id(n), bond: PalwBondKeyV2(TransactionOutpoint::new(id(n + 100), 0)) },
            keys: [id(4 * n), id(4 * n + 1), id(4 * n + 2), id(4 * n + 3)],
            withdrawn: false,
        }
    }

    #[test]
    fn elected_lock_reopens_only_the_original_four_live_consents_in_draw_order() {
        let mut rows = [row(1), row(2), row(3), row(4), row(5)];
        let seats = [3, 1, 4, 0].map(|i| rows[i].participant);
        let saved = lock(&rows, &seats).unwrap();
        verify_lock(&rows, &seats, Some(saved)).unwrap();
        assert!(verify_lock(&rows, &seats, None).is_err());
        assert!(verify_lock(&rows[..4], &seats, Some(saved)).is_err());
        let mut swapped = saved;
        swapped.swap(0, 1);
        assert!(verify_lock(&rows, &seats, Some(swapped)).is_err());
        for purpose in 0..4 {
            let old = rows[1].keys[purpose];
            rows[1].keys[purpose] = id(1000);
            assert!(verify_lock(&rows, &seats, Some(saved)).is_err());
            rows[1].keys[purpose] = old;
        }
        rows[2].withdrawn = true;
        verify_lock(&rows, &seats, Some(saved)).unwrap();
        rows[1].withdrawn = true;
        assert!(verify_lock(&rows, &seats, Some(saved)).is_err());
    }

    #[test]
    fn standby_requires_the_same_bond_all_four_keys_and_an_active_intent() {
        let mut entry = row(1);
        let seat = entry.participant;
        let mut keys = entry.keys;
        assert!(entry.matches_candidate(seat, &keys));
        assert!(!entry.matches_candidate(CommonRoleSeat { bond: row(2).participant.bond, ..seat }, &keys));
        keys.swap(1, 2);
        assert!(!entry.matches_candidate(seat, &keys));
        entry.withdrawn = true;
        assert!(!entry.matches_candidate(seat, &entry.keys));
    }

    #[test]
    fn unopened_first_contract_is_not_the_legacy_pool_and_withdrawal_does_not_change_policy() {
        assert_eq!(observed_requirement(None, 0).unwrap(), None);
        assert_eq!(observed_requirement(None, 1).unwrap(), Some(true));
        assert_eq!(observed_requirement(Some(true), 0).unwrap(), Some(true));
        assert_eq!(observed_requirement(Some(false), 0).unwrap(), Some(false));
        assert!(observed_requirement(Some(false), 1).is_err());
    }

    #[test]
    fn one_operator_one_outpoint_and_no_cross_purpose_reuse() {
        let mut rows = vec![];
        reduce(&mut rows, row(1), 4).unwrap();
        assert!(reduce(&mut rows, row(1), 4).is_err());
        let mut other = row(2);
        other.participant.operator = id(1);
        assert!(reduce(&mut rows, other, 4).is_err());
        let mut other = row(2);
        other.participant.bond = row(1).participant.bond;
        assert!(reduce(&mut rows, other, 4).is_err());
        let mut other = row(2);
        other.keys[2] = row(1).keys[0];
        assert!(reduce(&mut rows, other, 4).is_err());
        let mut other = row(2);
        other.keys[0] = other.keys[3];
        assert!(reduce(&mut rows, other, 4).is_err());
        assert!(rows == [row(1)]);
    }

    #[test]
    fn withdrawn_row_is_a_tombstone_only_on_that_branch() {
        let mut rows = vec![];
        for i in [2, 4, 1, 3] {
            reduce(&mut rows, row(i), 4).unwrap();
        }
        assert!(rows == [row(1), row(2), row(3), row(4)]);
        let seats = [4, 1, 3, 2].map(|n| row(n).participant);
        let parent = rows.clone();
        let mut withdrawal = row(1);
        withdrawal.withdrawn = true;
        let mut wrong = withdrawal.clone();
        wrong.keys.swap(1, 2);
        assert!(reduce(&mut rows, wrong, 4).is_err());
        reduce(&mut rows, withdrawal.clone(), 4).unwrap();
        assert!(reduce(&mut rows, withdrawal, 4).is_err());
        assert!(reduce(&mut rows, row(1), 4).is_err());
        assert!(reduce(&mut rows, row(5), 4).is_err());
        assert!(lock(&rows, &seats).is_err());
        assert_eq!(lock(&parent, &seats).unwrap(), [4, 1, 3, 2].map(|n| key_id(&row(n).keys)));
    }

    #[test]
    fn key_opening_checks_seat_signer_and_channel_order() {
        let CommonRoleSeat { operator, bond } = row(3).participant;
        let mut binding = CommonDutyKeyBinding {
            network: id(1),
            assignment: id(9),
            operator,
            bond,
            seat: 1,
            signing_key: [23; 2592],
            channels: [id(7), id(8), id(9)],
        };
        let mut locked = [id(0); 4];
        locked[1] = key_id(&binding_keys(&binding));
        assert!(matches(&binding, &locked));
        binding.seat = 0;
        assert!(!matches(&binding, &locked));
        binding.seat = 1;
        binding.channels.swap(0, 1);
        assert!(!matches(&binding, &locked));
        binding.channels.swap(0, 1);
        binding.signing_key[5] ^= 1;
        assert!(!matches(&binding, &locked));
    }

    #[test]
    fn detached_operator_consent_cannot_move_to_another_round_or_purpose() {
        use libcrux_ml_dsa::ml_dsa_87;
        let pairs: Vec<_> = (1u8..=5).map(|n| ml_dsa_87::generate_key_pair([n; 32])).collect();
        let mut participant = row(1).participant;
        participant.operator = palw_operator_id_v2(pairs[0].verification_key.as_slice());
        let keys = std::array::from_fn(|i| channel_commitment(pairs[i + 1].verification_key.as_slice().try_into().unwrap()));
        let s = Statement {
            network: id(3),
            round: id(4),
            participant,
            keys,
            terms: CommonRoleTerms {
                next_suite: id(1),
                next_schedule: id(9),
                service_from_daa: 20,
                service_until_exclusive: 40,
                evidence_until_exclusive: 50,
                exposure_sompi: 10,
                max_candidates: 8,
            },
        };
        let message = s.message(false);
        let mut request = message.clone();
        for (pair, domain) in pairs.iter().zip(std::iter::once(OPERATOR).chain(PURPOSES)) {
            let sig = ml_dsa_87::sign(&pair.signing_key, &message, domain, [0; 32]).unwrap();
            request.extend_from_slice(pair.verification_key.as_slice());
            request.extend_from_slice(sig.as_slice());
        }
        assert_eq!(Statement::request(&request).unwrap().id(), s.id());
        for i in [0, 8, 8 + 64, 8 + 128, STATEMENT - 1, REQUEST_LEN - 1] {
            request[i] ^= 1;
            assert!(Statement::request(&request).is_err());
            request[i] ^= 1;
        }
        let width = 2592 + 4627;
        let workers = &mut request[STATEMENT + width..];
        s.check_workers(&message, workers).unwrap();
        assert!(s.check_workers(&message, &workers[width..]).is_err());
        assert!(s.check_workers(&s.message(true), workers).is_err());
        let (one, rest) = workers.split_at_mut(width);
        one.swap_with_slice(&mut rest[..width]);
        assert!(s.check_workers(&message, workers).is_err());
        assert!(Statement::request(&request).is_err());
    }

    #[test]
    fn fixed_wire_charge_round_boundaries_and_action_tags() {
        let e = row(1);
        let mut s = Statement {
            network: id(2),
            round: id(3),
            participant: e.participant,
            keys: e.keys,
            terms: CommonRoleTerms {
                next_suite: id(4),
                next_schedule: id(5),
                service_from_daa: 10,
                service_until_exclusive: 20,
                evidence_until_exclusive: 30,
                exposure_sompi: 7,
                max_candidates: 4,
            },
        };
        let original = s.id();
        assert_eq!(s.message(false).len(), STATEMENT);
        assert_ne!(s.message(false), s.message(true));
        s.round = id(9);
        assert_ne!(original, s.id());
        s.round = id(3);
        s.terms.service_until_exclusive += 1;
        assert_ne!(original, s.id());
        let rows = vec![row(1), row(2), row(3), row(4)];
        assert_eq!(charge(4), 2 * (1 + 4 + 8 + 64 + 4) + borsh::to_vec(&rows).unwrap().len() as u64 + 4 * 64);
        let mut request = s.message(false);
        request.resize(REQUEST_LEN, 0);
        assert!(Statement::request(&request).is_err());
        request.resize(JOIN_LEN, 0);
        assert!(framed(&request));
        request.pop();
        assert!(!framed(&request));
    }
}
