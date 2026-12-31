//! Reversible, private multi-block recovery. The host supplies the
//! authenticated parent snapshot, including its ancestry, consumed capacity,
//! eligible funds and the enrolled plan. No public startup or relay hook.
use super::{
    ledger::Window,
    transport_capacity::{Reservations, Resources},
};
use crate::{
    Hash64,
    config::params::Params,
    constants::{MAX_SOMPI, TX_VERSION},
    hashing::tx::hash,
    mass::{MassCalculator, transaction_estimated_serialized_size},
    mldsa87_primitives::p2pkh_mldsa87_payload,
    palw_attempt_v2::palw_network_domain_v2_for,
    palw_mode_v2::{PALW_MIRRORED_STANDARD_TX_MASS, PALW_STANDARD_TX_BYTES},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{PopulatedTransaction, Transaction, TransactionOutpoint, UtxoEntry, VerifiableTransaction},
    utxo::utxo_collection::UtxoCollection,
};
use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_hashes::blake2b_512_keyed;
pub use misaka_pq_auth::governance_draft::FrozenDecision;
use misaka_pq_auth::{
    SignaturePolicy,
    account::{
        AccountPolicy, KEY_PAIR_BYTES,
        recovery_fee::{Context, Input, Operation, Output, Request},
    },
    governance_draft::{
        Authority, EmergencyPlan,
        recovery_v2::{Ballot, SIGNATURE_BYTES},
    },
    verify,
};
use std::{collections::BTreeMap, io};

pub const VOTE_TAG: &[u8] = b"PQVOTE02";
pub const APPLY_TAG: &[u8] = b"PQAPLY02";
pub const FEE_TAG: &[u8] = b"PQFEEV02";
pub const FEE_DOMAIN: &[u8] = b"MISAKA/isolated/native/recovery-fee/v2";
const WITNESS_BYTES: usize = 8 + 24 + KEY_PAIR_BYTES + SIGNATURE_BYTES;
const MAX_RECORD_BYTES: usize = 32 << 10;

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid isolated V2 recovery transition")
}

/// All queries must describe the fixed selected parent and its accepted
/// prefix. A transaction candidate cannot supply an implementation.
pub trait Selected {
    fn parent(&self) -> Hash64;
    fn policy_generation(&self) -> io::Result<(Hash64, u64)>;
    fn contains(&self, block: Hash64) -> io::Result<bool>;
    fn anchor_daa(&self, block: Hash64, state: Hash64) -> io::Result<Option<u64>>;
    fn payer_account(&self, owner: Hash64) -> io::Result<Option<AccountPolicy>>;
    fn ordinary_funds(&self, point: &TransactionOutpoint, daa: u64) -> io::Result<Option<UtxoEntry>>;
}

/// Fixed in the isolated configuration, including the single fee sponsor.
/// The nonce comes from this module's selected state, never from a witness.
pub struct Policy<'a> {
    pub plan: &'a EmergencyPlan,
    pub enrolled: Hash64,
    pub payer: Context,
    pub total: Resources,
    pub storage_mass: u64,
    pub slh_verify_work: u64,
}

impl Policy<'_> {
    pub fn restrictions(&self) -> io::Result<Hash64> {
        let p = self.payer;
        let bytes = borsh::to_vec(&(
            p.account.owner,
            p.account.key_commitment,
            p.account.generation,
            p.account.require_both_for_spend,
            p.max_fee,
            p.max_inputs,
            p.max_outputs,
            self.total,
            self.storage_mass,
            self.slh_verify_work,
        ))?;
        Ok(blake2b_512_keyed(b"MISAKA/isolated/recovery-v2/restrictions", &bytes))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshDeserialize, BorshSerialize)]
pub struct VoteRef {
    pub block: Hash64,
    pub tx: Hash64,
    pub signature: Hash64,
}

#[derive(Clone, Debug, PartialEq, Eq, BorshDeserialize, BorshSerialize)]
struct Pending {
    ballot: Hash64,
    expires: u64,
    votes: BTreeMap<u8, VoteRef>,
}

#[derive(Clone, Debug, PartialEq, Eq, BorshDeserialize, BorshSerialize)]
pub struct Decision {
    pub id: Hash64,
    pub anchor: Hash64,
    pub block: Hash64,
    pub tx: Hash64,
    pub activation_daa: u64,
    pub policy: Hash64,
    pub generation: u64,
    pub votes: BTreeMap<u8, VoteRef>,
}

#[derive(Clone, Debug, PartialEq, Eq, BorshDeserialize, BorshSerialize)]
pub struct State {
    nonce: u64,
    last_block: Option<Hash64>,
    pending: Option<Pending>,
    freeze: Option<Decision>,
    successor: Option<Decision>,
    // Original commitment, roster identity and the exact decoded plan.
    enrolment: Option<(Hash64, Hash64, Hash64)>,
}

impl State {
    pub fn new(nonce: u64) -> Self {
        Self { nonce, last_block: None, pending: None, freeze: None, successor: None, enrolment: None }
    }

    /// Read only authenticated snapshots. The host verifies the containing
    /// state root, and replays transactions to verify untrusted history.
    pub fn restore(bytes: &[u8]) -> io::Result<Self> {
        if bytes.len() > MAX_RECORD_BYTES {
            return Err(invalid());
        }
        let state: Self = borsh::from_slice(bytes)?;
        if borsh::to_vec(&state)? != bytes
            || state.pending.as_ref().is_some_and(|p| p.votes.is_empty() || p.votes.keys().any(|&k| k >= 64))
            || [&state.freeze, &state.successor].into_iter().flatten().any(|d| d.votes.keys().any(|&k| k >= 64))
            || state.freeze.is_some() != state.enrolment.is_some()
            || (state.successor.is_some() && (state.freeze.is_none() || state.pending.is_some()))
        {
            return Err(invalid());
        }
        Ok(state)
    }

    pub fn nonce(&self) -> u64 {
        self.nonce
    }

    pub fn freeze(&self) -> Option<&Decision> {
        self.freeze.as_ref()
    }

    pub fn successor(&self) -> Option<&Decision> {
        self.successor.as_ref()
    }

    // Logical expiration does not undo already accepted fees. The host may
    // persist this snapshot on a quiet block with its normal state undo.
    pub fn expired_at(&self, daa: u64) -> Self {
        let mut result = self.clone();
        if result.pending.as_ref().is_some_and(|p| daa > p.expires) {
            result.pending = None;
        }
        result
    }
}

#[derive(Clone, Copy)]
pub struct Block<'a> {
    pub window: Window,
    pub block: Hash64,
    pub containing_daa: u64,
    pub accepting_daa: u64,
    pub reserved: Reservations,
    pub selected: &'a dyn Selected,
}

#[derive(BorshDeserialize, BorshSerialize)]
pub struct Effect {
    selected_parent: Hash64,
    before: State,
    after: State,
    input: (TransactionOutpoint, UtxoEntry),
    change: Option<(TransactionOutpoint, UtxoEntry)>,
    pub fee: u64,
    pub required: Resources,
    pub signed_tx_hash: Hash64,
}

impl Effect {
    /// Recover the undo record only from an authenticated host-native batch.
    pub fn restore(bytes: &[u8]) -> io::Result<Self> {
        if bytes.len() > 4 * MAX_RECORD_BYTES {
            return Err(invalid());
        }
        let effect: Self = borsh::from_slice(bytes)?;
        if borsh::to_vec(&effect)? != bytes || effect.before.nonce.checked_add(1) != Some(effect.after.nonce) {
            return Err(invalid());
        }
        Ok(effect)
    }
    /// Pin the isolated undo row to the same selected view used for validation.
    pub fn matches_origin(&self, parent: Hash64, carrier: Hash64) -> bool {
        self.selected_parent == parent && self.after.last_block == Some(carrier)
    }
    pub fn previous_state(&self) -> &State {
        &self.before
    }
    pub fn accepted_state(&self) -> &State {
        &self.after
    }
    pub fn input(&self) -> &(TransactionOutpoint, UtxoEntry) {
        &self.input
    }
    pub fn change(&self) -> Option<&(TransactionOutpoint, UtxoEntry)> {
        self.change.as_ref()
    }
    /// These in-memory views must be published together by the host's native
    /// reversible batch. Check every precondition before mutating either view.
    pub fn apply(&self, state: &mut State, funds: &mut UtxoCollection) -> io::Result<()> {
        self.replace(state, funds, &self.before, &self.after, Some(&self.input), self.change.as_ref())
    }

    pub fn undo(&self, state: &mut State, funds: &mut UtxoCollection) -> io::Result<()> {
        self.replace(state, funds, &self.after, &self.before, self.change.as_ref(), Some(&self.input))
    }

    fn replace(
        &self,
        state: &mut State,
        funds: &mut UtxoCollection,
        before: &State,
        after: &State,
        remove: Option<&(TransactionOutpoint, UtxoEntry)>,
        add: Option<&(TransactionOutpoint, UtxoEntry)>,
    ) -> io::Result<()> {
        if state != before || remove.is_some_and(|(p, u)| funds.get(p) != Some(u)) || add.is_some_and(|(p, _)| funds.contains_key(p)) {
            return Err(invalid());
        }
        if let Some((point, _)) = remove {
            funds.remove(point);
        }
        if let Some((point, entry)) = add {
            funds.insert(*point, entry.clone());
        }
        *state = after.clone();
        Ok(())
    }
}

pub fn vote_payload(id: Hash64, seat: u8, signature: &[u8]) -> io::Result<Vec<u8>> {
    if seat >= 64 || signature.len() != SIGNATURE_BYTES {
        return Err(invalid());
    }
    Ok([VOTE_TAG, id.as_byte_slice(), &[seat], signature].concat())
}

pub fn apply_payload(id: Hash64, seats: u64) -> Vec<u8> {
    [APPLY_TAG, id.as_byte_slice(), &seats.to_le_bytes()].concat()
}

#[derive(Clone, Copy)]
enum Action<'a> {
    Vote(u8, &'a [u8]),
    Apply(u64),
}

fn decode(payload: &[u8], id: Hash64) -> io::Result<Action<'_>> {
    let (tag, remaining) = payload.split_first_chunk::<8>().ok_or_else(invalid)?;
    let (decision, remaining) = remaining.split_first_chunk::<64>().ok_or_else(invalid)?;
    if decision != id.as_byte_slice() {
        return Err(invalid());
    }
    match tag.as_slice() {
        VOTE_TAG if remaining.len() == 1 + SIGNATURE_BYTES && remaining[0] < 64 => Ok(Action::Vote(remaining[0], &remaining[1..])),
        APPLY_TAG => Ok(Action::Apply(u64::from_le_bytes(remaining.try_into().map_err(|_| invalid())?))),
        _ => Err(invalid()),
    }
}

/// Isolated validator framing only. The native checks and selected-parent
/// preview must still decide whether any part of the frame is authorized.
pub fn is_frame(tx: &Transaction) -> bool {
    let Some((_, payload)) = tx.payload.split_first_chunk::<8>() else { return false };
    let Some((id, _)) = payload.split_first_chunk::<64>() else { return false };
    tx.version == TX_VERSION
        && tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE
        && tx.gas == 0
        && tx.inputs.len() == 1
        && tx.inputs[0].sig_op_count == 1
        && tx.outputs.len() <= 1
        && id.iter().any(|&byte| byte != 0)
        && decode(&tx.payload, Hash64::from_bytes(*id)).is_ok_and(|action| !matches!(action, Action::Apply(0)))
        && FeeWitness::decode(&tx.inputs[0].signature_script).is_ok()
}

pub struct FeeWitness<'a> {
    pub nonce: u64,
    pub expires_daa: u64,
    pub fee_limit: u64,
    pub keys: &'a [u8],
    pub signature: &'a [u8],
}

impl<'a> FeeWitness<'a> {
    pub fn encode(&self) -> io::Result<Vec<u8>> {
        if self.keys.len() != KEY_PAIR_BYTES || self.signature.len() != SIGNATURE_BYTES {
            return Err(invalid());
        }
        Ok([
            FEE_TAG,
            &self.nonce.to_be_bytes(),
            &self.expires_daa.to_be_bytes(),
            &self.fee_limit.to_be_bytes(),
            self.keys,
            self.signature,
        ]
        .concat())
    }

    fn decode(raw: &'a [u8]) -> io::Result<Self> {
        let raw = raw.strip_prefix(FEE_TAG).filter(|r| r.len() + 8 == WITNESS_BYTES).ok_or_else(invalid)?;
        let word = |i| u64::from_be_bytes(raw[i..i + 8].try_into().expect("fixed fee witness"));
        let (keys, signature) = raw[24..].split_at(KEY_PAIR_BYTES);
        Ok(Self { nonce: word(0), expires_daa: word(8), fee_limit: word(16), keys, signature })
    }

    /// Reuse V1's checked amounts, owner, caps and nonce preimage inside
    /// a strictly separate V2 domain. The legacy operation here is only a
    /// preimage selector and is neither encoded nor selectable on V2 wire.
    pub fn digest(&self, context: &Context, tx: &Transaction, entry: &UtxoEntry, daa: u64) -> io::Result<Hash64> {
        let mut unsigned = tx.clone();
        unsigned.inputs.first_mut().ok_or_else(invalid)?.signature_script.clear();
        let input = &unsigned.inputs[0];
        let inputs = [Input {
            txid: input.previous_outpoint.transaction_id,
            index: input.previous_outpoint.index,
            sequence: input.sequence,
            owner: p2pkh_mldsa87_payload(&entry.script_public_key).ok_or_else(invalid)?,
            amount: entry.amount,
            unencumbered: true,
        }];
        let outputs = tx
            .outputs
            .iter()
            .map(|o| Ok(Output { owner: p2pkh_mldsa87_payload(&o.script_public_key).ok_or_else(invalid)?, amount: o.value }))
            .collect::<io::Result<Vec<_>>>()?;
        let body = context
            .digest(
                &Request {
                    operation: Operation::CryptoRecoveryActivate,
                    payload: hash(&unsigned),
                    nonce: self.nonce,
                    expires_daa: self.expires_daa,
                    fee_limit: self.fee_limit,
                    inputs: &inputs,
                    outputs: &outputs,
                },
                daa,
            )
            .map_err(|_| invalid())?;
        Ok(blake2b_512_keyed(FEE_DOMAIN, body.as_byte_slice()))
    }
}

fn check_capacity(
    params: &Params,
    policy: &Policy<'_>,
    block: &Block<'_>,
    tx: &impl VerifiableTransaction,
    votes: u64,
) -> io::Result<Resources> {
    let raw = tx.tx();
    let tx_bytes = transaction_estimated_serialized_size(raw).max(borsh::object_length(raw)? as u64);
    if tx_bytes > PALW_STANDARD_TX_BYTES
        || policy.total.0.contains(&u64::MAX)
        || policy.storage_mass == u64::MAX
        || policy.slh_verify_work == 0
        || params.mass_per_tx_byte == 0
    {
        return Err(invalid());
    }
    tx_bytes
        .checked_mul(params.mass_per_tx_byte)
        .and_then(|a| a.checked_add(tx_bytes.checked_mul(params.mass_per_script_pub_key_byte)?))
        .and_then(|a| a.checked_add(params.mass_per_sig_op))
        .ok_or_else(invalid)?;
    let calc = MassCalculator::new_with_consensus_params(params);
    let masses = calc.calc_non_contextual_masses(raw);
    let storage = calc.calc_contextual_masses(tx).ok_or_else(invalid)?.storage_mass;
    if raw.mass() != storage
        || masses.max().max(storage) > params.max_block_mass.min(PALW_MIRRORED_STANDARD_TX_MASS)
        || policy.storage_mass.min(params.max_block_mass).checked_sub(block.reserved.storage_mass).is_none_or(|n| n < storage)
    {
        return Err(invalid());
    }
    let work = policy.slh_verify_work.checked_mul(1 + votes).ok_or_else(invalid)?;
    let required = Resources([masses.compute_mass, masses.transient_mass, work, tx_bytes, tx_bytes, tx_bytes]);
    let mut available = policy.total;
    for lane in &mut available.0[..2] {
        *lane = (*lane).min(params.max_block_mass);
    }
    let r = block.reserved;
    for used in [r.used, r.tb1, r.court, r.gc2, required] {
        available = available.subtract(used).ok_or_else(invalid)?;
    }
    Ok(required)
}

fn selected_ballot(
    state: &State,
    params: &Params,
    policy: &Policy<'_>,
    block: &Block<'_>,
    decision: &FrozenDecision<'_>,
) -> io::Result<(Ballot, (Hash64, Hash64, Hash64), Hash64)> {
    let daa = block.accepting_daa;
    let launch = params.native_pq_launch().ok_or_else(invalid)?;
    let network = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
    if params.genesis.hash == crate::config::genesis::PALW_T12_GENESIS.hash
        || !block.window.allows(params, block.selected.parent(), block.containing_daa, daa)
        || block.block == Hash64::default()
        || block.block == block.window.parent
        || state.last_block == Some(block.block)
        || decision.network != network
        || decision.genesis != params.genesis.hash
        || decision.roster_generation != launch.recovery_generation
        || decision.roster.len() != launch.recovery_roster.len()
        || decision.roster.iter().zip(launch.recovery_roster).any(|(seat, key)| seat.keys != key)
        || decision.parent == Hash64::default()
        || decision.prerequisite_state == Hash64::default()
        || policy.enrolled == Hash64::default()
        || decision.proposal == Hash64::default()
        || decision.opens_daa < block.window.opens_daa
        || decision.expires_daa > block.window.closes_daa
        || block.containing_daa < decision.opens_daa
    {
        return Err(invalid());
    }
    let anchor_daa = block.selected.anchor_daa(decision.parent, decision.prerequisite_state)?.ok_or_else(invalid)?;
    if anchor_daa > decision.opens_daa
        || !block.selected.contains(decision.parent)?
        || state.last_block.map(|id| block.selected.contains(id)).transpose()? == Some(false)
        || policy.restrictions()? != policy.plan.restrictions
        || block.selected.policy_generation()? != (decision.prior_policy, decision.generation)
    {
        return Err(invalid());
    }
    let mut roster = Vec::new();
    roster.extend_from_slice(&decision.roster_generation.to_be_bytes());
    for seat in decision.roster {
        roster.extend_from_slice(seat.id.as_byte_slice());
        roster.extend_from_slice(seat.operator.as_byte_slice());
        roster.extend_from_slice(seat.keys);
    }
    let roster = blake2b_512_keyed(b"MISAKA/isolated/recovery-v2/roster", &roster);
    let p = policy.plan;
    let plan_bytes = borsh::to_vec(&(p.restrictions, p.frozen_policy, p.successor_policy, p.successor_descriptor, p.minimum_notice))?;
    let enrolment = (policy.enrolled, roster, blake2b_512_keyed(b"MISAKA/isolated/recovery-v2/plan", &plan_bytes));
    let next_policy = match decision.authority {
        Authority::FreezeMlDsa87 { .. } if state.freeze.is_none() => policy.plan.frozen_policy,
        Authority::ActivateRecovery { freeze_decision, successor_policy, .. }
            if state.successor.is_none() && state.enrolment == Some(enrolment) =>
        {
            let freeze = state
                .freeze
                .as_ref()
                .filter(|r| {
                    r.id == freeze_decision
                        && r.generation == decision.generation
                        && r.activation_daa <= anchor_daa
                        && r.anchor != decision.parent
                        && r.policy == decision.prior_policy
                })
                .ok_or_else(invalid)?;
            if !block.selected.contains(freeze.block)? {
                return Err(invalid());
            }
            successor_policy
        }
        _ => return Err(invalid()),
    };
    let ballot = Ballot::new(decision, policy.plan, policy.enrolled, daa).map_err(|_| invalid())?;
    Ok((ballot, enrolment, next_policy))
}

pub fn preview(
    state: &State,
    params: &Params,
    policy: &Policy<'_>,
    block: &Block<'_>,
    decision: &FrozenDecision<'_>,
    tx: &impl VerifiableTransaction,
) -> io::Result<Effect> {
    let (ballot, enrolment, next_policy) = selected_ballot(state, params, policy, block, decision)?;
    let mut after = state.expired_at(block.accepting_daa);
    // Pin witness and interior-mutable storage Mass to the exact transaction
    // inspected and charged. The host binds this hash into accepted history.
    let snapshot = tx.tx().clone();
    let raw = &snapshot;
    if raw.version != TX_VERSION
        || raw.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
        || raw.gas != 0
        || raw.inputs.len() != 1
        || params.max_tx_inputs < 1
        || raw.outputs.len() > 1
        || raw.outputs.len() > params.max_tx_outputs
        || raw.outputs.iter().any(|out| out.script_public_key.script().len() > params.max_script_public_key_len)
        || raw.inputs[0].sig_op_count != 1
        || !raw.id_is_current()
    {
        return Err(invalid());
    }
    let action = decode(&raw.payload, ballot.id())?;
    if after.pending.as_ref().is_some_and(|p| p.ballot != ballot.id() || p.expires != decision.expires_daa) {
        return Err(invalid());
    }
    let witness = FeeWitness::decode(&raw.inputs[0].signature_script)?;
    let payer = policy.payer;
    if payer.network != decision.network
        || payer.genesis != decision.genesis
        || payer.plan != policy.enrolled
        || payer.crypto_generation != decision.generation
        || payer.account != payer.pre_enrolled
        || payer.next_nonce != state.nonce
        || witness.expires_daa != decision.expires_daa
        || !payer.account.matches_keys(witness.keys)
        || block.selected.payer_account(payer.account.owner)? != Some(payer.account)
    {
        return Err(invalid());
    }
    let input = raw.inputs[0].previous_outpoint;
    let funds = block.selected.ordinary_funds(&input, block.accepting_daa)?.filter(|u| tx.utxo(0) == Some(u)).ok_or_else(invalid)?;
    if funds.amount > MAX_SOMPI
        || (funds.is_coinbase && block.accepting_daa.saturating_sub(funds.block_daa_score) < params.coinbase_maturity())
    {
        return Err(invalid());
    }
    let populated = PopulatedTransaction::new(raw, vec![funds.clone()]);
    let required = check_capacity(params, policy, block, &populated, if matches!(action, Action::Vote(..)) { 1 } else { 0 })?;
    match action {
        Action::Vote(seat, signature) => {
            let pending = after.pending.get_or_insert_with(|| Pending {
                ballot: ballot.id(),
                expires: decision.expires_daa,
                votes: BTreeMap::new(),
            });
            if pending.votes.contains_key(&seat) || !ballot.verify_seat(decision, seat, signature) {
                return Err(invalid());
            }
            pending.votes.insert(
                seat,
                VoteRef {
                    block: block.block,
                    tx: raw.id(),
                    signature: blake2b_512_keyed(b"MISAKA/isolated/recovery-v2/vote-bytes", signature),
                },
            );
        }
        Action::Apply(mask) => {
            let quorum = 2 * ((decision.roster.len() - 1) / 3) + 1;
            if mask.count_ones() as usize != quorum {
                return Err(invalid());
            }
            let pending = after.pending.take().ok_or_else(invalid)?;
            let mut votes = BTreeMap::new();
            for seat in (0..64u8).filter(|&seat| mask & (1u64 << seat) != 0) {
                let vote = pending.votes.get(&seat).filter(|v| v.block != block.block).ok_or_else(invalid)?;
                if !block.selected.contains(vote.block)? {
                    return Err(invalid());
                }
                votes.insert(seat, *vote);
            }
            let record = Decision {
                id: ballot.id(),
                anchor: decision.parent,
                block: block.block,
                tx: raw.id(),
                activation_daa: decision.activation_daa,
                policy: next_policy,
                generation: decision.generation.checked_add(1).ok_or_else(invalid)?,
                votes,
            };
            if matches!(decision.authority, Authority::FreezeMlDsa87 { .. }) {
                after.freeze = Some(record);
                after.enrolment = Some(enrolment);
            } else {
                after.successor = Some(record);
            }
        }
    }
    let digest = witness.digest(&payer, raw, &funds, block.accepting_daa)?;
    let payer_key = &witness.keys[KEY_PAIR_BYTES - 64..];
    if payer_key.iter().all(|&byte| byte == 0)
        || !verify(SignaturePolicy::SlhDsaShake256s, payer_key, witness.signature, digest.as_byte_slice(), FEE_DOMAIN)
    {
        return Err(invalid());
    }
    let fee = funds.amount.checked_sub(raw.outputs.first().map_or(0, |o| o.value)).ok_or_else(invalid)?;
    let change = raw.outputs.first().map(|out| {
        (TransactionOutpoint::new(raw.id(), 0), UtxoEntry::new(out.value, out.script_public_key.clone(), block.accepting_daa, false))
    });
    after.nonce = state.nonce.checked_add(1).ok_or_else(invalid)?;
    after.last_block = Some(block.block);
    Ok(Effect {
        selected_parent: block.window.parent,
        before: state.clone(),
        after,
        input: (input, funds),
        change,
        fee,
        required,
        signed_tx_hash: hash(raw),
    })
}

#[cfg(test)]
mod tests;
