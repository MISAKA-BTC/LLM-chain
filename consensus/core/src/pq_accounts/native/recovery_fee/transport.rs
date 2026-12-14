//! One complete recovery decision and its paid transaction in a private block.
//! The caller resolves the plan, reservation and accepted prefix independently.
//! Missing local data must be fetched before constructing this complete view.
use super::{
    SelectedParent,
    acceptance::{self, Authority, VerifiedFee},
    ledger::Window,
    transport_capacity::{self, Budget, Report},
};
use crate::{
    Hash64,
    config::params::Params,
    mldsa87_primitives::p2pkh_mldsa87_payload,
    palw_attempt_v2::palw_network_domain_v2_for,
    palw_kernel_route_v1::PalwKernelRouteStateV1,
    tx::{TransactionOutpoint, UtxoEntry, VerifiableTransaction},
    utxo::{utxo_collection::UtxoCollection, utxo_diff::UtxoDiff},
};
pub use misaka_pq_auth::governance_draft::transport::Binding;
use misaka_pq_auth::{
    account::recovery_fee::{Context, Operation},
    governance_draft::{
        Authority as DecisionPurpose, EmergencyPlan, FrozenDecision, VerifiedFreeze,
        transport::{self, Purpose},
    },
};
use std::{collections::HashSet, io};

const LABEL: &[u8] = b"PQVOTE-TX/V1";
pub const PAYLOAD_BYTES: usize = LABEL.len() + 1 + 3 * 64 + 2;

pub fn payload(binding: Binding) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(PAYLOAD_BYTES);
    bytes.extend_from_slice(LABEL);
    bytes.push(match binding.purpose {
        Purpose::Freeze => b'F',
        Purpose::Activate => b'A',
    });
    for id in [binding.decision, binding.manifest, binding.ordered_digest] {
        bytes.extend_from_slice(id.as_byte_slice());
    }
    bytes.extend_from_slice(&[binding.frame_count, binding.vote_count]);
    bytes
}
fn matches(bytes: &[u8], purpose: u8) -> bool {
    if bytes.len() != PAYLOAD_BYTES || !bytes.starts_with(LABEL) || bytes[LABEL.len()] != purpose {
        return false;
    }
    let (ids, counts) = bytes[LABEL.len() + 1..].split_at(3 * 64);
    ids.chunks_exact(64).all(|id| id.iter().any(|&b| b != 0))
        && counts[0] > 0
        && counts[0] <= counts[1]
        && (3..=64).contains(&counts[1])
}
/// Decode the locator from the original fee transaction, not the archive.
/// This checks shape only. All authorization checks still apply at replay.
pub fn binding_from_payload(bytes: &[u8]) -> Option<Binding> {
    let purpose = match *bytes.get(LABEL.len())? {
        b'F' if is_freeze_payload(bytes) => Purpose::Freeze,
        b'A' if is_activation_payload(bytes) => Purpose::Activate,
        _ => return None,
    };
    let body = &bytes[LABEL.len() + 1..];
    Some(Binding {
        purpose,
        decision: Hash64::from_bytes(body[..64].try_into().ok()?),
        manifest: Hash64::from_bytes(body[64..128].try_into().ok()?),
        ordered_digest: Hash64::from_bytes(body[128..192].try_into().ok()?),
        frame_count: body[192],
        vote_count: body[193],
    })
}

pub fn is_activation_payload(bytes: &[u8]) -> bool {
    matches(bytes, b'A')
}
pub fn is_freeze_payload(bytes: &[u8]) -> bool {
    matches(bytes, b'F')
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid private recovery decision")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Current<'a> {
    Normal,
    Frozen(&'a FreezeEffect),
    Scheduled(&'a ActivationEffect),
}

/// A selected-state snapshot, not fields supplied by the carrier. Decisions
/// are indexed by transcript, not by manifest, fee payer or witness variant.
#[derive(Clone, Copy)]
pub struct Parent<'a> {
    /// Current generation in the authenticated prefix, including any
    /// earlier decision already accepted in this block.
    pub current: Current<'a>,
    pub window: Window,
    pub selected_parent: Hash64,
    pub prerequisite_state: Hash64,
    pub policy: Hash64,
    pub generation: u64,
    pub enrolled_plan: Hash64,
    pub registry: &'a PalwKernelRouteStateV1,
    pub utxos: &'a UtxoCollection,
    pub spendable: &'a UtxoCollection,
    pub decisions: &'a HashSet<Hash64>,
    pub txids: &'a HashSet<Hash64>,
    pub budget: &'a Budget,
}
/// These are all the frames in the block's recovery lane, in inclusion order.
#[derive(Clone, Copy)]
pub struct Block<'a> {
    pub parent: Parent<'a>,
    pub decision: FrozenDecision<'a>,
    pub binding: Binding,
    pub frames: &'a [Vec<u8>],
    pub max_frame_bytes: usize,
}

impl Block<'_> {
    fn check(&self, params: &Params, containing: u64, accepting: u64) -> io::Result<()> {
        let p = &self.parent;
        let d = self.decision;
        let launch = params.evm_pq_launch.ok_or_else(invalid)?;
        let network = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
        if !p.window.allows(params, p.selected_parent, containing, accepting)
            || d.network != network
            || d.genesis != params.genesis.hash
            || d.parent != p.selected_parent
            || d.prerequisite_state != p.prerequisite_state
            || d.prior_policy != p.policy
            || d.generation != p.generation
            || d.roster_generation != launch.recovery_generation
            || d.roster.len() != launch.recovery_roster.len()
            || !d.roster.iter().zip(launch.recovery_roster).all(|(seat, key)| seat.keys == key)
            || d.opens_daa > containing
            || d.expires_daa < accepting
            || [d.proposal, p.enrolled_plan, p.prerequisite_state, p.policy].contains(&Hash64::default())
            || p.registry.header.policy.network_domain != network.as_bytes()
            || p.decisions.contains(&self.binding.decision)
            || self.frames.len() != usize::from(self.binding.frame_count)
            || self.frames.is_empty()
            || self.frames.len() > 64
            || self.max_frame_bytes as u64 > crate::palw_mode_v2::PALW_STANDARD_TX_BYTES
            || self.frames.iter().any(|bytes| bytes.len() > self.max_frame_bytes)
            || d.transcript().map_err(|_| invalid())?.0 != self.binding.decision
        {
            return Err(invalid());
        }
        Ok(())
    }
    fn funds(&self, point: &TransactionOutpoint) -> Option<&UtxoEntry> {
        self.parent.spendable.get(point).filter(|u| self.parent.utxos.get(point) == Some(*u))
    }
    fn measure(&self, params: &Params, tx: &impl VerifiableTransaction, c: u64, a: u64) -> io::Result<Report> {
        self.check(params, c, a)?;
        if tx.tx().payload != payload(self.binding)
            || !tx.tx().id_is_current()
            || self.parent.txids.contains(&tx.tx().id())
            || c < self.parent.budget.opens_daa
        {
            return Err(invalid());
        }
        let frames = self.frames.iter().map(Vec::as_slice).collect::<Vec<_>>();
        transport_capacity::preflight(params, tx, &frames, a, self.parent.budget).map_err(|_| invalid())
    }
    fn diff(&self, tx: &impl VerifiableTransaction, daa: u64) -> io::Result<UtxoDiff> {
        let mut diff = UtxoDiff::default();
        diff.add_transaction(tx, daa).map_err(|_| invalid())?;
        if diff.add.len() != tx.tx().outputs.len()
            || diff.remove.len() != tx.tx().inputs.len()
            || diff.add.keys().any(|point| self.parent.utxos.contains_key(point))
            || diff.remove.iter().any(|(point, u)| self.funds(point) != Some(u))
        {
            return Err(invalid());
        }
        Ok(diff)
    }
}

/// Retain the decision, not a cached approval bit. Restoring a selected
/// freeze requires the original certificate and its acceptance context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FreezeEffect {
    pub binding: Binding,
    pub parent: Hash64,
    pub accepted: u64,
    pub activation: u64,
    pub plan: Hash64,
    pub fee_tx: Hash64,
    /// Local replay pin covering both the witness and mass.
    pub signed_fee_hash: Hash64,
    pub utxos: UtxoDiff,
    pub cost: Report,
}
#[derive(Clone, Copy)]
pub struct FreezeView<'a> {
    pub block: Block<'a>,
    pub plan: EmergencyPlan,
}
impl<'a> FreezeView<'a> {
    pub fn window(&self) -> &Window {
        &self.block.parent.window
    }
    pub fn registry(&self) -> &PalwKernelRouteStateV1 {
        self.block.parent.registry
    }
    pub fn selected_parent(&self) -> Hash64 {
        self.block.parent.selected_parent
    }
    fn certificate(&self, daa: u64) -> io::Result<VerifiedFreeze<'a>> {
        let b = &self.block;
        transport::verify_freeze(b.decision, daa, self.plan, b.parent.enrolled_plan, b.binding, b.frames, b.max_frame_bytes)
            .map_err(|_| invalid())
    }
    pub fn preview(
        &self,
        params: &Params,
        tx: &impl VerifiableTransaction,
        c: u64,
        a: u64,
        native_fee: u64,
    ) -> Result<FreezeEffect, acceptance::Error> {
        self.prepare(params, tx, c, a, native_fee).map_err(|_| reject())
    }
    fn prepare(&self, params: &Params, tx: &impl VerifiableTransaction, c: u64, a: u64, native_fee: u64) -> io::Result<FreezeEffect> {
        let b = &self.block;
        let cost = b.measure(params, tx, c, a)?;
        if self.block.parent.current != Current::Normal
            || !is_freeze_payload(&tx.tx().payload)
            || native_fee == 0
            || cost.fee != native_fee
            || !self.registry().pq_normal_active(a)?
            || self.registry().aux.contains_key(&(crate::pq_accounts::TABLE, crate::pq_accounts::FREEZE.to_vec()))
        {
            return Err(invalid());
        }
        let utxos = b.diff(tx, a)?;
        let payer = p2pkh_mldsa87_payload(&tx.utxo(0).ok_or_else(invalid)?.script_public_key).ok_or_else(invalid)?;
        if utxos.remove.values().chain(utxos.add.values()).any(|u| p2pkh_mldsa87_payload(&u.script_public_key) != Some(payer)) {
            return Err(invalid());
        }
        self.certificate(a)?;
        Ok(FreezeEffect {
            binding: b.binding,
            parent: self.selected_parent(),
            accepted: a,
            activation: b.decision.activation_daa,
            plan: b.parent.enrolled_plan,
            fee_tx: tx.tx().id(),
            signed_fee_hash: crate::hashing::tx::hash(tx.tx()),
            utxos,
            cost,
        })
    }
}
fn reject() -> acceptance::Error {
    acceptance::Error::Invalid(super::isolated_v1::Error::Fee(super::Error::UnauthorizedPayload))
}
impl FreezeView<'_> {
    pub fn preflight(&self, params: &Params, tx: &impl VerifiableTransaction, c: u64, a: u64) -> Result<Report, acceptance::Error> {
        if self.block.parent.current != Current::Normal || !is_freeze_payload(&tx.tx().payload) {
            return Err(reject());
        }
        self.block.measure(params, tx, c, a).map_err(|_| reject())
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActivationEffect {
    pub binding: Binding,
    pub parent: Hash64,
    pub freeze: Hash64,
    pub accepted: u64,
    pub activation: u64,
    pub successor_policy: Hash64,
    pub generation: u64,
    pub fee_tx: Hash64,
    /// Local replay pin covering both the witness and mass.
    pub signed_fee_hash: Hash64,
    pub next_fee_nonce: u64,
    pub payer: Hash64,
    pub utxos: UtxoDiff,
    pub cost: Report,
}

/// Only a previously selected freeze can authorize the successor. The freeze
/// and the new ballot have distinct parents and separate signature domains.
pub struct ActivationView<'a> {
    block: Block<'a>,
    fee: Context,
    prior: FreezeView<'a>,
    accepted: u64,
    selected: Hash64,
    maturity: u64,
}
impl<'a> ActivationView<'a> {
    /// Original, immutable inputs. Access alone does not establish acceptance.
    pub fn block(&self) -> &Block<'a> {
        &self.block
    }

    pub fn new(
        params: &Params,
        block: Block<'a>,
        fee: Context,
        previous: &FreezeView<'a>,
        selected: &FreezeEffect,
    ) -> io::Result<Self> {
        let p = &block.parent;
        let d = block.decision;
        let prior = &previous.block;
        let id = selected.binding.decision;
        let DecisionPurpose::ActivateRecovery { plan, freeze_decision, .. } = d.authority else { return Err(invalid()) };
        if p.current != Current::Frozen(selected)
            || prior.parent.current != Current::Normal
            || !p.decisions.contains(&id)
            || !p.txids.contains(&selected.fee_tx)
            || selected.binding != prior.binding
            || selected.parent != prior.parent.selected_parent
            || selected.plan != prior.parent.enrolled_plan
            || selected.activation != prior.decision.activation_daa
            || selected.activation > d.opens_daa
            || selected.plan != plan
            || freeze_decision != id
            || p.enrolled_plan != plan
            || fee.network != d.network
            || fee.genesis != d.genesis
            || fee.plan != plan
            || fee.crypto_generation != d.generation
            || fee.account != fee.pre_enrolled
            || fee.allowed != Operation::CryptoRecoveryActivate
            || block.binding.purpose != Purpose::Activate
            || !p.registry.pq_normal_active(d.opens_daa)?
        {
            return Err(invalid());
        }
        // This lane has a dedicated selected decision index, distinct from
        // legacy LMCFRZ01. Never reinterpret a legacy row as a new ballot.
        if p.registry.aux.contains_key(&(crate::pq_accounts::TABLE, crate::pq_accounts::FREEZE.to_vec())) {
            return Err(invalid());
        }
        prior.check(params, selected.accepted, selected.accepted)?;
        block.check(params, p.window.opens_daa.max(d.opens_daa), p.window.opens_daa.max(d.opens_daa))?;
        Ok(Self { block, fee, prior: *previous, accepted: selected.accepted, selected: id, maturity: params.coinbase_maturity() })
    }
    pub fn window(&self) -> &Window {
        &self.block.parent.window
    }
    pub fn preflight(&self, params: &Params, tx: &impl VerifiableTransaction, c: u64, a: u64) -> Result<Report, acceptance::Error> {
        if !is_activation_payload(&tx.tx().payload) {
            return Err(reject());
        }
        let mut cost = self.block.measure(params, tx, c, a).map_err(|_| reject())?;
        // The validator and the final preview each verify the current votes
        // and payer and reconstitute the prior freeze from its signed frames.
        let extra = cost.slh_verifications.checked_add(2 * u64::from(self.prior.block.binding.vote_count)).ok_or_else(reject)?;
        let work = extra.checked_mul(self.block.parent.budget.slh_verify_work).ok_or_else(reject)?;
        cost.remaining.0[2] = cost.remaining.0[2].checked_sub(work).ok_or_else(reject)?;
        cost.required.0[2] = cost.required.0[2].checked_add(work).ok_or_else(reject)?;
        cost.slh_verifications = cost.slh_verifications.checked_add(extra).ok_or_else(reject)?;
        Ok(cost)
    }
    pub fn preview(
        &self,
        params: &Params,
        tx: &impl VerifiableTransaction,
        c: u64,
        a: u64,
        expected: VerifiedFee,
    ) -> Result<ActivationEffect, acceptance::Error> {
        let report = self.preflight(params, tx, c, a)?;
        let checked = acceptance::verify(params, self, tx, a)?;
        if checked != expected || checked.fee() != report.fee || checked.operation() != Operation::CryptoRecoveryActivate {
            return Err(acceptance::Error::Changed);
        }
        let b = &self.block;
        let DecisionPurpose::ActivateRecovery { successor_policy, .. } = b.decision.authority else { return Err(reject()) };
        let utxos = b.diff(tx, a).map_err(|_| reject())?;
        Ok(ActivationEffect {
            binding: b.binding,
            parent: self.selected_parent(),
            freeze: self.selected,
            accepted: a,
            activation: b.decision.activation_daa,
            successor_policy,
            generation: b.decision.generation.checked_add(1).ok_or_else(reject)?,
            fee_tx: checked.txid(),
            signed_fee_hash: crate::hashing::tx::hash(tx.tx()),
            next_fee_nonce: checked.nonce().checked_add(1).ok_or_else(reject)?,
            payer: checked.owner(),
            utxos,
            cost: report,
        })
    }
}
impl SelectedParent for ActivationView<'_> {
    fn registry(&self) -> &PalwKernelRouteStateV1 {
        self.block.parent.registry
    }
    fn ordinary_funds(&self, point: &TransactionOutpoint, daa: u64) -> io::Result<Option<UtxoEntry>> {
        Ok(self
            .block
            .funds(point)
            .filter(|u| u.block_daa_score <= daa && (!u.is_coinbase || daa - u.block_daa_score >= self.maturity))
            .cloned())
    }
    fn authorized_recovery(&self, body: &[u8], payer: Hash64, daa: u64) -> io::Result<Context> {
        let b = &self.block;
        if payer != self.fee.account.owner
            || body != payload(b.binding)
            || b.parent.decisions.contains(&b.binding.decision)
            || !(b.parent.window.opens_daa..=b.parent.window.closes_daa).contains(&daa)
            || !(b.parent.budget.opens_daa..=b.parent.budget.expires_daa).contains(&daa)
        {
            return Err(invalid());
        }
        let freeze = self.prior.certificate(self.accepted)?;
        transport::verify_successor(&b.decision, daa, &freeze, Some(self.selected), b.binding, b.frames, b.max_frame_bytes)
            .map_err(|_| invalid())?;
        Ok(self.fee)
    }
}
impl Authority for ActivationView<'_> {
    fn selected_parent(&self) -> Hash64 {
        self.block.parent.selected_parent
    }
    fn operation_applied(&self, _: Hash64) -> io::Result<bool> {
        Ok(self.block.parent.decisions.contains(&self.block.binding.decision))
    }
    fn txid_applied(&self, id: Hash64) -> io::Result<bool> {
        Ok(self.block.parent.txids.contains(&id))
    }
}
