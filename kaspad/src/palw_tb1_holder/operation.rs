//! One bounded funding/sign/send discipline for the resident holder adapters.
//! Monetary authorization is checked against the native selected snapshot.
use super::successor_exchange::{
    funding::{
        action_journal,
        autonomy_policy::{self, Policy, SourceClass},
    },
    retain_once,
};
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    config::{Config, params::Params},
    tx::{Transaction, TransactionOutpoint, UtxoEntry},
};
use libcrux_ml_dsa::ml_dsa_87;
use std::{
    io,
    path::{Path, PathBuf},
    sync::Mutex,
};

pub(super) struct FundingJournal {
    root: PathBuf,
    plan: Hash64,
    policy: Mutex<Option<Policy>>,
}

fn bad(why: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why.to_string())
}

fn current(native: &dyn ConsensusApi, tip: Hash64, epoch: u64) -> io::Result<()> {
    let (status, stable) = native.pruning_import_status().map_err(io::Error::other)?;
    if native.is_consensus_in_transitional_ibd_state()
        || native.get_sink() != tip
        || !stable
        || status.epoch != epoch
        || status.active.is_some()
        || status.utxos_started
        || status.utxos_imported
    {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok(())
}

impl FundingJournal {
    pub(super) fn new(root: &Path, manifest: &[u8], sources: impl IntoIterator<Item = TransactionOutpoint>) -> io::Result<Self> {
        let mut sources: Vec<_> = sources.into_iter().collect();
        sources.sort_by_key(|point| (point.transaction_id, point.index));
        let plan = autonomy_policy::plan_id(&borsh::to_vec(&(b"ready-fees-v1".as_slice(), manifest, sources))?);
        Ok(Self { root: root.to_owned(), plan, policy: Mutex::new(None) })
    }

    pub(super) fn bind(&mut self, params: &Params, payer: &ml_dsa_87::MLDSA87VerificationKey) -> io::Result<()> {
        let policy = Policy::open(&self.root, params.genesis.hash, self.plan, payer)?;
        if params.palw_fast_final600.is_some() && policy.is_none() {
            return Err(bad("FastFinal600 requires a signed operation policy for every funded holder adapter"));
        }
        if let Some(policy) = &policy {
            policy.check_configured(params)?;
        }
        *self.policy.get_mut().map_err(|_| bad("operation policy lock is poisoned"))? = policy;
        Ok(())
    }

    /// Supplier inputs have a separate native restricted-use quote. All other
    /// inputs must be outside every live bond/service/custody principal lock.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn fund(
        &self,
        native: &dyn ConsensusApi,
        config: &Config,
        tip: Hash64,
        payer: &ml_dsa_87::MLDSA87KeyPair,
        point: TransactionOutpoint,
        entry: &UtxoEntry,
        packet: Vec<u8>,
        cap: u64,
        supplier_fee: Option<u64>,
    ) -> io::Result<Transaction> {
        let (status, _) = native.pruning_import_status().map_err(io::Error::other)?;
        let epoch = status.epoch;
        current(native, tip, epoch)?;
        if native.get_virtual_utxo_entry(point).as_ref() != Some(entry)
            || native.palw_bond_payout_payload_v2(kaspa_consensus_core::palw_state_v2::PalwBondKeyV2(point)).is_some()
            || entry.is_coinbase
                && !kaspa_consensus_core::dns_finality::coinbase_spend_settled(
                    entry.block_daa_score,
                    native.get_virtual_daa_score(),
                    config.params.coinbase_spend_maturity(),
                    None,
                )
        {
            return Err(bad("holder funding source is absent, bonded or immature"));
        }
        if supplier_fee.is_none() && native.palw_locked_bond_outpoints_checked_v3().map_err(io::Error::other)?.contains(&point) {
            return Err(bad("holder funding source is reserved native principal"));
        }
        let prepared = match supplier_fee {
            Some(fee) => kaspa_pq_validator_core::palw_carrier::prepare_supplier_response(
                config,
                &payer.verification_key,
                point,
                entry,
                packet,
                fee,
                cap,
            ),
            None => kaspa_pq_validator_core::palw_carrier::prepare_holder_carrier(
                config,
                &payer.verification_key,
                point,
                entry,
                packet,
                cap,
            ),
        }
        .map_err(bad)?;
        // One original input is one logical funded action. A changed packet
        // cannot turn a previously reserved input into another signing key.
        let action = Hash64::from_bytes(
            *blake2b_simd::blake2b(&borsh::to_vec(&(
                b"MISAKA/autonomous/ready-action/v1".as_slice(),
                config.params.genesis.hash,
                point,
            ))?)
            .as_array(),
        );
        let binding = borsh::to_vec(&(
            config.params.genesis.hash,
            config.params.consensus_params_id(),
            config.params.consensus_schedule_id(),
            point,
            entry,
            cap,
            supplier_fee,
            prepared.unsigned_transaction(),
        ))?;
        let mut policy = self.policy.lock().map_err(|_| bad("operation policy lock is poisoned"))?;
        if config.params.palw_fast_final600.is_some() && policy.is_none() {
            return Err(bad("FastFinal600 funding has no verified operation authority"));
        }
        if let Some(policy) = policy.as_mut() {
            policy.authorize_change_sources(&self.root, native, config, tip, epoch, &[(point, entry.clone())])?;
            let source = if supplier_fee.is_some() { SourceClass::NativeSupplierReservation } else { SourceClass::SpendableNative };
            policy.reserve(
                &self.root,
                config,
                autonomy_policy::reservation(
                    action,
                    &binding,
                    &[(point, entry.clone())],
                    source,
                    &prepared,
                    tip,
                    epoch,
                    native.get_virtual_daa_score(),
                )?,
            )?;
        }
        let lock = format!("ready-fee-{}-{}.intent", point.transaction_id, point.index);
        let wire = format!("ready-fee-{}-{}.borsh", point.transaction_id, point.index);
        let prior = super::successor_exchange::funding::bounded_packet(&self.root.join(&lock), 64)?.is_some();
        let tx = action_journal::sign_once(&self.root, action, &binding, &wire, prior, &prepared, payer, || {
            current(native, tip, epoch)?;
            if native.get_virtual_utxo_entry(point).as_ref() != Some(entry) {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            retain_once(&self.root, &lock, blake2b_simd::blake2b(&binding).as_bytes())?;
            current(native, tip, epoch)
        })?;
        current(native, tip, epoch)?;
        if let Some(policy) = policy.as_mut() {
            policy.note_signed_change(&self.root, action, &tx)?;
        }
        Ok(tx)
    }

    pub(super) fn reserve_send(&self, transactions: &[&Transaction], now_ms: u64) -> io::Result<action_journal::SendPermit> {
        action_journal::reserve_batch(&self.root, transactions, now_ms)
    }
}
