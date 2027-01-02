//! Freeze-original reads follow the same accepted SecurityParent owner as
//! funding and certificate recovery. No raw GHOSTDAG or template memo fallback.
use super::{Consensus, reader_store_io_error};
use crate::model::stores::headers::HeaderStoreReader;
use kaspa_consensus_core::{BlockHash, header::GC2_HEADER_VERSION, palw_tb1::publication::gc2::SelectedOriginalReceipt};
use std::io::{self, Error, ErrorKind};

impl Consensus {
    pub(super) fn gc2_original_receipt_at_v1(
        &self,
        close: BlockHash,
        original: BlockHash,
    ) -> io::Result<Option<SelectedOriginalReceipt>> {
        if self.config.params.isolated_gc2_profile().is_none() {
            return Ok(None);
        }
        self.virtual_processor.gc2_checked_history_read_v1(|| {
            let header = self.headers_store.get_header(close).map_err(reader_store_io_error)?;
            if header.hash != close || kaspa_consensus_core::hashing::header::hash(&header) != close {
                return Err(Error::new(ErrorKind::InvalidData, "GC2 freeze header identity differs"));
            }
            header
                .check_gc2_extension_shape()
                .map_err(|error| Error::new(ErrorKind::InvalidData, format!("GC2 freeze header shape: {error:?}")))?;
            if self.config.params.isolated_gc2_profile_at(header.daa_score).is_none() {
                if header.version == GC2_HEADER_VERSION {
                    return Err(Error::new(ErrorKind::InvalidData, "GC2 freeze header precedes the installed profile"));
                }
                return Ok(None);
            }
            let link = self.virtual_processor.gc2_accepted_link_checked_v1(close)?;
            let owner = self.virtual_processor.palw_historical_parent_checked_v1(&link)?;
            let receipt = owner.state().gc2_selected_original_receipt(original);
            self.virtual_processor.check_palw_historical_state_v1(&owner)?;
            receipt
        })
    }
}
