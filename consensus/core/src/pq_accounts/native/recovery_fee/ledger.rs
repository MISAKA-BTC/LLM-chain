//! Pinned, single-operation overlay for isolated admission. The host owns
//! the authenticated snapshot. No write to the legacy AccountPolicy table.
use super::{
    SelectedParent,
    acceptance::{self, Authority, VerifiedFee},
};
use crate::{
    Hash64,
    config::params::Params,
    mass::MassCalculator,
    network::NetworkType,
    palw_attempt_v2::palw_network_domain_v2_for,
    palw_kernel_route_v1::PalwKernelRouteStateV1,
    palw_mode_v2::PALW_MIRRORED_STANDARD_TX_MASS,
    pq_accounts::{FREEZE, FreezeRecord, TABLE, internal_address},
    tx::{PopulatedTransaction, TransactionOutpoint, UtxoEntry, VerifiableTransaction},
    utxo::{utxo_collection::UtxoCollection, utxo_diff::UtxoDiff},
};
pub use misaka_pq_auth::account::{
    isolated_recovery::{PAYLOAD_BYTES, claimed_owner},
    recovery_fee::Operation,
};
use misaka_pq_auth::{
    account::{
        isolated_recovery::{Context as Recovery, Transition},
        recovery_fee::Context as Fee,
    },
    freeze::FreezeContext,
};
use std::{collections::HashSet, io};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Window {
    pub genesis: Hash64,
    pub params_id: kaspa_hashes::Hash,
    pub parent: Hash64,
    pub opens_daa: u64,
    pub closes_daa: u64,
}
impl Window {
    pub fn allows(&self, params: &Params, parent: Hash64, containing: u64, accepting: u64) -> bool {
        params.net.network_type == NetworkType::Devnet
            && matches!(params.pq_enforcement, crate::config::params::PqEnforcementMode::Consensus)
            && params.pq_activation_daa_score <= self.opens_daa
            && params.genesis.hash == self.genesis
            && self.genesis != Hash64::default()
            && self.parent == parent
            && parent != Hash64::default()
            && self.opens_daa != 0
            && self.opens_daa <= containing
            && containing <= accepting
            && accepting <= self.closes_daa
            && self.closes_daa != u64::MAX
            && params.evm_pq_launch.is_some_and(|p| p.activation_daa <= self.opens_daa && p.validate_pins().is_ok())
            && self.params_id == params.consensus_params_id()
    }
}

/// Supplied by the selected state, never by the witness. The spendable
/// subset excludes collateral, reserves and other locks. Both indexes
/// include the accepted prefix of the current batch.
pub struct Snapshot<'a> {
    pub registry: &'a PalwKernelRouteStateV1,
    pub spendable: &'a UtxoCollection,
    pub operations: &'a HashSet<Hash64>,
    pub txids: &'a HashSet<Hash64>,
    pub fee: Fee,
    pub recovery: Recovery,
}
pub struct OwnerLedger<'a> {
    window: Window,
    maturity: u64,
    snapshot: Snapshot<'a>,
    effect: Option<Effect>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Effect {
    pub parent: Hash64,
    pub accepting_daa: u64,
    pub operation: Hash64,
    pub txid: Hash64,
    pub payer: Hash64,
    pub next_fee_nonce: u64,
    pub fee: u64,
    pub transition: Transition,
    pub utxos: UtxoDiff,
}
fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid isolated recovery context")
}

impl<'a> OwnerLedger<'a> {
    pub fn new(params: &Params, window: Window, snapshot: Snapshot<'a>) -> io::Result<Self> {
        if !window.allows(params, window.parent, window.opens_daa, window.opens_daa) {
            return Err(invalid());
        }
        let launch = params.evm_pq_launch.ok_or_else(invalid)?;
        let registry = snapshot.registry;
        let fee = snapshot.fee;
        let recovery = snapshot.recovery;
        let network = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
        let frozen: FreezeRecord = borsh::from_slice(registry.aux.get(&(TABLE, FREEZE.to_vec())).ok_or_else(invalid)?)?;
        let freeze = FreezeContext {
            network,
            parent: frozen.signed_parent,
            generation: launch.recovery_generation,
            recovery_keys: launch.recovery_roster,
        };
        if Hash64::from_bytes(registry.header.policy.network_domain) != network
            || fee.network != network
            || recovery.network != network
            || fee.genesis != window.genesis
            || recovery.genesis != window.genesis
            || fee.plan != recovery.plan
            || fee.crypto_generation != recovery.crypto_generation
            || fee.allowed != Operation::AuthRecover
            || fee.account != fee.pre_enrolled
            || frozen.signed_parent == Hash64::default()
            || frozen.roster_generation != launch.recovery_generation
            || frozen.boundary < launch.activation_daa
            || frozen.boundary > recovery.activation_daa
            || freeze.message(frozen.boundary) != Some(frozen.decision)
            || frozen.decision != recovery.freeze_decision
            || recovery.activation_daa > window.opens_daa
            || registry.pq_normal_active(window.opens_daa)?
            || recovery.pre_enrolled != Some(recovery.consent_id().map_err(|_| invalid())?)
        {
            return Err(invalid());
        }
        for account in [fee.account, recovery.account] {
            let address = internal_address(network, account.owner);
            if registry.pq_account(account.owner, address)? != Some(account)
                || launch.legacy_reserved.binary_search(&address).is_ok()
                || launch.contracts.iter().any(|p| p.address == address)
            {
                return Err(invalid());
            }
        }
        Ok(Self { window, maturity: params.coinbase_maturity(), snapshot, effect: None })
    }
    pub fn window(&self) -> &Window {
        &self.window
    }
    pub fn effect(&self) -> Option<&Effect> {
        self.effect.as_ref()
    }
    /// Recheck the validator's fee token and publish only a complete diff.
    pub fn apply(
        &mut self,
        params: &Params,
        tx: &impl VerifiableTransaction,
        containing: u64,
        accepting: u64,
        expected: VerifiedFee,
    ) -> Result<(), acceptance::Error> {
        if self.effect.is_some() || !self.window.allows(params, expected.selected_parent(), containing, accepting) {
            return Err(acceptance::Error::Changed);
        }
        acceptance::apply(params, self, tx, accepting, expected, |state, checked, raw| {
            let entries = raw
                .inputs
                .iter()
                .map(|i| state.ordinary_funds(&i.previous_outpoint, accepting)?.ok_or_else(invalid))
                .collect::<io::Result<Vec<_>>>()?;
            let restored = PopulatedTransaction::new(raw, entries);
            let mass =
                MassCalculator::new_with_consensus_params(params).calc_contextual_masses(&restored).ok_or_else(invalid)?.storage_mass;
            if mass != raw.mass() || mass > params.max_block_mass.min(PALW_MIRRORED_STANDARD_TX_MASS) {
                return Err(invalid());
            }
            let transition = state.snapshot.recovery.verify(&raw.payload, accepting).map_err(|_| invalid())?;
            let mut utxos = UtxoDiff::default();
            utxos.add_transaction(&restored, accepting).map_err(|_| invalid())?;
            if utxos.add.len() != raw.outputs.len()
                || utxos.remove.len() != raw.inputs.len()
                || utxos.add.keys().any(|p| state.snapshot.spendable.contains_key(p))
            {
                return Err(invalid());
            }
            state.effect = Some(Effect {
                parent: state.window.parent,
                accepting_daa: accepting,
                operation: checked.operation_id(),
                txid: checked.txid(),
                payer: checked.owner(),
                next_fee_nonce: checked.nonce().checked_add(1).ok_or_else(invalid)?,
                fee: checked.fee(),
                transition,
                utxos,
            });
            Ok(())
        })
    }
    pub fn undo(&mut self, expected: &Effect) -> io::Result<()> {
        if self.effect.as_ref() != Some(expected) {
            return Err(invalid());
        }
        self.effect = None;
        Ok(())
    }
}
impl SelectedParent for OwnerLedger<'_> {
    fn registry(&self) -> &PalwKernelRouteStateV1 {
        self.snapshot.registry
    }
    fn ordinary_funds(&self, point: &TransactionOutpoint, daa: u64) -> io::Result<Option<UtxoEntry>> {
        if self.effect.is_some() || !(self.window.opens_daa..=self.window.closes_daa).contains(&daa) {
            return Ok(None);
        }
        Ok(self
            .snapshot
            .spendable
            .get(point)
            .filter(|u| u.block_daa_score <= daa && (!u.is_coinbase || daa - u.block_daa_score >= self.maturity))
            .cloned())
    }
    fn authorized_recovery(&self, payload: &[u8], payer: Hash64, daa: u64) -> io::Result<Fee> {
        if self.effect.is_some()
            || payer != self.snapshot.fee.account.owner
            || !(self.window.opens_daa..=self.window.closes_daa).contains(&daa)
            || self.operation_applied(acceptance::operation_id(payload))?
        {
            return Err(invalid());
        }
        self.snapshot.recovery.verify(payload, daa).map_err(|_| invalid())?;
        Ok(self.snapshot.fee)
    }
}
impl Authority for OwnerLedger<'_> {
    fn selected_parent(&self) -> Hash64 {
        self.window.parent
    }
    fn operation_applied(&self, id: Hash64) -> io::Result<bool> {
        Ok(self.snapshot.operations.contains(&id) || self.effect.as_ref().is_some_and(|e| e.operation == id))
    }
    fn txid_applied(&self, id: Hash64) -> io::Result<bool> {
        Ok(self.snapshot.txids.contains(&id) || self.effect.as_ref().is_some_and(|e| e.txid == id))
    }
}

#[cfg(test)]
mod tests;
