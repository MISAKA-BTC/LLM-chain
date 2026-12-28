use super::{Consensus, factory::MultiConsensusManagementStore};
use crate::model::stores::{gc2_bootstrap::recovery::availability, pruning_meta::PruningMetaStores};
use kaspa_consensus_core::{api::ConsensusApi, pruning::PruningImportSessionV1};
use kaspa_consensusmanager::{ActivationError, ConsensusCtl};
use kaspa_database::prelude::{CachePolicy, DB};
use parking_lot::RwLock;
use std::{
    path::PathBuf,
    sync::{Arc, Weak},
    thread::JoinHandle,
};

pub struct Ctl {
    management_store: Arc<RwLock<MultiConsensusManagementStore>>,
    consensus_db_ref: Weak<DB>,
    consensus_db_path: PathBuf,
    consensus: Arc<Consensus>,
}

impl Ctl {
    pub fn new(
        management_store: Arc<RwLock<MultiConsensusManagementStore>>,
        consensus_db: Arc<DB>,
        consensus: Arc<Consensus>,
    ) -> Self {
        let consensus_db_path = consensus_db.path().to_owned();
        let consensus_db_ref = Arc::downgrade(&consensus_db);
        Self { management_store, consensus_db_ref, consensus_db_path, consensus }
    }
}

impl ConsensusCtl for Ctl {
    fn start(&self) -> Vec<JoinHandle<()>> {
        self.consensus.run_processors()
    }

    fn stop(&self) {
        self.consensus.signal_exit()
    }

    fn make_active(&self) {
        self.try_make_active(None).expect("cannot publish an incomplete staging generation");
    }

    fn try_make_active(&self, expected: Option<PruningImportSessionV1>) -> Result<(), ActivationError> {
        use std::io::{Error, ErrorKind};
        let db = self.consensus_db_ref.upgrade().ok_or_else(|| Error::from(ErrorKind::WouldBlock))?;
        let _owner = self.consensus.virtual_processor.pruning_import_session_lock.try_lock().ok_or_else(|| Error::from(ErrorKind::WouldBlock))?;
        // Read the actual DB instead of accepting a speculative cache value.
        // A newly created stage never inherits the legacy "absent means stable" default.
        let meta = PruningMetaStores::new(db.clone(), CachePolicy::Empty);
        let completed = meta.completed_staging_import().map_err(availability::completed)?;
        if expected.is_some_and(|session| session != completed) {
            return Err(Error::new(ErrorKind::InvalidData, "staging import owner changed").into());
        }
        db.flush_wal(true).map_err(availability::database)?;
        crate::model::stores::gc2_bootstrap::trust::ready(&self.consensus.config.params, true)?;
        self.consensus.gc2_checkpoint_ready_v1()?;
        self.consensus.virtual_processor.validate_falcon_staging_v1(completed)?;
        if self.consensus.gc2_material_refill_needed_v1(completed.epoch) {
            return Err(Error::new(ErrorKind::InvalidData, "staging Court inventory changed before publication").into());
        }
        self.management_store.write().commit_staging_checked(&self.consensus_db_path, &self.consensus.config, &db)
    }
}

/// Impl for test purposes
impl ConsensusCtl for Consensus {
    fn start(&self) -> Vec<JoinHandle<()>> {
        self.run_processors()
    }

    fn stop(&self) {
        self.signal_exit()
    }

    fn make_active(&self) {
        unimplemented!()
    }
}
