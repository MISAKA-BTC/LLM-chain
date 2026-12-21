//! Cold archival preflight, never a scan inside template or block acceptance.
use super::{Consensus, reader_store_io_error};
use crate::model::stores::{
    headers::HeaderStoreReader, utxo_multisets::UtxoMultisetsStoreReader, virtual_state::VirtualStateStoreReader,
};
use kaspa_consensus_core::{
    api::ConsensusApi,
    config::{
        genesis::PALW_T12_GENESIS,
        params::pq_fence::precut::{NativeScopeV1, PrecutPointV1, UTXOS_UNAVAILABLE},
    },
    network::{NetworkId, NetworkType},
    palw_gc2::capacity_v1::CapacityAnchorV1,
    palw_mode_v2::PalwConsensusMode,
};
use std::{
    io::{self, Error},
    sync::atomic::Ordering,
};

impl Consensus {
    /// Read a stopped pre-cut archive. A measurement is suitable for sizing
    /// a subsequent retained scan, never for manufacturing an empty migration.
    pub fn t12_pq_native_scope_at_tip_v1(&self, anchor: CapacityAnchorV1, retain_limit: Option<usize>) -> io::Result<NativeScopeV1> {
        let params = &self.config.params;
        let offline = || self.config.is_archival && !self.processors_started.load(Ordering::Acquire);
        if !offline()
            || params.net != NetworkId::with_suffix(NetworkType::Testnet, 12)
            || params.genesis.hash != PALW_T12_GENESIS.hash
            || params.is_paid_devnet()
            || params.t12_pq_rules.is_some()
            || params.evm_pq_launch.is_some()
        {
            return Err(Error::other("native pre-cut scan requires an offline T12 archive under prior rules"));
        }
        let PalwConsensusMode::ConsensusV2(bundle) = &params.palw_consensus_mode else {
            return Err(Error::other("T12 native state unavailable"));
        };
        let generation = self.lkg_virtual_state.load_versioned().0;
        let scope = self.virtual_processor.gc2_checked_history_read_v1(|| {
            let header = self.headers_store.get_header(anchor.block).map_err(reader_store_io_error)?;
            header.check_gc2_extension_shape().map_err(|e| Error::other(format!("invalid T12 native header: {e:?}")))?;
            if header.hash != anchor.block
                || kaspa_consensus_core::hashing::header::hash(&header) != anchor.block
                || header.daa_score != anchor.daa_score
                || header.blue_score != anchor.blue_score
                || self.get_checked_sink_v1().map_err(|e| Error::other(e.to_string()))? != anchor.block
            {
                return Err(Error::other("T12 native header or selected tip differs from pin"));
            }
            let scheme = params.utxo_commitment_scheme_at(anchor.daa_score);
            let mut executed = self.utxo_multisets_store.get(anchor.block).map_err(reader_store_io_error)?;
            if executed.scheme() != scheme || executed.finalize() != header.utxo_commitment {
                return Err(Error::other("T12 native executed multiset differs from header"));
            }
            let point = PrecutPointV1 { block: anchor.block, daa_score: anchor.daa_score, utxo_commitment: header.utxo_commitment };
            let (block, state) = self
                .storage
                .palw_state_v2_store
                .read()
                .load_tip_retained_v1(&bundle.state)
                .map_err(reader_store_io_error)?
                .ok_or_else(|| Error::other("missing retained T12 native state"))?;
            if block != anchor.block || state.state_root() != anchor.palw_state {
                return Err(Error::other("T12 native state differs from pin"));
            }
            let root = self.virtual_processor.palw_committed_root_v1(&state);
            drop(state);
            let stores = self.virtual_stores.read();
            let current = stores.state.get().map_err(reader_store_io_error)?;
            stores
                .state
                .checked_funding_parent(&current, params.isolated_gc2_profile(), block, || root)
                .map_err(reader_store_io_error)?;
            NativeScopeV1::from_virtual(
                point,
                scheme,
                &current.utxo_diff,
                stores.utxo_set.iterator().map(|row| row.map_err(|_| UTXOS_UNAVAILABLE)),
                retain_limit,
            )
            .map_err(Error::other)
        })?;
        if !offline()
            || generation != self.lkg_virtual_state.load_versioned().0
            || self.get_checked_sink_v1().map_err(|e| Error::other(e.to_string()))? != anchor.block
            || self.storage.palw_state_v2_store.read().tip_key().map_err(reader_store_io_error)?
                != Some((anchor.block, anchor.palw_state))
        {
            return Err(Error::other("T12 selected publication changed during native pre-cut scan"));
        }
        Ok(scope)
    }
}
