//! Single-writer isolated owner recovery. Ordinary UTXO processing rejects
//! these carriers. Only the private fork's anchor is a native selected block.
use super::Consensus;
use crate::model::stores::isolated_recovery_v2::adapter::{Link, Operation, Outcome, Replay, Update, Writer, missing};
use kaspa_consensus_core::{
    Hash64,
    api::ConsensusApi,
    config::{genesis::PALW_T12_GENESIS, params::PqEnforcementMode},
    network::NetworkType,
    palw_state_v2::PalwChainStateV2,
    pq_accounts::native::recovery_fee::transport_v2::Selected,
};
use kaspa_database::prelude::DB;
use std::{io, sync::Arc};

fn conflict() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "isolated recovery branch identity mismatch")
}

impl Consensus {
    /// No path creation or implicit bootstrap. The host supplies its own
    /// dedicated, exclusively opened DB, never a handle to consensus stores.
    pub(crate) fn isolated_owner_writer(&self, private_db: Arc<DB>) -> io::Result<Writer> {
        self.check_isolated_owner_profile()?;
        Writer::open(private_db)
    }

    fn check_isolated_owner_profile(&self) -> io::Result<()> {
        let params = &self.config.params;
        if params.net.network_type != NetworkType::Devnet
            || params.genesis.hash == PALW_T12_GENESIS.hash
            || !matches!(params.pq_enforcement, PqEnforcementMode::Consensus)
            || params.native_pq_launch().is_none_or(|p| p.activation_daa == u64::MAX || p.validate_pins().is_err())
        {
            return Err(io::ErrorKind::Unsupported.into());
        }
        Ok(())
    }

    /// The caller locks the private history (including a retired suffix for
    /// Undo) and authenticates its order, reservations, grant, decisions and
    /// credential health independently. A public tip is never a private vote.
    pub(crate) fn replay_isolated_owner<'a>(
        &self,
        writer: &mut Writer,
        source: &Replay<'a, Operation<'a>>,
        walk: impl FnMut(&Link<'_>) -> crate::errors::BlockProcessResult<()>,
        update: Update,
        limit: u64,
        mut check_writer: impl FnMut(Hash64, Update) -> io::Result<()>,
    ) -> io::Result<Outcome> {
        self.check_isolated_owner_profile()?;
        check_writer(source.tip.hash, update)?;
        let publication = self.pq_publication()?;
        let tip = publication.2;
        let base = source.base.parent();
        let mut checked = false;
        let mut verify = |native: &PalwChainStateV2| {
            if checked
                || native.last_point().is_none_or(|point| point.block != base || point.daa_score != source.base.daa)
                || native.state_root() != source.base.native.state_root()
            {
                return Err(conflict());
            }
            checked = true;
            Ok(())
        };
        if base == tip {
            self.read_holder_state(tip, |native, _| verify(native))?;
        } else {
            if !self.is_chain_ancestor_of(base, tip).map_err(|_| missing())? {
                return Err(conflict());
            }
            self.palw_tb1_read_schedule_state(tip, base, &mut verify)?;
        }
        if !checked {
            return Err(missing());
        }
        let mut guard = || {
            check_writer(source.tip.hash, update)?;
            if self.pq_publication()? != publication {
                return Err(missing());
            }
            Ok(())
        };
        guard()?;
        let result = source.with_inputs(walk, |input| {
            writer.step(&self.config.params, &self.services.transaction_validator, input, update, limit, &mut guard)
        });
        guard()?;
        result
    }
}
