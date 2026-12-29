//! Single-writer isolated owner recovery. Ordinary UTXO processing rejects
//! these carriers. Only the private fork's anchor is a native selected block.
mod archive;
pub mod producer;
use super::Consensus;
pub use crate::model::stores::isolated_recovery_v2::adapter::Prefix;
use crate::model::stores::isolated_recovery_v2::adapter::{Link, Operation, Outcome, Replay, Update, Writer, missing};
pub use archive::log::{DirectBranch, DirectPage, DirectWalk, SelectedLog, Source, Start};
pub use archive::{Archive, Cut, Entry, Host, Limits, NativeView, Page, Registration, Request, ResultPage, Selection, Stamp};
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Cold,
    Running,
}

impl Phase {
    fn eligible(self, processors_started: bool, exiting: bool) -> bool {
        !exiting && processors_started == (self == Self::Running)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct OwnerCut {
    phase: Phase,
    at: (u64, u64, Hash64, u64),
}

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

    fn owner_publication(&self, phase: Phase) -> io::Result<OwnerCut> {
        if phase == Phase::Running {
            return Ok(OwnerCut { phase, at: self.pq_publication()? });
        }
        // Cold startup has no worker yet. Never relax the runtime PQ gate.
        // Check the stable import, full anticone and exact native publication
        // directly, just as for a synchronous write.
        let (generation, tip, state) = self.checked_sink_io_v1()?;
        let (session, stable) = self.virtual_processor.pruning_import_status().map_err(|e| io::Error::other(e.to_string()))?;
        if !stable {
            return Err(missing());
        }
        let cut = OwnerCut { phase, at: (generation, session.epoch, tip, state.daa_score) };
        self.with_owner_cut(cut, || Ok(()))?;
        Ok(cut)
    }

    /// Do not hold virtual or pruning locks across replay, caller code or
    /// historical reads. The private writer is exclusive and never calls
    /// consensus inside its RocksDB write.
    fn with_owner_cut(&self, expected: OwnerCut, action: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
        use std::sync::atomic::Ordering;
        let _stores = self.virtual_stores.try_read().ok_or_else(missing)?;
        let meta = self.pruning_meta_stores.try_read().ok_or_else(missing)?;
        let session = meta.import_session().map_err(super::reader_store_io_error)?;
        let (generation, tip, state) = self.checked_sink_io_v1()?;
        if !expected.phase.eligible(self.processors_started.load(Ordering::Acquire), self.is_consensus_exiting.load(Ordering::Acquire))
            || session.active.is_some()
            || session.utxos_started
            || session.utxos_imported
            || !meta.try_pruning_utxoset_stable_flag().map_err(super::reader_store_io_error)?
            || !meta.try_is_anticone_fully_synced().map_err(super::reader_store_io_error)?
            || !kaspa_utils::storage_budget::global_writable()
        {
            return Err(missing());
        }
        exact_cut(expected.at, (generation, session.epoch, tip, state.daa_score), action)
    }

    fn publish_owner_page(&self, expected: OwnerCut, db: &DB, batch: rocksdb::WriteBatch) -> io::Result<()> {
        self.with_owner_cut(expected, || {
            let mut options = rocksdb::WriteOptions::default();
            options.set_sync(true);
            db.write_opt(batch, &options).map_err(io::Error::other)
        })
    }

    fn check_owner_anchor(&self, publication: OwnerCut, prefix: &Prefix<'_>) -> io::Result<()> {
        let tip = publication.at.2;
        let base = prefix.parent();
        let mut checked = false;
        let mut verify = |native: &PalwChainStateV2| {
            if checked
                || native.last_point().is_none_or(|point| point.block != base || point.daa_score != prefix.daa)
                || native.state_root() != prefix.native.state_root()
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
        Ok(())
    }

    /// The caller locks the private history (including a retired suffix for
    /// Undo) and authenticates its order, reservations, grant, decisions and
    /// credential health independently. A public tip is never a private vote.
    fn replay_isolated_owner<'a>(
        &self,
        writer: &mut Writer,
        publication: OwnerCut,
        source: &Replay<'a, Operation<'a>>,
        walk: impl FnMut(&Link<'_>) -> crate::errors::BlockProcessResult<()>,
        update: Update,
        limit: u64,
        allow_write: bool,
    ) -> io::Result<Outcome> {
        self.check_isolated_owner_profile()?;
        self.check_owner_anchor(publication, source.base)?;
        let mut guard = || {
            if self.owner_publication(publication.phase)? != publication {
                return Err(missing());
            }
            Ok(())
        };
        guard()?;
        let result = source.with_inputs(walk, |input| {
            writer.step(
                &self.config.params,
                &self.services.transaction_validator,
                input,
                update,
                limit,
                allow_write,
                &mut guard,
                |db, batch| self.publish_owner_page(publication, db, batch),
            )
        });
        // Stored was committed under the exact publication. Re-reading a
        // newer tip here must not turn a successful undo into a second undo.
        if !matches!(&result, Ok(Outcome::Stored)) {
            guard()?;
        }
        result
    }
}

fn exact_cut(
    expected: (u64, u64, Hash64, u64),
    current: (u64, u64, Hash64, u64),
    write: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    if expected != current {
        return Err(missing());
    }
    write()
}

#[test]
fn cold_private_authority_never_opens_a_running_or_exiting_publication() {
    for started in [false, true] {
        assert_eq!(Phase::Cold.eligible(started, false), !started);
        assert_eq!(Phase::Running.eligible(started, false), started);
        assert!(!Phase::Cold.eligible(started, true));
        assert!(!Phase::Running.eligible(started, true));
    }
}

#[test]
fn private_page_never_commits_after_import_or_tip_return() {
    let h = Hash64::from_u64_word;
    let expected = (4, 5, h(6), 7);
    for stale in [(6, 5, h(6), 7), (4, 6, h(6), 7), (4, 5, h(9), 7), (4, 5, h(6), 8)] {
        assert_eq!(exact_cut(expected, stale, || panic!()).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    }
    let mut writes = 0;
    exact_cut(expected, expected, || {
        writes += 1;
        Ok(())
    })
    .unwrap();
    assert_eq!(writes, 1);
}
