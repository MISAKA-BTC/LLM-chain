//! Local, sticky protection of previously published settlement coordinates.
//! Consensus keeps resolving and replaying branches. No reorg erases this
//! record and no RPC can clear it or turn it into consensus authority.
use super::*;
use crate::consensus::reader_store_io_error;
use kaspa_database::registry::DatabaseStorePrefixes;
use std::io;

fn key() -> [u8; 1] {
    [u8::from(DatabaseStorePrefixes::Gc2MarketSafetyStopV1)]
}

fn protection_at<T>(current: u64, previous: Option<u64>, active: impl Fn(u64) -> Option<T>) -> Option<T> {
    active(current).or_else(|| previous.and_then(active))
}

impl VirtualStateProcessor {
    pub(crate) fn market_safety_stopped_v1(&self) -> io::Result<bool> {
        // A damaged record is still a stop and may never be overwritten.
        self.db.get_pinned(key()).map(|row| row.is_some()).map_err(io::Error::other)
    }

    /// Every published settled prefix could already have been consumed by
    /// an independent external service. Preserve the first conflicting pair
    /// atomically with the replacement publication.
    pub(super) fn market_stop_record_v1(
        &self,
        profile: Gc2Profile,
        previous: Option<BlockHash>,
        previous_daa: u64,
        confirmed: BlockHash,
        state: &kaspa_consensus_core::palw_state_v2::PalwChainStateV2,
    ) -> io::Result<Option<Vec<u8>>> {
        let Some(point) = state.last_point() else { return Ok(None) };
        // A reorg below the activation boundary must still fence a conflicting
        // settlement published under the previous active contract.
        let params = &self.native_redemption_params_v33;
        let Some(tx) = protection_at(point.daa_score, previous.map(|_| previous_daa), |daa| params.palw_tx_profile_at(daa)) else {
            return Ok(None);
        };
        if self.market_safety_stopped_v1()? {
            return Ok(None);
        }
        let fault = state.gc2_consensus_fault_receipt(profile.id())?.is_some();
        let conflict = match previous {
            Some(old) if old != confirmed => !self.gc2_is_chain_ancestor_checked_v1(old, confirmed)?,
            _ => false,
        };
        if !fault && !conflict {
            return Ok(None);
        }
        borsh::to_vec(&(1u16, tx.id(), profile.id(), previous, confirmed, point.block, fault)).map(Some)
    }

    pub(crate) fn check_market_settlement_v1(&self, confirmed: BlockHash) -> io::Result<()> {
        if self.market_safety_stopped_v1()? {
            return Err(io::ErrorKind::InvalidData.into());
        }
        self.check_market_commitments_v2(confirmed)
    }

    /// The deterministic branch check does not read the local sticky
    /// publication stop. The latter continues to fence relay and signing.
    pub(crate) fn check_market_commitments_v2(&self, confirmed: BlockHash) -> io::Result<()> {
        let header = self.headers_store.get_header(confirmed).map_err(reader_store_io_error)?;
        let utxo = self.utxo_multisets_store.get(confirmed).map_err(reader_store_io_error)?.finalize();
        let evm = self.gc2_executed_evm_root_v1(confirmed).map_err(|why| io::Error::other(why.to_string()))?;
        if header.hash != confirmed
            || kaspa_consensus_core::hashing::header::hash(&header) != confirmed
            || header.utxo_commitment != utxo
            || evm.unwrap_or_default() != header.evm_commitment_root
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(())
    }
}

pub(super) fn stage(batch: &mut WriteBatch, record: Option<Vec<u8>>) {
    if let Some(bytes) = record {
        batch.put(key(), bytes);
    }
}

thread_local! {
    static ISSUING_RECEIPT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

struct ReceiptGuard;
impl Drop for ReceiptGuard {
    fn drop(&mut self) {
        ISSUING_RECEIPT.set(false);
    }
}

impl VirtualStateProcessor {
    // Check before entering any outer availability guard too. A receipt
    // callback already holds the publication and source-inventory locks.
    pub(crate) fn issuing_market_receipt_v1(&self) -> bool {
        ISSUING_RECEIPT.get()
    }

    /// Authenticate the complete publication before taking the short final
    /// guard. No guard is held during credit reconstruction or history reads.
    /// The archive only grows, so equality with its pre-validation extent
    /// excludes new certificate observations while the virtual writer waits.
    pub(crate) fn checked_lock_publication_v1(
        &self,
        expected: Option<(u64, BlockHash, BlockHash)>,
        action: &mut dyn FnMut() -> io::Result<()>,
    ) -> io::Result<(u64, BlockHash, BlockHash)> {
        self.checked_market_observation_v1(expected, Some(action))
    }

    pub(crate) fn checked_order_publication_v1(&self) -> io::Result<(u64, BlockHash, BlockHash)> {
        self.checked_market_observation_v1(None, None)
    }

    fn checked_market_observation_v1(
        &self,
        expected: Option<(u64, BlockHash, BlockHash)>,
        action: Option<&mut dyn FnMut() -> io::Result<()>>,
    ) -> io::Result<(u64, BlockHash, BlockHash)> {
        use crate::model::stores::virtual_state::VirtualStateStoreReader;
        use io::ErrorKind;
        if ISSUING_RECEIPT.get() {
            return Err(ErrorKind::WouldBlock.into());
        }
        let params = &self.native_redemption_params_v33;
        let (generation, state, sidecar) = self.lkg_virtual_state.load_gc2_versioned();
        let policy = params.palw_tx_profile_at(state.daa_score).ok_or(ErrorKind::Unsupported)?;
        let (network, genesis) = match (action.is_some(), policy.external_lock, policy.external_payout) {
            (false, _, _) if params.palw_market_book_at(state.daa_score).is_some() => (
                kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
                    params.net.to_string().as_bytes(), Some(params.genesis.hash),
                ),
                params.genesis.hash,
            ),
            (true, Some(v1), None) if v1.profile_id() == policy.id() && params.market_lock_policy_at(state.daa_score) == Some(v1) => {
                (v1.network, v1.genesis)
            }
            (true, None, Some(v2)) if v2.profile_id() == policy.id() && params.market_external_payout_policy(state.daa_score) == Some(v2) => {
                (v2.network, v2.genesis)
            }
            _ => return Err(ErrorKind::Unsupported.into()),
        };
        let profile = params.isolated_gc2_profile_at(state.daa_score).ok_or(ErrorKind::Unsupported)?;
        let approved_mainnet = params.uses_genesis_contract() && profile.public_activation().is_some_and(|p| p.is_mainnet());
        if !(params.is_paid_devnet() || approved_mainnet) || profile.manifest().version != 2 {
            return Err(ErrorKind::Unsupported.into());
        }
        if self.market_safety_stopped_v1()?
            || !policy.valid()
            || network != profile.manifest().network
            || genesis != params.genesis.hash
            || genesis != profile.manifest().genesis
        {
            return Err(ErrorKind::InvalidData.into());
        }
        let row = sidecar.ok_or(ErrorKind::WouldBlock)?;
        let confirmed = row.confirmed_head().ok_or(ErrorKind::WouldBlock)?;
        let published = (generation, row.ledger_tip, confirmed);
        if expected.is_some_and(|observed| observed != published) {
            return Err(ErrorKind::WouldBlock.into());
        }
        let view = self.palw_historical_view_checked_v1()?;
        let before = self.gc2_certificate_archive.lock().metadata_count(profile).map_err(reader_store_io_error)?;
        let (tip, protected, _) = self.gc2_checked_market_publication_v1(profile)?;
        if (tip, protected) != (row.ledger_tip, confirmed) {
            return Err(ErrorKind::WouldBlock.into());
        }
        let native = self.palw_historical_state_checked_v1(tip)?;
        let point = native.state().last_point().ok_or(ErrorKind::WouldBlock)?;
        if point.block != tip
            || point.daa_score < policy.activation_daa
            || params.palw_tx_profile_at(point.daa_score) != Some(policy)
            || params.isolated_gc2_profile_at(point.daa_score) != Some(profile)
            || (action.is_some() && policy.external_payout.is_some_and(|p| params.market_external_payout_policy(point.daa_score) != Some(p)))
            || (action.is_none() && params.palw_market_book_at(point.daa_score) != params.palw_market_book_at(state.daa_score))
        {
            return Err(ErrorKind::WouldBlock.into());
        }
        native.state().check_gc2_configured_state(params)?;
        if native.state().gc2_consensus_fault_receipt(profile.id())?.is_some() || native.committed_root() != row.parent_palw_commitment
        {
            return Err(ErrorKind::InvalidData.into());
        }
        self.check_market_settlement_v1(tip)?;
        let header = self.headers_store.get_header(tip).map_err(reader_store_io_error)?;
        if header.utxo_commitment != row.parent_utxo_commitment || header.evm_commitment_root != row.parent_evm_commitment {
            return Err(ErrorKind::InvalidData.into());
        }
        self.check_market_settlement_v1(confirmed)?;
        self.check_palw_historical_state_v1(&native)?;
        drop(native);

        // GC2 resolution may own the archive while upgrading its virtual
        // guard. Never wait for that lock while holding virtual_stores.read().
        let stores = self.virtual_stores.read();
        let archive = self.gc2_certificate_archive.try_lock().ok_or(ErrorKind::WouldBlock)?;
        let (current, latest, current_row) = self.lkg_virtual_state.load_gc2_versioned();
        if current != generation
            || current_row != Some(row)
            || !std::sync::Arc::ptr_eq(&latest, &stores.state.get().map_err(reader_store_io_error)?)
            || archive.metadata_count(profile).map_err(reader_store_io_error)? != before
        {
            return Err(ErrorKind::WouldBlock.into());
        }
        self.check_palw_historical_view_v1(&view)?;
        if self.market_safety_stopped_v1()?
            || DbGc2LedgerStore::new(self.db.clone()).virtual_record().map_err(reader_store_io_error)? != Some(row)
        {
            return Err(ErrorKind::InvalidData.into());
        }
        let Some(action) = action else { return Ok(published) };
        // One invocation only. An ambiguous I/O result must be reconciled by
        // the receiver journal, never retried inside the consensus guard.
        ISSUING_RECEIPT.set(true);
        let _receipt = ReceiptGuard;
        action()?;
        Ok(published)
    }
}

#[cfg(test)]
mod tests {
    use super::protection_at;

    #[test]
    fn protected_head_conflict_survives_a_reorg_below_activation() {
        let active = |daa| (daa >= 20).then_some(daa);
        assert_eq!(protection_at(19, None, active), None);
        assert_eq!(protection_at(19, Some(18), active), None);
        assert_eq!(protection_at(20, Some(19), active), Some(20));
        assert_eq!(protection_at(19, Some(20), active), Some(20));
        assert_eq!(protection_at(21, Some(20), active), Some(21));
    }
}
