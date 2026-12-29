//! Private, one-owner, one-sponsor continuation of an authenticated V2
//! history. The native validator checks header, locks, fee and relay rules.
//! Publish this overlay, funds and receipts only within one host batch.
use super::*;
use misaka_pq_auth::account::recovery_window::{self as window, signed};
use std::collections::BTreeSet;

mod frame;
#[cfg(any(test, feature = "private-integration-config"))]
pub(super) fn payment_witness(script: &[u8]) -> io::Result<FeeWitness<'_>> {
    frame::witness(script)
}
mod read;
pub use read::{CredentialRead, OwnerObservation, OwnerRead, Retraction, Status, SuccessorReceipt};
pub mod spend;
pub use frame::{DOMAIN, is_frame, payload};
pub use signed::{Enrollment, Terms};
pub const REGISTRATION_KEY_BYTES: usize = KEY_PAIR_BYTES;
pub const REGISTRATION_SLH_BYTES: usize = SIGNATURE_BYTES;

/// Only structural checks are possible from an effect row alone. For a
/// resolution, Ledger::apply also retrieves the exact original request.
pub(super) fn matches_expiry(tx: &Transaction, expires: u64, accepting: Option<u64>) -> bool {
    let Ok((_, action)) = frame::decode(&tx.payload) else { return false };
    match action {
        signed::Signed::Request { expires: deadline, .. } => expires == deadline,
        signed::Signed::Cancel { id, accepted, .. } | signed::Signed::Finalize { id, accepted, .. } => {
            id != Hash64::default()
                && accepted.block != Hash64::default()
                && accepted.daa < expires
                && accepting.is_none_or(|daa| accepted.daa <= daa)
        }
    }
}

/// The host resolves this from the pre-freeze registry plus current health.
/// A committee decision alone does not grant owner or sponsor permission.
#[derive(Clone, Copy, Debug)]
pub struct Registration {
    pub consent: Hash64,
    /// Owner counter at handoff, distinct from the sponsor counter in State.
    pub initial_nonce: u64,
    pub payment: Hash64,
    pub dependencies_healthy: bool,
    pub recovery_healthy: bool,
    pub cancellation_healthy: bool,
    pub active: bool,
    pub payer_healthy: bool,
}

pub fn payment_id(policy: &Policy<'_>, consent: Hash64) -> io::Result<Hash64> {
    let restrictions = policy.restrictions()?;
    Ok(blake2b_512_keyed(
        b"MISAKA/isolated/owner-window/paid-actions/v1",
        &[consent.as_byte_slice().as_slice(), policy.enrolled.as_byte_slice(), restrictions.as_byte_slice()].concat(),
    ))
}

/// Immutable facts supplied by the authenticated pre-freeze view. The
/// sponsor permission is independent of the owner's dual signature.
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize)]
pub struct Grant {
    pub anchor: Hash64,
    pub consent: Hash64,
    pub payment: Hash64,
    pub initial_nonce: u64,
}

fn check_decisions(params: &Params, policy: &Policy<'_>, block: &Block<'_>, state: &State, enrollment: &Enrollment) -> io::Result<()> {
    state.check_rows()?;
    let freeze = state.freeze().ok_or_else(invalid)?;
    let activation = state.successor().ok_or_else(invalid)?;
    let (plan, _, descriptor) = state.enrolment.ok_or_else(invalid)?;
    let view = block.selected;
    let terms = enrollment.terms();
    let payer = policy.payer;
    let network = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
    if params.genesis.hash == crate::config::genesis::PALW_T12_GENESIS.hash
        || !block.window.allows(params, view.parent(), block.containing_daa, block.accepting_daa)
        || block.block == Hash64::default()
        || block.block == view.parent()
        || block.containing_daa < activation.activation_daa
        || state.last_block.is_none()
        || state.pending.is_some()
        || plan != policy.enrolled
        || descriptor != plan_id(policy)?
        || policy.restrictions()? != policy.plan.restrictions
        || freeze.policy != policy.plan.frozen_policy
        || activation.policy != policy.plan.successor_policy
        || freeze.generation.checked_add(1) != Some(activation.generation)
        || !view.contains(freeze.anchor)?
        || !view.contains(activation.anchor)?
        || !view.contains(freeze.block)?
        || !view.contains(activation.block)?
        || view.policy_generation()? != (activation.policy, activation.generation)
        || terms.network != network
        || terms.genesis != params.genesis.hash
        || terms.plan != plan
        || terms.successor_policy != activation.policy
        || payer.network != network
        || payer.genesis != terms.genesis
        || payer.plan != plan
    {
        return Err(invalid());
    }
    // A retained decision row cannot stand in for the selected paid votes.
    for vote in freeze.votes.values().chain(activation.votes.values()) {
        if !view.contains(vote.block)? {
            return Err(invalid());
        }
    }
    if view.parent() != block.window.parent {
        return Err(invalid());
    }
    Ok(())
}

fn selected<'a>(
    params: &Params,
    policy: &Policy<'_>,
    block: &Block<'_>,
    state: &State,
    enrollment: &'a Enrollment,
) -> io::Result<(signed::Selected<'a>, Grant)> {
    check_decisions(params, policy, block, state, enrollment)?;
    let freeze = state.freeze().ok_or_else(invalid)?;
    let activation = state.successor().ok_or_else(invalid)?;
    let view = block.selected;
    let terms = enrollment.terms();
    let payer = policy.payer;
    if view.active_successor(terms.account.owner)?.is_some()
        || view.payer_account(terms.account.owner)? != Some(terms.account)
        || payer.account != payer.pre_enrolled
        || payer.crypto_generation != activation.generation
        || payer.next_nonce != state.nonce
        || view.payer_account(payer.account.owner)? != Some(payer.account)
    {
        return Err(invalid());
    }
    let registration = view.owner_registration(terms.account.owner, freeze.anchor)?.ok_or_else(invalid)?;
    if !registration.payer_healthy
        || (payer.account.owner == terms.account.owner && !registration.recovery_healthy)
        || registration.consent != enrollment.id()
        || registration.payment != payment_id(policy, enrollment.id())?
    {
        return Err(invalid());
    }
    let credentials = signed::Selected {
        enrollment,
        registered: Some(registration.consent),
        current: terms.account,
        freeze: freeze.id,
        activation: activation.id,
        crypto_generation: activation.generation,
        activation_daa: activation.activation_daa,
        frozen: true,
        active: registration.active,
        dependencies_healthy: registration.dependencies_healthy,
        recovery_healthy: registration.recovery_healthy,
        cancellation_healthy: registration.cancellation_healthy,
    };
    Ok((
        credentials,
        Grant {
            anchor: freeze.anchor,
            consent: registration.consent,
            payment: registration.payment,
            initial_nonce: registration.initial_nonce,
        },
    ))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ledger {
    // Rebuilt from the authenticated handoff. This is in-memory state only.
    genesis: Hash64,
    payer: AccountPolicy,
    initial_payer_nonce: u64,
    transport: State,
    grant: Grant,
    history: Option<Hash64>,
    owner: window::State,
    operations: BTreeSet<Hash64>,
    transactions: BTreeSet<Hash64>,
    fees: u64,
}

#[must_use]
pub struct Receipt {
    position: window::Position,
    operation: Hash64,
    txid: Hash64,
    effect: Effect,
    change: window::Change,
    total: u64,
    previous: Option<Hash64>,
    history: Hash64,
    checkpoint: Vec<u8>,
    grant: Grant,
}

/// A byte comparison aid only. The digest is not a credential.
pub fn checkpoint_id(checkpoint: &[u8]) -> Hash64 {
    blake2b_512_keyed(b"MISAKA/isolated/native/owner-journal/v1", checkpoint)
}

impl Receipt {
    /// Compare-only projection for an isolated journal. Never deserialize
    /// this into an authorized owner state. Recheck the signed history.
    pub fn checkpoint(&self) -> &[u8] {
        &self.checkpoint
    }
    pub fn links(&self) -> (Option<Hash64>, Hash64) {
        (self.previous, self.history)
    }
    pub fn grant(&self) -> Grant {
        self.grant
    }
    pub fn transport(&self) -> &Effect {
        &self.effect
    }
    pub fn fee(&self) -> u64 {
        self.effect.fee
    }
    pub fn required(&self) -> Resources {
        self.effect.required
    }
    pub fn txid(&self) -> Hash64 {
        self.txid
    }
    pub fn position(&self) -> window::Position {
        self.position
    }
}

impl Ledger {
    /// Called at the handoff from V2 activation, never to resume a pending request.
    pub fn open(
        params: &Params,
        policy: &Policy<'_>,
        block: &Block<'_>,
        transport: State,
        enrollment: &Enrollment,
    ) -> io::Result<Self> {
        let (view, grant) = selected(params, policy, block, &transport, enrollment)?;
        if transport.last_block != transport.successor().map(|s| s.block) {
            return Err(invalid());
        }
        let owner = view.initial(grant.initial_nonce).map_err(|_| invalid())?;
        Ok(Self {
            genesis: params.genesis.hash,
            payer: policy.payer.account,
            initial_payer_nonce: transport.nonce(),
            transport,
            grant,
            history: None,
            owner,
            operations: BTreeSet::new(),
            transactions: BTreeSet::new(),
            fees: 0,
        })
    }

    fn check_counters(&self) -> io::Result<()> {
        let paid = u64::try_from(self.transactions.len()).map_err(|_| invalid())?;
        let requests = self.owner.next_nonce().checked_sub(self.grant.initial_nonce).ok_or_else(invalid)?;
        if self.operations.len() != self.transactions.len()
            || self.initial_payer_nonce.checked_add(paid) != Some(self.payer_nonce())
            || (paid == 0) != self.history.is_none()
            || (paid == 0) != (self.fees == 0)
            || requests > paid
            || paid - requests > requests
        {
            return Err(invalid());
        }
        Ok(())
    }

    pub fn history(&self) -> Option<Hash64> {
        self.history
    }
    pub fn grant(&self) -> Grant {
        self.grant
    }
    pub fn transport(&self) -> &State {
        &self.transport
    }
    pub fn owner(&self) -> &window::State {
        &self.owner
    }
    pub fn payer_nonce(&self) -> u64 {
        self.transport.nonce()
    }
    pub fn fees(&self) -> u64 {
        self.fees
    }

    /// Reconstruct the signable ID from the exact selected decisions and current nonce.
    pub fn request(
        &self,
        params: &Params,
        policy: &Policy<'_>,
        block: &Block<'_>,
        enrollment: &Enrollment,
        expires: u64,
        successor: &[u8; 64],
    ) -> io::Result<window::Request> {
        let last = self.transport.last_block.ok_or_else(invalid)?;
        if expires > block.window.closes_daa || (last != block.block && !block.selected.contains(last)?) {
            return Err(invalid());
        }
        self.credentials(params, policy, block, enrollment)?
            .request_at(&self.owner, block.accepting_daa, expires, successor)
            .map_err(|_| invalid())
    }

    #[cfg(any(test, feature = "private-integration-config"))]
    pub(super) fn fee_phase(
        &self, params: &Params, policy: &Policy<'_>, block: &Block<'_>, enrollment: &Enrollment, tx: &Transaction,
    ) -> io::Result<(quote::Phase, u64)> {
        let (owner, action) = frame::decode(&tx.payload)?;
        if owner != self.owner.original().owner || self.operations.contains(&super::super::acceptance::operation_id(&tx.payload)) {
            return Err(invalid());
        }
        match action {
            signed::Signed::Request { expires, proof } => {
                self.request(params, policy, block, enrollment, expires, proof.successor)?;
                Ok((quote::Phase::Request, expires))
            }
            signed::Signed::Cancel { accepted, id, .. } | signed::Signed::Finalize { accepted, id, .. } => {
                self.credentials(params, policy, block, enrollment)?;
                let pending = self.owner.pending_at(block.accepting_daa).map_err(|_| invalid())?.ok_or_else(invalid)?;
                let last = self.transport.last_block.ok_or_else(invalid)?;
                if pending.accepted != accepted || pending.request.id != id
                    || (last != block.block && !block.selected.contains(last)?)
                    || (accepted.block != block.block && !block.selected.contains(accepted.block)?)
                {
                    return Err(invalid());
                }
                let phase = if matches!(action, signed::Signed::Cancel { .. }) {
                    quote::Phase::Cancel
                } else {
                    if block.accepting_daa < pending.earliest { return Err(invalid()); }
                    quote::Phase::Finalize
                };
                Ok((phase, pending.request.expires))
            }
        }
    }

    fn credentials<'a>(
        &self,
        params: &Params,
        policy: &Policy<'_>,
        block: &Block<'_>,
        enrollment: &'a Enrollment,
    ) -> io::Result<signed::Selected<'a>> {
        self.check_counters()?;
        let (view, initial) = selected(params, policy, block, &self.transport, enrollment)?;
        if initial != self.grant || self.genesis != params.genesis.hash || self.payer != policy.payer.account {
            return Err(invalid());
        }
        Ok(view)
    }

    /// The caller holds the selected prefix and the native writer guard.
    /// The raw transaction and paid entry must be the ones checked by the validator.
    #[allow(clippy::too_many_arguments)]
    pub fn apply(
        &mut self,
        funds: &mut UtxoCollection,
        params: &Params,
        policy: &Policy<'_>,
        block: &Block<'_>,
        index: u32,
        enrollment: &Enrollment,
        tx: &impl VerifiableTransaction,
        native_fee: u64,
    ) -> io::Result<Receipt> {
        let view = self.credentials(params, policy, block, enrollment)?;
        let last = self.transport.last_block.ok_or_else(invalid)?;
        if last != block.block && !block.selected.contains(last)? {
            return Err(invalid());
        }
        let raw = tx.tx();
        if !is_frame(raw)
            || params.max_tx_inputs == 0
            || raw.outputs.len() > params.max_tx_outputs
            || raw.outputs.iter().any(|o| o.script_public_key.script().len() > params.max_script_public_key_len)
        {
            return Err(invalid());
        }
        let raw = raw.clone();
        let (owner, signed) = frame::decode(&raw.payload)?;
        let operation = super::super::acceptance::operation_id(&raw.payload);
        let txid = raw.id();
        if owner != self.owner.original().owner
            || !raw.id_is_current()
            || self.operations.contains(&operation)
            || self.transactions.contains(&txid)
        {
            return Err(invalid());
        }
        let daa = block.accepting_daa;
        let (expires, phase) = match signed {
            signed::Signed::Request { expires, .. } => (expires, quote::Phase::Request),
            signed::Signed::Cancel { accepted, .. } | signed::Signed::Finalize { accepted, .. } => {
                if accepted.block != block.block && !block.selected.contains(accepted.block)? {
                    return Err(invalid());
                }
                let pending = self.owner.pending_at(daa).map_err(|_| invalid())?.ok_or_else(invalid)?;
                (pending.request.expires, if matches!(signed, signed::Signed::Cancel { .. }) { quote::Phase::Cancel } else { quote::Phase::Finalize })
            }
        };
        let witness = frame::witness(&raw.inputs[0].signature_script)?;
        if witness.expires_daa != expires {
            return Err(invalid());
        }
        let input = raw.inputs[0].previous_outpoint;
        let entry = block
            .selected
            .ordinary_funds(&input, daa)?
            .filter(|u| tx.utxo(0) == Some(u) && funds.get(&input) == Some(u))
            .ok_or_else(invalid)?;
        let resolved = PopulatedTransaction::new(&raw, vec![entry.clone()]);
        let (cost, digest) = quote::measure(params, policy, block, &resolved, &witness, phase)?;
        let (fee, required) = (cost.fee, cost.required);
        let total = self.fees.checked_add(fee).ok_or_else(invalid)?;
        let key = &witness.keys[KEY_PAIR_BYTES - 64..];
        if fee != native_fee
            || key.iter().all(|&b| b == 0)
            || !verify(SignaturePolicy::SlhDsaShake256s, key, witness.signature, digest.as_byte_slice(), DOMAIN)
        {
            return Err(invalid());
        }
        let position = window::Position { block: block.block, index, daa };
        let mut staged = self.owner;
        let change = view.apply(&mut staged, position, signed).map_err(|_| invalid())?;
        let mut after = self.transport.clone();
        after.nonce = after.nonce.checked_add(1).ok_or_else(invalid)?;
        after.last_block = Some(block.block);
        let effect = Effect {
            selected_parent: block.window.parent,
            before: self.transport.clone(),
            after,
            input: (input, entry),
            change: raw
                .outputs
                .first()
                .map(|out| (TransactionOutpoint::new(txid, 0), UtxoEntry::new(out.value, out.script_public_key.clone(), daa, false))),
            fee,
            required,
            signed_tx_hash: hash(&raw),
        };
        if tx.tx().mass() != raw.mass() || !effect.matches_transaction(tx.tx()) || block.selected.parent() != block.window.parent {
            return Err(invalid());
        }
        // The local replay index binds the exact branch, fee transaction
        // and owner outcome. It never replaces the original signatures.
        let previous = self.history;
        let pending = staged.pending_at(daa).map_err(|_| invalid())?.map(|p| {
            (p.request.id, p.request.successor_key, p.request.expires, p.earliest, p.accepted.block, p.accepted.index, p.accepted.daa)
        });
        let checkpoint = borsh::to_vec(&(
            (previous, block.window.parent, block.block, index, daa),
            (staged.rules().binding, self.grant, staged.next_nonce(), pending, staged.successor()),
            (operation, txid, effect.signed_tx_hash, total, effect.after.nonce, effect.required),
        ))?;
        let history = checkpoint_id(&checkpoint);
        // Effect checks both outpoints and the expected transport state
        // before its first mutation. No fallible operation follows.
        effect.apply(&mut self.transport, funds)?;
        self.owner = staged;
        self.operations.insert(operation);
        self.transactions.insert(txid);
        self.fees = total;
        self.history = Some(history);
        Ok(Receipt { position, operation, txid, effect, change, total, previous, history, checkpoint, grant: self.grant })
    }

    pub fn undo(
        &mut self,
        funds: &mut UtxoCollection,
        parent: Hash64,
        position: window::Position,
        receipt: &Receipt,
    ) -> io::Result<()> {
        self.check_counters()?;
        if receipt.grant != self.grant
            || receipt.position != position
            || !receipt.effect.matches_origin(parent, position.block)
            || self.history != Some(receipt.history)
            || self.fees != receipt.total
            || !self.operations.contains(&receipt.operation)
            || !self.transactions.contains(&receipt.txid)
        {
            return Err(invalid());
        }
        let mut staged = self.owner;
        receipt.change.undo(position, &mut staged).map_err(|_| invalid())?;
        let total = self.fees.checked_sub(receipt.fee()).ok_or_else(invalid)?;
        receipt.effect.undo(&mut self.transport, funds)?;
        self.owner = staged;
        self.operations.remove(&receipt.operation);
        self.transactions.remove(&receipt.txid);
        self.fees = total;
        self.history = receipt.previous;
        Ok(())
    }
}
