//! Recover a funded release from local selected history after restart or reorg.
use super::*;
use kaspa_consensus_core::{
    block::{TemplateBuildMode, TemplateTransactionSelector},
    coinbase::{MinerData, coinbase_payload_extra_data, palw_coinbase_marker},
    palw_tb1::{
        freeze::Tb1MiningPurpose,
        publication::{ExecCertificateReference, PanelCertificateReference},
    },
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{Transaction, TransactionId, TransactionOutpoint},
};

impl BootstrapReleaseDuty {
    pub fn certificate_reference(&mut self, native: &dyn ConsensusApi, funding: TransactionOutpoint) -> io::Result<Option<Vec<u8>>> {
        self.journal.observe_branch(native)?;
        let epoch = stable_import_epoch(native)?;
        let tip = native.get_sink();
        let Some(close) = self.selected_close(native)? else { return Ok(None) };
        let mut at = match self.batch_cursor {
            Some(at) if native.is_chain_ancestor_of(at, tip).map_err(Tb1CustodyError::NativeRead)? => at,
            _ => tip,
        };
        for _ in 0..64 {
            let header = native.get_header(at).map_err(Tb1CustodyError::NativeRead)?;
            if at == close || header.daa_score < self.round.release_from_daa {
                self.batch_cursor = None;
                return Ok(None);
            }
            let block = crate::tb1_exposure::read_accepted_block(native, at)?;
            if let Some(tx) = block.transactions.iter().find(|tx| {
                tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE
                    && tx.payload.starts_with(b"TB1REL01")
                    && tx.inputs.iter().any(|i| i.previous_outpoint == funding)
            }) && batch_was_paid(native, tip, at, tx.id())?
            {
                self.batch_cursor = Some(at);
                if native.get_sink() != tip || stable_import_epoch(native)? != epoch {
                    return Err(Tb1CustodyError::ViewChanged { tip }.into());
                }
                let reference = match self.round.purpose {
                    Tb1MiningPurpose::Exec => ExecCertificateReference { close, batch: at }.encode(),
                    Tb1MiningPurpose::Panel => PanelCertificateReference { close, batch: at }.encode(),
                    Tb1MiningPurpose::ModelAudit => return Err(invalid("unsupported bootstrap round")),
                };
                return Ok(Some(reference));
            }
            let parent = native.get_ghostdag_data(at).map_err(Tb1CustodyError::NativeRead)?.selected_parent;
            if parent == at {
                return Err(invalid("TB1 batch selected-parent walk stalled"));
            }
            at = parent;
        }
        self.batch_cursor = Some(at);
        Ok(None)
    }
}

pub fn batch_was_paid(native: &dyn ConsensusApi, tip: Hash64, block: Hash64, txid: TransactionId) -> io::Result<bool> {
    if block == tip {
        // The selected child does not exist yet. The funded batch's change
        // is visible only if this transaction has been accepted by virtual.
        return Ok(native.get_virtual_utxo_entry(TransactionOutpoint::new(txid, 0)).is_some());
    }
    let path = native.get_virtual_chain_from_block(block, Some(1)).map_err(Tb1CustodyError::NativeRead)?;
    let Some(child) = path.added.first().filter(|_| path.removed.is_empty()) else { return Ok(false) };
    let accepted = native.get_block_acceptance_data(*child).map_err(Tb1CustodyError::NativeRead)?;
    Ok(accepted
        .iter()
        .any(|row| row.block_hash == block && row.accepted_transactions.iter().any(|entry| entry.transaction_id == txid)))
}

struct PublicationSelector(Option<Transaction>);
impl TemplateTransactionSelector for PublicationSelector {
    fn select_transactions(&mut self) -> Vec<Transaction> {
        self.0.take().into_iter().collect()
    }
    fn reject_selection(&mut self, _: TransactionId) {}
    fn is_successful(&self) -> bool {
        true
    }
}

/// Run the miner's actual certificate admission on the signed fee transaction.
/// The empty miner prefix leaves the native builder responsible for the marker.
pub fn certificate_ready(native: &dyn ConsensusApi, tip: Hash64, tx: &Transaction) -> io::Result<bool> {
    use kaspa_consensus_core::palw_tb1::publication::{EXEC_CERTIFICATE_TAG, PANEL_CERTIFICATE_TAG};
    if !(tx.payload.starts_with(EXEC_CERTIFICATE_TAG) || tx.payload.starts_with(PANEL_CERTIFICATE_TAG)) {
        return Ok(false);
    }
    marked_publication_ready(native, tip, tx)
}

/// Ask the ordinary miner to validate the marker for these fee-funded common control transactions.
pub fn common_control_ready(native: &dyn ConsensusApi, tip: Hash64, tx: &Transaction) -> io::Result<bool> {
    use kaspa_consensus_core::palw_tb1::{
        publication::{EXEC_CERTIFICATE_TAG, PANEL_CERTIFICATE_TAG},
        vss_public::successor_ready::COMMON_JOINT_TAG,
    };
    if ![
        EXEC_CERTIFICATE_TAG,
        PANEL_CERTIFICATE_TAG,
        COMMON_JOINT_TAG,
        kaspa_consensus_core::palw_tb1::common_role::handover::generation::edge_contract::anchor::observed_joint::TAG,
    ]
    .iter()
    .any(|tag| tx.payload.starts_with(*tag))
    {
        return Ok(false);
    }
    marked_publication_ready(native, tip, tx)
}

pub fn panel_close_ready(native: &dyn ConsensusApi, tip: Hash64, tx: &Transaction) -> io::Result<bool> {
    if !tx.payload.starts_with(kaspa_consensus_core::palw_tb1::panel_policy::PANEL_CLOSE_TAG) {
        return Ok(false);
    }
    marked_publication_ready(native, tip, tx)
}

fn marked_publication_ready(native: &dyn ConsensusApi, tip: Hash64, tx: &Transaction) -> io::Result<bool> {
    let epoch = stable_import_epoch(native)?;
    if tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE {
        return Ok(false);
    }
    let change = tx.outputs.first().ok_or_else(|| invalid("missing TB1 certificate change"))?;
    let miner = MinerData::new(change.script_public_key.clone(), Vec::new());
    let template = native
        .build_block_template(miner, Box::new(PublicationSelector(Some(tx.clone()))), TemplateBuildMode::Standard)
        .map_err(io::Error::other)?;
    if template.selected_parent_hash != tip {
        return Ok(false);
    }
    let (template, _) = native.heartbeat_adapt_block_template(template).map_err(io::Error::other)?;
    let txs = &template.block.transactions;
    Ok(txs.iter().skip(1).any(|included| included.id() == tx.id())
        && txs[0].is_coinbase()
        && coinbase_payload_extra_data(&txs[0].payload).and_then(palw_coinbase_marker).is_some()
        && native.get_sink() == tip
        && stable_import_epoch(native)? == epoch)
}
