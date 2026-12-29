//! Authenticate retained input at consumption, before replay can debit a
//! native lock or materialize a withdrawal. Missing local history does not
//! disqualify the producer. A body alone never places a tx in the mergeset.
use super::EvmValidateError as Fault;
use crate::model::stores::{
    evm::{DbEvmPayloadStore, EvmPayloadStoreReader},
    headers::{DbHeadersStore, HeaderStoreReader},
};
use kaspa_consensus_core::{
    BlockHash,
    evm::{EvmExecutionHeader, EvmExecutionPayload, EvmStateSnapshot, evm_payload_matches_header},
    hashing,
    header::Header,
    palw_source_bootstrap_v1::PalwSourceBootstrapContextFaultV1,
};
use kaspa_database::prelude::StoreError;

fn unavailable() -> Fault {
    Fault::Context(PalwSourceBootstrapContextFaultV1::HistoryUnavailable)
}

pub struct Sources<'a> {
    headers: &'a DbHeadersStore,
    payloads: &'a DbEvmPayloadStore,
    activation: u64,
    predecessor: Option<BlockHash>,
}

fn check_source(hash: BlockHash, header: &Header, payload: &EvmExecutionPayload) -> Result<(), Fault> {
    if header.hash != hash || hashing::header::hash(header) != hash || !evm_payload_matches_header(header, payload) {
        return Err(unavailable());
    }
    Ok(())
}

fn check_parent(hash: BlockHash, header: &Header, activation: u64, execution: Option<&EvmExecutionHeader>) -> Result<(), Fault> {
    let active = header.daa_score >= activation && !header.direct_parents().is_empty();
    if header.hash != hash
        || hashing::header::hash(header) != hash
        || active != execution.is_some()
        || execution.is_some_and(|h| h.commitment_root() != header.evm_commitment_root)
    {
        return Err(unavailable());
    }
    Ok(())
}

fn check_balances(header: &EvmExecutionHeader, snapshot: &EvmStateSnapshot) -> Result<(), Fault> {
    let db = kaspa_evm::snapshot::seed_cachedb(snapshot).map_err(|_| unavailable())?;
    if kaspa_hashes::EvmH256::from_bytes(kaspa_evm::state::state_root(&db).0) != header.state_root {
        return Err(unavailable());
    }
    Ok(())
}

fn retained(store: &DbEvmPayloadStore, hash: BlockHash) -> Result<EvmExecutionPayload, Fault> {
    match store.get(hash) {
        Ok(p) => Ok(p),
        Err(StoreError::KeyNotFound(_)) => Ok(Default::default()),
        Err(e) => Err(Fault::Store(e)),
    }
}

impl<'a> Sources<'a> {
    pub fn new(headers: &'a DbHeadersStore, payloads: &'a DbEvmPayloadStore, activation: u64) -> Self {
        Self { headers, payloads, activation, predecessor: None }
    }

    pub(super) fn with_predecessor(mut self, block: Option<BlockHash>) -> Self {
        self.predecessor = block;
        self
    }

    pub fn own(&self, hash: BlockHash, header: &Header) -> Result<EvmExecutionPayload, Fault> {
        let payload = retained(self.payloads, hash)?;
        check_source(hash, header, &payload)?;
        Ok(payload)
    }
}

pub trait ReplaySource: sealed::Sealed {
    fn candidate(&self, block: BlockHash) -> Result<EvmExecutionPayload, Fault>;
    fn parent(&self, block: BlockHash, header: Option<&EvmExecutionHeader>, stored: &EvmStateSnapshot) -> Result<(), Fault>;
}
mod sealed {
    pub trait Sealed {}
}

impl sealed::Sealed for Sources<'_> {}
impl ReplaySource for Sources<'_> {
    fn candidate(&self, block: BlockHash) -> Result<EvmExecutionPayload, Fault> {
        let header = self.headers.get_header(block).map_err(Fault::Store)?;
        self.own(block, &header)
    }

    fn parent(&self, block: BlockHash, header: Option<&EvmExecutionHeader>, stored: &EvmStateSnapshot) -> Result<(), Fault> {
        let original = self.headers.get_header(block).map_err(Fault::Store)?;
        check_parent(block, &original, self.activation, header)?;
        // A pipeline predecessor was just executed against a checked seed.
        // Every fresh 206 or reconstructed seed must independently
        // reproduce its parent's balance before any native debit.
        if let Some(previous) = self.predecessor {
            if previous != block || header.is_none() {
                return Err(unavailable());
            }
        } else if let Some(h) = header {
            check_balances(h, stored)?;
        } else if !stored.is_empty() {
            return Err(unavailable());
        }
        Ok(())
    }
}

// Low-level executor fixtures predate the native header store. Keep those
// fixtures independent without exposing a raw-store execution route.
#[cfg(test)]
mod fixture {
    use super::*;
    impl sealed::Sealed for DbEvmPayloadStore {}
    impl ReplaySource for DbEvmPayloadStore {
        fn candidate(&self, block: BlockHash) -> Result<EvmExecutionPayload, Fault> {
            retained(self, block)
        }
        fn parent(&self, _: BlockHash, _: Option<&EvmExecutionHeader>, _: &EvmStateSnapshot) -> Result<(), Fault> {
            Ok(())
        }
    }
    impl sealed::Sealed for std::sync::Arc<DbEvmPayloadStore> {}
    impl ReplaySource for std::sync::Arc<DbEvmPayloadStore> {
        fn candidate(&self, block: BlockHash) -> Result<EvmExecutionPayload, Fault> {
            self.as_ref().candidate(block)
        }
        fn parent(&self, _: BlockHash, _: Option<&EvmExecutionHeader>, _: &EvmStateSnapshot) -> Result<(), Fault> {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::processes::evm::{AcceptedTxCandidate, EvmBlockInput, apply_evm_bridge_effects, validate_evm_deposit_claims};
    use kaspa_consensus_core::{
        constants::EVM_HEADER_VERSION,
        evm::{DepositClaim, EVM_NATIVE_SCALE, EvmAddress, EvmSystemOp, EvmU256, MAX_EVM_ACCEPTED_GAS_PER_CHAIN_BLOCK},
        muhash::MuHashExtensions,
        pow_layer0::POW_ALGO_ID_KHEAVYHASH,
        tx::{TransactionOutpoint, UtxoEntry},
        utxo::{
            utxo_diff::UtxoDiff,
            utxo_view::{UtxoView, UtxoViewComposition},
        },
    };

    fn header() -> Header {
        Header::new_finalized(
            EVM_HEADER_VERSION,
            vec![vec![BlockHash::from_u64_word(9)]].try_into().unwrap(),
            Default::default(),
            Default::default(),
            Default::default(),
            7000,
            0,
            0,
            POW_ALGO_ID_KHEAVYHASH,
            10,
            5000u64.into(),
            0,
            Default::default(),
        )
    }

    #[test]
    fn committed_delayed_source_cannot_be_missing_empty_or_attached_to_another_parent() {
        let empty = EvmExecutionPayload::default();
        let incoming = EvmExecutionPayload { transactions: vec![vec![4, 5]], ..Default::default() };
        let execution = EvmExecutionHeader::default();
        let sealed = header().with_evm_payload_hash(incoming.payload_hash()).with_evm_commitment(execution.commitment_root());
        check_source(sealed.hash, &sealed, &incoming).unwrap();
        assert!(check_source(sealed.hash, &sealed, &empty).is_err());
        let mut wrong = sealed.clone();
        wrong.timestamp += 1;
        assert!(check_source(sealed.hash, &wrong, &incoming).is_err());
        assert!(check_parent(sealed.hash, &sealed, 10, None).is_err());
        check_parent(sealed.hash, &sealed, 10, Some(&execution)).unwrap();
        let mut another = execution;
        another.evm_number += 1;
        assert!(check_parent(sealed.hash, &sealed, 10, Some(&another)).is_err());
        let quiet = header().with_evm_payload_hash(empty.payload_hash());
        check_source(quiet.hash, &quiet, &empty).unwrap();
        check_parent(quiet.hash, &quiet, 11, None).unwrap();
    }

    struct Empty;
    impl UtxoView for Empty {
        fn get(&self, _: &TransactionOutpoint) -> Option<UtxoEntry> {
            None
        }
    }

    #[test]
    fn delayed_mergeset_lock_only_credits_at_acceptance_and_replays_from_the_same_parent() {
        let point = TransactionOutpoint::new(BlockHash::from_u64_word(8), 0);
        let refund = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(&[5; 64]);
        let addr = [0xcd; 20];
        let script = kaspa_txscript::script_class::evm_deposit_lock_script(addr, 12, 0, refund.script());
        let lock = UtxoEntry::new(500, script, 9, false);
        let claim =
            DepositClaim { deposit_outpoint: point, evm_address: EvmAddress::from_bytes(addr), amount_sompi: 500, claim_tip_sompi: 0 };
        let own = EvmExecutionPayload { system_ops: vec![EvmSystemOp::DepositClaim(claim)], ..Default::default() };
        let parent = EvmStateSnapshot::default();
        assert!(validate_evm_deposit_claims(&own, &Empty, 10).is_err());
        let mut merged = UtxoDiff::default();
        merged.add_utxo(point, lock.clone()).unwrap();
        let locks = validate_evm_deposit_claims(&own, &Empty.compose(&merged), 10).unwrap();
        assert!(validate_evm_deposit_claims(&own, &Empty.compose(&merged), 12).is_err());

        // As in the executor's defensive replay fixture, the delayed user
        // candidate is skipped and cannot grant another deposit.
        let delayed = [AcceptedTxCandidate { raw: vec![0xde, 0xad], payload_coinbase: EvmAddress::from_bytes([6; 20]) }];
        let h = header();
        let input = EvmBlockInput {
            market: Default::default(),
            user_gas_cap: MAX_EVM_ACCEPTED_GAS_PER_CHAIN_BLOCK,
            parent: None,
            header_timestamp_ms: h.timestamp,
            selected_parent_hash: h.direct_parents()[0].as_bytes(),
            blue_work_be: h.blue_work.to_be_bytes().to_vec(),
            daa_score: 10,
            payload: &own,
            accepted_txs: &delayed,
            gas_pool_v2_activation_daa_score: u64::MAX,
            f002_withdraw_cap_activation_daa_score: u64::MAX,
            bridge_ledger_activation_daa_score: u64::MAX,
            f003_mldsa_verify_activation_daa_score: u64::MAX,
            typed_receipt_root_activation_daa_score: u64::MAX,
        };
        let (execution, credited) = kaspa_evm::snapshot::execute_block_from_snapshot(&parent, &input).unwrap();
        assert_eq!(execution.header.skipped_tx_count, 1);
        check_balances(&execution.header, &credited).unwrap();
        assert!(check_balances(&execution.header, &parent).is_err());
        let account = credited.accounts.iter().find(|a| a.address == EvmAddress::from_bytes(addr)).unwrap();
        assert_eq!(account.balance, EvmU256::from_u128(500 * EVM_NATIVE_SCALE as u128));

        let mut image = kaspa_muhash::MuHash::new();
        image.add_utxo(&point, &lock);
        let mut selected = merged.clone();
        apply_evm_bridge_effects(&mut selected, &mut image, 10, &locks, &execution.withdrawals).unwrap();
        assert_eq!(image.finalize(), kaspa_muhash::MuHash::new().finalize());
        assert!(validate_evm_deposit_claims(&own, &Empty.compose(&selected), 10).is_err());
        // Move to a sibling where only the native lock is accepted and
        // switch back. No tx index or receipt from the orphan is queried.
        let sibling = selected.with_diff(&selected.as_reversed()).unwrap().with_diff(&merged).unwrap();
        assert_eq!(Empty.compose(&sibling).get(&point), Some(lock));
        assert!(parent.accounts.is_empty());
        let (again, balances) = kaspa_evm::snapshot::execute_block_from_snapshot(&parent, &input).unwrap();
        assert_eq!(again.header.commitment_root(), execution.header.commitment_root());
        assert_eq!(balances, credited);
    }
}
