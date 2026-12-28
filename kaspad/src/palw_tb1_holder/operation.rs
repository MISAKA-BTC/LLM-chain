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
    genesis: Option<Hash64>,
    policy: Mutex<Option<Policy>>,
    sources: Vec<TransactionOutpoint>,
    live_inputs: Option<super::fee_scope::Lease>,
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

pub(super) fn selected_coin(native: &dyn ConsensusApi, point: TransactionOutpoint) -> io::Result<Option<UtxoEntry>> {
    // Only agreement on absence may advance to a successor fee pair.
    let entry = native.get_checked_virtual_utxo_entry_v1(point)?;
    if native.get_checked_selected_utxo_entry_v1(point)? != entry {
        return Err(io::ErrorKind::WouldBlock.into());
    }
    Ok(entry)
}

fn action_id(genesis: Hash64, point: TransactionOutpoint) -> io::Result<Hash64> {
    let bytes = borsh::to_vec(&(b"MISAKA/autonomous/ready-action/v1".as_slice(), genesis, point))?;
    Ok(Hash64::from_bytes(*blake2b_simd::blake2b(&bytes).as_array()))
}

impl FundingJournal {
    pub(super) fn new(root: &Path, manifest: &[u8], sources: impl IntoIterator<Item = TransactionOutpoint>) -> io::Result<Self> {
        let mut sources: Vec<_> = sources.into_iter().collect();
        sources.sort_by_key(|point| (point.transaction_id, point.index));
        let plan = autonomy_policy::plan_id(&borsh::to_vec(&(b"ready-fees-v1".as_slice(), manifest, &sources))?);
        Ok(Self { root: root.to_owned(), plan, genesis: None, policy: Mutex::new(None), sources, live_inputs: None })
    }

    pub(super) fn preflight(&self, params: &Params) -> io::Result<()> {
        autonomy_policy::preflight(&self.root, params, self.plan)
    }

    pub(super) fn bind(&mut self, params: &Params, payer: &ml_dsa_87::MLDSA87VerificationKey) -> io::Result<()> {
        let policy = Policy::mount(&self.root, params.genesis.hash, self.plan, payer)?;
        autonomy_policy::check_inventory(&self.root, policy.as_ref(), None)?;
        if params.palw_fast_final600.is_some() && policy.is_none() {
            return Err(bad("FastFinal600 requires a signed operation policy for every funded holder adapter"));
        }
        if let Some(policy) = &policy {
            policy.check_configured(params)?;
        }
        let live = super::fee_scope::Lease::ordinary(params.genesis.hash, self.sources.iter().copied())?;
        *self.policy.get_mut().map_err(|_| bad("operation policy lock is poisoned"))? = policy;
        self.genesis = Some(params.genesis.hash);
        self.live_inputs = Some(live);
        Ok(())
    }

    /// Both supplier funding and ordinary retries may use derived inputs.
    /// Register the complete pair before signing either member.
    pub(super) fn include_pair(&mut self, genesis: Hash64, pair: [TransactionOutpoint; 2]) -> io::Result<()> {
        if pair[0] == pair[1] {
            return Err(bad("holder pair repeats a payment source"));
        }
        let lease = self.live_inputs.as_mut().ok_or_else(|| bad("holder fee plan is not bound"))?;
        lease.extend_for(genesis, pair)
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
        if self.live_inputs.as_ref().is_none_or(|scope| !scope.contains(config.params.genesis.hash, point)) {
            return Err(bad("holder input is outside its live fee plan"));
        }
        let (status, _) = native.pruning_import_status().map_err(io::Error::other)?;
        let epoch = status.epoch;
        let generation = native.palw_producer_read_generation_v1();
        let check = || -> io::Result<()> {
            current(native, tip, epoch)?;
            if selected_coin(native, point)?.as_ref() != Some(entry) {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            if native.palw_bond_payout_payload_v2(kaspa_consensus_core::palw_state_v2::PalwBondKeyV2(point)).is_some()
                || entry.is_coinbase
                    && !kaspa_consensus_core::dns_finality::coinbase_spend_settled(
                        entry.block_daa_score,
                        native.get_virtual_daa_score(),
                        config.params.coinbase_spend_maturity(),
                        None,
                    )
            {
                return Err(bad("holder funding source is bonded or immature"));
            }
            if supplier_fee.is_none() && native.palw_locked_bond_outpoints_checked_v3().map_err(io::Error::other)?.contains(&point) {
                return Err(bad("holder funding source is reserved native principal"));
            }
            if generation != native.palw_producer_read_generation_v1() {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            current(native, tip, epoch)
        };
        check()?;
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
        let action = action_id(config.params.genesis.hash, point)?;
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
            policy.reload_if_pending(&self.root)?;
            policy.authorize_change_sources(&self.root, native, config, tip, epoch, &[(point, entry.clone())])?;
            let source = if supplier_fee.is_some() { SourceClass::NativeSupplierReservation } else { SourceClass::SpendableNative };
            check()?;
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
        let tx = action_journal::sign_checked(&self.root, action, &binding, &wire, prior, &prepared, payer, || {
            if let Some(policy) = policy.as_ref() {
                policy.verify_held(action)?;
            }
            check()
        }, || {
            retain_once(&self.root, &lock, blake2b_simd::blake2b(&binding).as_bytes())?;
            check()
        })?;
        if let Some(policy) = policy.as_mut() {
            policy.check_shared_send(&tx)?;
            policy.note_signed_change(&self.root, action, &tx)?;
        }
        check()?;
        Ok(tx)
    }

    pub(super) fn reserve_send(
        &self,
        transactions: &[&Transaction],
        now_ms: u64,
        tip: Hash64,
    ) -> io::Result<action_journal::SendPermit> {
        let genesis = self.genesis.ok_or_else(|| bad("holder fee plan is not bound"))?;
        let policy = self.policy.lock().map_err(|_| bad("operation policy lock is poisoned"))?;
        let verify = || -> io::Result<()> {
            for tx in transactions {
                let [input] = tx.inputs.as_slice() else { return Err(bad("expected one original fee input")) };
                let point = input.previous_outpoint;
                if self.live_inputs.as_ref().is_none_or(|scope| !scope.contains(genesis, point)) {
                    return Err(bad("holder dispatch outside its live fee plan"));
                }
                // The original input lock remains mandatory for pre-policy adapters as well.
                let lock = format!("ready-fee-{}-{}.intent", point.transaction_id, point.index);
                let binding = super::successor_exchange::funding::bounded_packet(&self.root.join(lock), 64)?
                    .and_then(|bytes| bytes.try_into().ok())
                    .ok_or_else(|| bad("SigningStateUncertain: missing ready-fee lock"))?;
                action_journal::require_original(&self.root, action_id(genesis, point)?, Hash64::from_bytes(binding), tx)?;
                if let Some(policy) = policy.as_ref() {
                    policy.check_shared_send(tx)?;
                }
            }
            Ok(())
        };
        verify()?;
        let permit = action_journal::reserve_group_at(&self.root, transactions, now_ms, 2, tip, "holder")?;
        if permit == action_journal::SendPermit::Ready {
            verify()?;
        }
        Ok(permit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_tb1_holder::fee_scope::Lease;

    #[test]
    fn ready_manifest_and_retry_pair_cannot_alias_a_key_input() {
        let mut params = kaspa_consensus_core::config::params::palw_t12_shipped_params();
        params.palw_fast_final600 = None;
        let g = params.genesis.hash;
        let payer = ml_dsa_87::generate_key_pair([23; 32]);
        let root = tempfile::tempdir().unwrap();
        let point = |i| TransactionOutpoint::new(Hash64::from_u64_word(73002), i);
        let [a, b, c] = [0, 1, 2].map(point);
        let mut worker = FundingJournal::new(root.path(), b"ready", [a]).unwrap();
        let owner = Lease::open(g, [a], [a]).unwrap();
        assert!(worker.bind(&params, &payer.verification_key).is_err());
        drop(owner);
        worker.bind(&params, &payer.verification_key).unwrap();
        assert!(Lease::open(g, [a], [a]).is_err());
        let owner = Lease::open(g, [c], [c]).unwrap();
        assert!(worker.include_pair(g, [b, c]).is_err());
        assert!(Lease::open(g, [b], [b]).is_ok());
        drop(owner);
        worker.include_pair(g, [b, c]).unwrap();
        assert!(Lease::open(g, [c], [c]).is_err());
        drop(worker);
        assert!(Lease::open(g, [a, b, c], [a, b, c]).is_ok());
    }
}
