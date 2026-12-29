//! Reopen a group of original inputs from one pinned UTXO delta.
//! Link, parent and delta belong to the same accepting block. No output
//! is returned to the caller before its entire group has reconciled.
use super::{Gc2AcceptedLink, VirtualStateProcessor, check_history_header_v1, invalid, reader_store_io_error};
use crate::model::stores::{headers::HeaderStoreReader, utxo_multisets::UtxoMultisetsStoreReader};
use kaspa_consensus_core::tx::{TransactionOutpoint, UtxoEntry};
use kaspa_database::prelude::StoreError;
use std::io;

impl VirtualStateProcessor {
    pub(in super::super) fn reopen_debits_v3<T, R>(
        &self,
        link: Gc2AcceptedLink,
        daa: u64,
        maximum: Option<u64>,
        mut group: T,
        mut observe: impl FnMut(&mut T, bool, TransactionOutpoint, UtxoEntry) -> Result<(), StoreError>,
        finish: impl FnOnce(T) -> io::Result<R>,
    ) -> io::Result<R> {
        let parent = self.headers_store.get_header(link.parent()).map_err(reader_store_io_error)?;
        check_history_header_v1(&parent, link.parent())?;
        let accepting = self.headers_store.get_header(link.block()).map_err(reader_store_io_error)?;
        check_history_header_v1(&accepting, link.block())?;
        if daa != accepting.daa_score || daa < parent.daa_score || link.record().utxo_commitment != accepting.utxo_commitment {
            return Err(invalid("debit replay clock or accepted commitment differs"));
        }
        let mut sum = self.utxo_multisets_store.get(link.parent()).map_err(reader_store_io_error)?;
        if sum.finalize() != parent.utxo_commitment || sum.scheme() != self.utxo_commitment_scheme_at(parent.daa_score) {
            return Err(invalid("debit replay parent UTXO commitment differs"));
        }
        // The ordinary accepting fold performs a full rehash when the
        // mapping changes. In that case check the materialized new owner,
        // never add a new-mapping delta to an old-mapping accumulator.
        let expected = self.utxo_commitment_scheme_at(daa);
        let same = sum.scheme() == expected;
        if !same {
            sum = self.utxo_multisets_store.get(link.block()).map_err(reader_store_io_error)?;
            if sum.scheme() != expected {
                return Err(invalid("debit replay lost the remapped UTXO owner"));
            }
        }
        self.utxo_diffs_store
            .with_debit_archive_v3(link.block(), maximum, |view| {
                view.replay_debits_v3(sum, same, accepting.utxo_commitment, |removed, point, entry| {
                    observe(&mut group, removed, point, entry)
                })
                .map_err(reader_store_io_error)?;
                finish(group)
            })
            .map_err(reader_store_io_error)?
    }
}
