//! Review original execution headers, including parents with no native payments.
//! A header commitment alone does not establish that the execution row survived.
use crate::{
    consensus::reader_store_io_error,
    model::stores::{
        evm::{DbEvmHeaderStore, EvmHeaderStoreReader},
        headers::{DbHeadersStore, HeaderStoreReader},
    },
    pipeline::virtual_processor::processor::{VirtualStateProcessor, gc2_history_checked_v1::check_history_header_v1},
};
use kaspa_consensus_core::{
    Hash64,
    evm::{EVM_GENESIS_STATE_ROOT, EvmExecutionHeader},
};
use kaspa_database::prelude::CachePolicy::Empty;
use std::io;

fn execution(
    active: bool,
    expected: Hash64,
    read: impl FnOnce() -> io::Result<EvmExecutionHeader>,
) -> io::Result<Option<EvmExecutionHeader>> {
    let row = active.then(read).transpose()?;
    if row.as_ref().map_or_else(Hash64::default, EvmExecutionHeader::commitment_root) != expected {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "retained EVM execution differs from reviewed header"));
    }
    Ok(row)
}

fn consecutive(parent: Option<&EvmExecutionHeader>, child: Option<&EvmExecutionHeader>) -> io::Result<()> {
    let valid = match (parent, child) {
        (None, None) => true,
        (None, Some(c)) => c.evm_number == 1 && c.parent_state_root == EVM_GENESIS_STATE_ROOT,
        (Some(p), Some(c)) => p.evm_number.checked_add(1) == Some(c.evm_number) && p.state_root == c.parent_state_root,
        (Some(_), None) => false,
    };
    valid.then_some(()).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "reviewed EVM parent number or state differs"))
}

impl VirtualStateProcessor {
    /// Read without the live caches. Missing active history remains retryable.
    /// The caller owns the selected-point check and the publication fence.
    pub(crate) fn gc2_review_execution_v3(&self, block: Hash64, parent: Option<Hash64>) -> io::Result<()> {
        let headers = DbHeadersStore::new(self.db.clone(), Empty, Empty);
        let executions = DbEvmHeaderStore::new(self.db.clone(), Empty);
        let load = |id| {
            let header = headers.get_header(id).map_err(reader_store_io_error)?;
            check_history_header_v1(&header, id)?;
            // Each direct child is checked here once. Point reads also
            // cover the old anchor and a review with no payment edges.
            if id == block {
                crate::model::stores::gc2_bootstrap::recovery::verify_selected_utxo(
                    &self.db,
                    &self.native_redemption_params_v33,
                    &header,
                    reader_store_io_error,
                )?;
            }
            execution(id != self.genesis.hash && header.daa_score >= self.evm_activation_daa_score, header.evm_commitment_root, || {
                executions.get(id).map_err(reader_store_io_error)
            })
        };
        let child = load(block)?;
        if let Some(p) = parent {
            consecutive(load(p)?.as_ref(), child.as_ref())?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_distinguishes_pre_activation_from_missing_execution_and_rechecks_every_edge() {
        let first = EvmExecutionHeader { evm_number: 1, parent_state_root: EVM_GENESIS_STATE_ROOT, ..Default::default() };
        let second = EvmExecutionHeader { evm_number: 2, parent_state_root: first.state_root, ..Default::default() };
        let root = first.commitment_root();
        assert!(execution(false, Hash64::default(), || unreachable!()).unwrap().is_none());
        assert!(execution(false, root, || unreachable!()).is_err());
        let missing = execution(true, root, || Err(io::ErrorKind::WouldBlock.into()));
        assert_eq!(missing.err().unwrap().kind(), io::ErrorKind::WouldBlock);
        assert!(execution(true, root, || Ok(second.clone())).is_err());
        let retained = execution(true, root, || Ok(first.clone())).unwrap();
        consecutive(None, retained.as_ref()).unwrap();
        consecutive(retained.as_ref(), Some(&second)).unwrap();
        assert!(consecutive(None, Some(&second)).is_err());
        assert!(consecutive(retained.as_ref(), None).is_err());
        assert!(consecutive(retained.as_ref(), Some(&first)).is_err());
        let wrong = EvmExecutionHeader { parent_state_root: EVM_GENESIS_STATE_ROOT, ..second };
        assert!(consecutive(retained.as_ref(), Some(&wrong)).is_err());
        let exhausted = EvmExecutionHeader { evm_number: u64::MAX, ..first };
        assert!(consecutive(Some(&exhausted), Some(&EvmExecutionHeader::default())).is_err());
    }
}
