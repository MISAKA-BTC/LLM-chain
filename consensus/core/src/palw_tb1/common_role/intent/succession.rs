//! RFC-0006 §4.1. A separate admission contract, never an interpretation
//! of TB1RIN01. The selected predecessor supplies both scopes before either
//! draw. This reader cannot activate a profile or replace native UTXO checks.
pub mod carrier;
mod history;
pub use history::MAX_HISTORY_BYTES;

use super::super::{
    eligible_collateral,
    handover::restart::succession::{Transition, election::Purpose},
    promotion::{Position, Window},
};
use super::{CommonRoleSeat, CommonRoleTerms, channel_commitment, check, digest, invalid};
use crate::{
    Hash64,
    config::params::Params,
    constants::{MAX_TX_IN_SEQUENCE_NUM, TX_VERSION},
    dns_finality::coinbase_spend_settled,
    mldsa87_primitives::{MLDSA87_PUBKEY_LEN, MLDSA87_SIGNATURE_LEN, p2pkh_mldsa87_payload},
    palw_state_v2::{PalwChainStateV2, moe3_award, palw_operator_id_v2, qf1_terminal_court::TABLE},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{Transaction, TransactionOutpoint, UtxoEntry},
};
use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_hashes::blake2b_512_address_payload;
use std::io;

pub const JOIN: &[u8; 8] = b"TB1RIN02";
pub const WITHDRAW: &[u8; 8] = b"TB1ROU02";
const BODY: usize = 8 + 64 + 132 + 4 * 64 + 64 + 2 * (68 + 8) + 2 * 8;
const ROW: usize = MLDSA87_PUBKEY_LEN + MLDSA87_SIGNATURE_LEN;
pub const WITHDRAW_LEN: usize = BODY + MLDSA87_SIGNATURE_LEN;
pub const JOIN_LEN: usize = WITHDRAW_LEN + 6 * ROW;

/// The tag, scope and all fee and key commitments are signed in each
/// domain. The two sets of signatures cannot be exchanged between lanes.
pub fn domains(recovery: bool) -> [&'static [u8]; 7] {
    if recovery {
        [
            b"MISAKA/TB1/rescue/owner/v2",
            b"MISAKA/TB1/rescue/operator/v2",
            b"MISAKA/TB1/rescue/duty/v2",
            b"MISAKA/TB1/rescue/exec/v2",
            b"MISAKA/TB1/rescue/panel/v2",
            b"MISAKA/TB1/rescue/role/v2",
            b"MISAKA/TB1/rescue/payer/v2",
        ]
    } else {
        [
            b"MISAKA/TB1/intent/owner/v2",
            b"MISAKA/TB1/intent/operator/v2",
            b"MISAKA/TB1/intent/duty/v2",
            b"MISAKA/TB1/intent/exec/v2",
            b"MISAKA/TB1/intent/panel/v2",
            b"MISAKA/TB1/intent/role/v2",
            b"MISAKA/TB1/intent/payer/v2",
        ]
    }
}

#[derive(Clone, BorshSerialize, BorshDeserialize)]
pub struct Scope {
    pub network: Hash64,
    pub genesis: Hash64,
    pub rules: Hash64,
    pub predecessor: Hash64,
    pub generation: u64,
    /// Authenticated predecessor authority, or the recovery assignment for Return.
    pub authority: Hash64,
    pub round: Hash64,
    pub recovery: bool,
    /// Original contract commitment to rank, promotion, authority and
    /// registration windows, resource caps, stability and termination.
    pub policy: Hash64,
    pub terms: CommonRoleTerms,
    pub window: Window,
}

impl Scope {
    pub fn transition(&self) -> Transition {
        Transition { network: self.network, genesis: self.genesis, predecessor: self.predecessor, generation: self.generation }
    }

    pub fn id(&self) -> Hash64 {
        digest(b"MISAKA/TB1/intent/scope/v2", &borsh::to_vec(self).expect("fixed ROLE consent scope"))
    }

    fn valid(&self) -> bool {
        let t = &self.terms;
        ![
            self.network,
            self.genesis,
            self.rules,
            self.predecessor,
            self.authority,
            self.round,
            self.policy,
            t.next_suite,
            t.next_schedule,
        ]
        .contains(&Hash64::default())
            && self.generation > 0
            && self.window.contains(self.window.open)
            && self.window.close.daa <= t.service_from_daa
            && t.service_from_daa < t.service_until_exclusive
            && t.service_until_exclusive <= t.evidence_until_exclusive
            && t.exposure_sompi > 0
            && t.max_candidates >= 4
    }

    fn selected(&self, params: &Params, state: &PalwChainStateV2) -> io::Result<()> {
        let network = Transition::network_id(params.net);
        let point = state.last_point().ok_or_else(invalid)?;
        if self.network != network
            || self.genesis != params.genesis.hash
            || !params.palw_tb1_common_roles_active_at(point.daa_score)
            || state.tb1_common_role_freeze(self.round)?.is_some()
            || state.tb1_common_role_assignment(self.round)?.is_some()
        {
            return Err(invalid());
        }
        self.terms.check_candidate_storage(params).map_err(|_| invalid())?;
        self.terms.check_release_storage_at(params, point.daa_score).map_err(|_| invalid())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Fee {
    pub input: TransactionOutpoint,
    pub cap: u64,
}

/// Two distinct ordinary payments. The second input is held for the
/// participant's own registration even when called up from a reserve rank.
/// A signed mandate grants neither a spend witness nor a transfer of change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Mandate {
    pub payer: Hash64,
    pub join: Fee,
    pub registration: Fee,
    pub total_cap: u64,
    pub until_exclusive_daa: u64,
}

impl Mandate {
    fn points(&self) -> [TransactionOutpoint; 2] {
        [self.join.input, self.registration.input]
    }

    fn valid(&self, seat: CommonRoleSeat, scope: &Scope) -> bool {
        self.payer != Hash64::default()
            && self.join.input != self.registration.input
            && self.points().iter().all(|p| p.transaction_id != Hash64::default() && *p != seat.bond.0)
            && self.join.cap > 0
            && self.registration.cap > 0
            && self.join.cap.checked_add(self.registration.cap).is_some_and(|n| n <= self.total_cap)
            && self.until_exclusive_daa >= scope.terms.service_from_daa
            && self.until_exclusive_daa <= scope.terms.evidence_until_exclusive
    }

    pub(crate) fn available(&self, fee: Fee, entry: &UtxoEntry, daa: u64, maturity: u64) -> bool {
        daa < self.until_exclusive_daa
            && entry.block_daa_score <= daa
            && (!entry.is_coinbase || coinbase_spend_settled(entry.block_daa_score, daa, maturity, None))
            && !crate::config::drill::palw_t12_public_genesis_txid_v1(&fee.input.transaction_id)
            && p2pkh_mldsa87_payload(&entry.script_public_key) == Some(self.payer)
            && entry.amount > fee.cap
    }

    pub(crate) fn charge(&self, fee: Fee, tx: &Transaction, entry: &UtxoEntry, daa: u64, maturity: u64, prior: u64) -> io::Result<u64> {
        let ([input], [change]) = (tx.inputs.as_slice(), tx.outputs.as_slice()) else { return Err(invalid()) };
        let paid = entry.amount.checked_sub(change.value).ok_or_else(invalid)?;
        if tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
            || tx.version != TX_VERSION
            || tx.gas != 0
            || tx.lock_time != 0
            || input.sequence != MAX_TX_IN_SEQUENCE_NUM
            || input.sig_op_count != 1
            || input.previous_outpoint != fee.input
            || change.script_public_key != entry.script_public_key
            || change.value == 0
            || paid == 0
            || paid > fee.cap
            || prior.checked_add(paid).is_none_or(|n| n > self.total_cap)
            || !self.available(fee, entry, daa, maturity)
        {
            return Err(invalid());
        }
        Ok(paid)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Application {
    pub scope: Hash64,
    pub participant: CommonRoleSeat,
    pub keys: [Hash64; 4],
    pub mandate: Mandate,
}

impl Application {
    pub fn message(&self, withdrawing: bool) -> Vec<u8> {
        let mut msg = if withdrawing { WITHDRAW } else { JOIN }.to_vec();
        self.serialize(&mut msg).expect("fixed ROLE enrollment");
        msg
    }

    /// Fixed frames prevent a length prefix from allocating proof storage.
    /// Owner key comes from the selected bond. No application supplies it.
    fn parse(packet: &[u8]) -> io::Result<(Self, bool)> {
        let withdrawal = packet.starts_with(WITHDRAW) && packet.len() == WITHDRAW_LEN;
        if !withdrawal && !(packet.starts_with(JOIN) && packet.len() == JOIN_LEN) {
            return Err(invalid());
        }
        Ok((borsh::from_slice(&packet[8..BODY]).map_err(|_| invalid())?, withdrawal))
    }

    fn authenticate(&self, scope: &Scope, owner: &[u8; MLDSA87_PUBKEY_LEN], packet: &[u8]) -> io::Result<()> {

        if self.scope != scope.id()
            || !self.mandate.valid(self.participant, scope)
            || self.keys.contains(&Hash64::default())
            || self.keys.contains(&channel_commitment(owner))
            || self.keys.iter().enumerate().any(|(i, k)| self.keys[..i].contains(k))
        {
            return Err(invalid());
        }
        self.verify_signers(owner,packet,domains(scope.recovery))
    }

    /// Same fixed proof ordering for distinct, domain-separated consent types.
    pub(crate) fn verify_signers(&self, owner: &[u8; MLDSA87_PUBKEY_LEN], packet: &[u8], contexts: [&[u8];7]) -> io::Result<()> {
        if !matches!(packet.len(), JOIN_LEN | WITHDRAW_LEN)
            || borsh::from_slice::<Self>(&packet[8..BODY]).ok().as_ref() != Some(self) {
            return Err(invalid());
        }
        let (body, proofs) = packet.split_at(BODY);
        let (sig, rows) = proofs.split_at(MLDSA87_SIGNATURE_LEN);
        check(owner, sig, body, contexts[0])?;
        for (i, row) in rows.chunks_exact(ROW).enumerate() {
            let (key, sig) = row.split_first_chunk::<MLDSA87_PUBKEY_LEN>().ok_or_else(invalid)?;
            let commitment = channel_commitment(key);
            let matches = match i {
                0 => palw_operator_id_v2(key) == self.participant.operator && !self.keys.contains(&commitment),
                1..=4 => self.keys[i - 1] == commitment,
                5 => blake2b_512_address_payload(key) == self.mandate.payer && !self.keys.contains(&commitment),
                _ => false,
            };
            if !matches {
                return Err(invalid());
            }
            check(key, sig, body, contexts[i + 1])?;
        }
        Ok(())
    }
}

#[derive(Clone, BorshSerialize, BorshDeserialize)]
struct Record {
    application: Application,
    accepted: Position,
    charged: u64,
    owner: Hash64,
    receipt: Hash64,
    withdrawn: Option<(Position, Hash64)>,
}

/// Selected receipt index. Its Borsh decoder validates structure, not the
/// authenticity of a snapshot. Reopen only under the authenticated state root
/// or replay the signed carriers with their original UTXO and parent views.
#[derive(Clone, BorshSerialize)]
pub struct Roster {
    scopes: [Option<Scope>; 2],
    rows: [Vec<Record>; 2],
}

/// Read-only projection. Only freeze can construct the validated wrapper.
/// A consumer cannot substitute candidates while keeping the same root.
pub struct Frozen {
    data: FrozenData,
    transition: Transition,
    rules: Hash64,
    round: Hash64,
    recovery: bool,
}

pub struct FrozenData {
    pub candidates: Vec<CommonRoleSeat>,
    pub keys: Vec<[Hash64; 4]>,
    pub root: Hash64,
}

impl std::ops::Deref for Frozen {
    type Target = FrozenData;

    fn deref(&self) -> &Self::Target {
        &self.data
    }
}

impl Frozen {
    pub fn matches(&self, transition: Transition, rules: Hash64, round: Hash64, recovery: bool) -> bool {
        (self.transition, self.rules, self.round, self.recovery) == (transition, rules, round, recovery)
    }

    pub fn key_id(&self, seat: CommonRoleSeat) -> Option<Hash64> {
        let i = self.candidates.binary_search_by_key(&seat.operator, |c| c.operator).ok()?;
        if self.candidates[i] != seat {
            return None;
        }
        self.keys.get(i).map(super::key_id)
    }
}

pub(crate) fn conflict(state: &PalwChainStateV2, points: &[TransactionOutpoint]) -> io::Result<bool> {
    let route = state.kernel_route_state_v1().ok_or_else(invalid)?;
    for p in points {
        if state.external_payout_reserved(p)? || route.aux.contains_key(&(TABLE, moe3_award::funding_owner_key(*p))) {
            return Ok(true);
        }
    }
    // Includes other TB1 grants, bonds, pending escrows, supplier inputs,
    // GC2 and native review reservations, with malformed history propagated.
    state.external_payout_conflicts(points)
}

impl Roster {
    /// The caller resolves both scopes from the same selected contract.
    /// The single-scope form is for the recovery committee's return ROLE.
    pub fn new(normal: Scope, recovery: Option<Scope>) -> io::Result<Self> {
        let purpose = if recovery.is_some() { Purpose::Ordinary } else { Purpose::Return };
        if !normal.valid()
            || normal.round != purpose.round(normal.transition(), normal.rules, normal.authority)
            || normal.recovery
            || recovery.as_ref().is_some_and(|r| {
                !r.valid()
                    || !r.recovery
                    || r.round == normal.round
                    || r.round != Purpose::Independent.round(normal.transition(), normal.rules, normal.authority)
                    || (r.transition(), r.rules, r.authority) != (normal.transition(), normal.rules, normal.authority)
            })
        {
            return Err(invalid());
        }
        let roster = Self { scopes: [Some(normal), recovery], rows: Default::default() };
        roster.history_reservation()?;
        Ok(roster)
    }

    pub(crate) fn scope(&self, lane: usize) -> io::Result<&Scope> {
        self.scopes.get(lane).and_then(Option::as_ref).ok_or_else(invalid)
    }

    fn selected(&self, params: &Params, state: &PalwChainStateV2) -> io::Result<()> {
        for scope in self.scopes.iter().flatten() {
            scope.selected(params, state)?;
        }
        // Return has a different authority: the caller must resolve its one
        // recovery assignment from the original transition's selected record.
        if self.scopes[1].is_some() {
            let normal = self.scope(0)?;
            let epoch = crate::palw_tb1::vss_public::successor_ready::CommonVssEpoch::from_state(state)?.ok_or_else(invalid)?;
            let policy = params.palw_tb1_stage_capacity_policy().filter(|p| p.authenticated_handover).ok_or_else(invalid)?;
            if epoch.assignment != normal.predecessor
                || epoch.authority_id != Some(normal.authority)
                || epoch.epoch_number.checked_add(1) != Some(normal.generation)
                || epoch.capacity_policy != Some(policy.id())
                || state.tb1_cohort_successor(normal.authority)?.is_some()
            {
                return Err(invalid());
            }
        }
        Ok(())
    }

    fn placement(&self, lane: usize, app: &Application, at: Position, withdrawing: bool) -> io::Result<usize> {
        let scope = self.scope(lane)?;
        if app.scope != scope.id() || !scope.window.contains(at) {
            return Err(invalid());
        }
        let rows = &self.rows[lane];
        let index = rows.binary_search_by_key(&app.participant.operator, |r| r.application.participant.operator);
        if withdrawing {
            let i = index.map_err(|_| invalid())?;
            let old = &rows[i];
            if old.application != *app || old.withdrawn.is_some() || !at.reached(old.accepted) || at.edge <= old.accepted.edge {
                return Err(invalid());
            }
            return Ok(i);
        }
        let slot = index.err().ok_or_else(invalid)?;
        if rows.len() >= scope.terms.max_candidates as usize
            || rows.iter().any(|r| r.application.participant.bond == app.participant.bond)
            || self.rows.iter().flatten().any(|r| {
                let old = &r.application;
                old.keys.iter().any(|k| app.keys.contains(k))
                    || old.mandate.points().iter().any(|p| app.mandate.points().contains(p) || *p == app.participant.bond.0)
                    || app.mandate.points().contains(&old.participant.bond.0)
            })
        {
            return Err(invalid());
        }
        Ok(slot)
    }

    fn exposure(&self, lane: usize, seat: CommonRoleSeat) -> io::Result<u64> {
        let exposure = self.scope(lane)?.terms.exposure_sompi;
        // The same bond may participate in two independently frozen lanes
        // only if the selected headroom covers both reservations.
        if self.rows[1 - lane].iter().any(|r| r.application.participant.bond == seat.bond && r.withdrawn.is_none()) {
            return exposure.checked_add(self.scope(1 - lane)?.terms.exposure_sompi).ok_or_else(invalid);
        }
        Ok(exposure)
    }

    #[allow(clippy::too_many_arguments)]
    fn eligible(
        &self,
        lane: usize,
        app: &Application,
        owner: Hash64,
        params: &Params,
        state: &PalwChainStateV2,
        daa: u64,
        lookup: &mut impl FnMut(&TransactionOutpoint) -> io::Result<Option<UtxoEntry>>,
    ) -> io::Result<bool> {
        let seat = app.participant;
        let Some(bond) = state.bond(&seat.bond) else { return Ok(false) };
        let parent = state.last_point().ok_or_else(invalid)?;
        let fee = app.mandate.registration;
        let Some(coin) = lookup(&fee.input)? else { return Ok(false) };
        Ok(bond.operator_id == seat.operator
            && bond.pubkey.as_slice().try_into().is_ok_and(|key| channel_commitment(key) == owner)
            && eligible_collateral(params, state, &seat.bond, bond, parent.daa_score, self.exposure(lane, seat)?)
            && lookup(&seat.bond.0)?.is_some_and(|entry| entry.amount >= bond.collateral)
            && !conflict(state, &[fee.input])?
            && app.mandate.available(fee, &coin, daa, params.coinbase_spend_maturity()))
    }

    /// Apply only after native transaction checks. Lookup returns the carrier
    /// input immediately before its own debit and the two still-live outputs
    /// (bond and registration fee) after all candidate debits. Missing
    /// history is an error, distinct from an observed spent output.
    pub fn admit(
        &mut self,
        params: &Params,
        state: &PalwChainStateV2,
        at: Position,
        tx: &Transaction,
        mut lookup: impl FnMut(&TransactionOutpoint) -> io::Result<Option<UtxoEntry>>,
    ) -> io::Result<()> {
        let (app, withdrawing) = Application::parse(&tx.payload)?;
        let lane = self.scopes.iter().position(|s| s.as_ref().is_some_and(|s| s.id() == app.scope)).ok_or_else(invalid)?;
        let scope = self.scope(lane)?;
        self.selected(params, state)?;
        let parent = state.last_point().ok_or_else(invalid)?;
        if at.daa < parent.daa_score
            || at.blue <= parent.blue_score
            || tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
            || !tx.id_is_current()
        {
            return Err(invalid());
        }
        self.check_next_receipt(at, tx.id())?;
        let slot = self.placement(lane, &app, at, withdrawing)?;
        let [input] = tx.inputs.as_slice() else { return Err(invalid()) };
        let point = input.previous_outpoint;
        if self.reserved(point) || conflict(state, &[point])? {
            return Err(invalid());
        }
        let coin = lookup(&point)?.ok_or_else(invalid)?;
        carrier::check(params, withdrawing, tx, &coin)?;
        let bond = state.bond(&app.participant.bond).ok_or_else(invalid)?;
        if bond.operator_id != app.participant.operator {
            return Err(invalid());
        }
        let owner = bond.pubkey.as_slice().try_into().map_err(|_| invalid())?;
        app.authenticate(scope, owner, &tx.payload)?;
        let owner = channel_commitment(owner);
        if withdrawing {
            // Owner withdrawal uses its own native fee witness, never a
            // superseded enrollment mandate. It cannot refund an old charge.
            if self.rows[lane][slot].owner != owner {
                return Err(invalid());
            }
            self.rows[lane][slot].withdrawn = Some((at, tx.id()));
        } else {
            let fee = app.mandate.join;
            if !self.eligible(lane, &app, owner, params, state, at.daa, &mut lookup)? {
                return Err(invalid());
            }
            let charged = app.mandate.charge(fee, tx, &coin, at.daa, params.coinbase_spend_maturity(), 0)?;
            self.rows[lane].insert(slot, Record { application: app, accepted: at, charged, owner, receipt: tx.id(), withdrawn: None });
        }
        Ok(())
    }

    /// Retain reservations even after withdrawal until the outer ledger
    /// establishes that no charge, competing receipt or duty is outstanding.
    pub fn reserved(&self, point: TransactionOutpoint) -> bool {
        self.rows.iter().flatten().any(|r| r.application.mandate.registration.input == point)
    }

    /// The stable cut must cover *both* intake windows before either ROLE
    /// can publish. No signature is inferred from a roster count.
    pub fn freeze(
        &self,
        params: &Params,
        state: &PalwChainStateV2,
        stable: Position,
        recovery: bool,
        mut lookup: impl FnMut(&TransactionOutpoint) -> io::Result<Option<UtxoEntry>>,
    ) -> io::Result<Frozen> {
        let lane = usize::from(recovery);
        let scope = self.scope(lane)?;
        self.selected(params, state)?;
        let point = state.last_point().ok_or_else(invalid)?;
        if (point.daa_score, point.blue_score) != (stable.daa, stable.blue) {
            return Err(invalid());
        }
        self.validate_history()?;
        self.check_cut(stable)?;
        let mut candidates = Vec::new();
        let mut keys = Vec::new();
        for r in &self.rows[lane] {
            if r.withdrawn.is_none() && self.eligible(lane, &r.application, r.owner, params, state, stable.daa, &mut lookup)? {
                candidates.push(r.application.participant);
                keys.push(r.application.keys);
            }
        }
        if candidates.len() < 4 {
            return Err(invalid());
        }
        self.projection(scope, candidates, keys, point.block, state.state_root(), stable)
    }

    /// Recheck an authenticated personal registration against its own
    /// consent. The caller must independently verify rank, window, signatures,
    /// reservation transfer and the native witness before spending the coin.
    #[allow(clippy::too_many_arguments)]
    pub fn registration_fee(
        &self,
        recovery: bool,
        binding: &super::CommonDutyKeyBinding,
        params: &Params,
        state: &PalwChainStateV2,
        at: Position,
        tx: &Transaction,
        mut lookup: impl FnMut(&TransactionOutpoint) -> io::Result<Option<UtxoEntry>>,
    ) -> io::Result<u64> {
        let lane = usize::from(recovery);
        let row = self.rows[lane].iter().find(|r| r.application.participant.operator == binding.operator).ok_or_else(invalid)?;
        let app = &row.application;
        if row.withdrawn.is_some()
            || app.participant.bond != binding.bond
            || app.keys != super::binding_keys(binding)
            || !self.eligible(lane, app, row.owner, params, state, at.daa, &mut lookup)?
        {
            return Err(invalid());
        }
        let fee = app.mandate.registration;
        let coin = lookup(&fee.input)?.ok_or_else(invalid)?;
        let paid = app.mandate.charge(fee, tx, &coin, at.daa, params.coinbase_spend_maturity(), row.charged)?;
        let owner = state.bond(&app.participant.bond).ok_or_else(invalid)?.pubkey.as_slice().try_into().map_err(|_| invalid())?;
        self.validate_charge(lane, app.participant, owner, paid, at)?;
        Ok(paid)
    }
}

#[cfg(test)]
mod tests;
