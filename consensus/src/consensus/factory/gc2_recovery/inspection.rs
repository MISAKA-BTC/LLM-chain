//! A stopped recovery must replay the original native history before
//! independent review. Only the synchronous cold reader of this already
//! VERIFIED physical owner can use this scope. It is neither a fresh
//! checkpoint nor a permit to import, repair, publish, sign or pay.
use super::*;
use std::{cell::RefCell, marker::PhantomData, rc::Rc, sync::Weak};

thread_local! {
    static STOPPED_READER: RefCell<Option<Weak<()>>> = const { RefCell::new(None) };
}

pub(crate) fn inspecting_stopped_gc2_owner(db: &DB) -> bool {
    STOPPED_READER.with(|current| current.borrow().as_ref().is_some_and(|owner| owner.ptr_eq(&db.open_lifetime())))
}

struct Inspection(PhantomData<Rc<()>>);

impl Inspection {
    fn enter(db: &DB) -> io::Result<Self> {
        STOPPED_READER.with(|current| {
            let mut slot = current.borrow_mut();
            if slot.is_some() {
                return Err(invalid("nested GC2 cold inspection"));
            }
            *slot = Some(db.open_lifetime());
            Ok(Self(PhantomData))
        })
    }
}

impl Drop for Inspection {
    fn drop(&mut self) {
        STOPPED_READER.with(|current| current.borrow_mut().take());
    }
}

pub(in crate::consensus::factory) struct Reopen {
    pub(in crate::consensus::factory) archive_heads: Option<(BlockHash, BlockHash)>,
    before: MultiConsensusMetadata,
    inspection: Option<Inspection>,
}

// The normal constructor can initialize missing legacy metadata and run
// optional EVM maintenance. A stopped owner must need neither operation.
fn existing_inventory(db: &Arc<DB>) -> io::Result<()> {
    use crate::model::stores::{
        pruning::{DbPruningStore, PruningStoreReader},
        pruning_meta::PruningMetaStores,
    };
    let meta = PruningMetaStores::new(db.clone(), CachePolicy::Empty);
    let mut defaults = WriteBatch::default();
    meta.stage_legacy_defaults(&mut defaults).map_err(availability::completed)?;
    let pruning = DbPruningStore::new(db.clone());
    pruning.retention_period_root().map_err(availability::completed)?;
    let session = meta.import_session().map_err(availability::completed)?;
    if !defaults.is_empty()
        || session.active.is_some()
        || session.utxos_started
        || session.utxos_imported
        || !meta.try_pruning_utxoset_stable_flag().map_err(availability::completed)?
        || !meta.try_is_anticone_fully_synced().map_err(availability::completed)?
        || meta.utxoset_position().map_err(availability::completed)? != pruning.pruning_point().map_err(availability::completed)?
    {
        return Err(invalid("GC2 stopped reader requires an intact local inventory"));
    }
    Ok(())
}

impl Reopen {
    pub(super) fn begin(config: &Config, db: &Arc<DB>, key: u64, mut before: MultiConsensusMetadata) -> io::Result<Self> {
        let params = &config.params;
        let profile = params.isolated_gc2_profile().ok_or_else(|| invalid("missing GC2 recovery profile"))?;
        let generation = configured(profile).ok_or_else(|| invalid("missing adopted recovery generation"))?;
        generation.check_config(params, profile)?;
        let token = before.props.get(VERIFIED).ok_or_else(|| invalid("missing GC2 published owner"))?;
        if before.current_consensus_key != Some(key) || !token.starts_with(&mark(key, &generation.pin)) {
            return Err(availability::generation_changed("GC2 published owner changed during open"));
        }
        require_writer_image(&before, &before)?;
        let archive_heads = archive::reopen(&before, db, config)?;
        bind_checked(db, token)?;
        trust::stage(params, &mut before.props, true, |_, _| Err(invalid("cannot replace a live origin on reopen")))?;
        let inspection =
            if params.is_paid_devnet() && profile.public_activation_id().is_none() && trust::held_reader(params, &before.props)? {
                if config.evm_materialize_pp_anchor || config.evm_prune_legacy_206 {
                    return Err(invalid("cannot run EVM storage maintenance during stopped GC2 replay"));
                }
                existing_inventory(db)?;
                Some(Inspection::enter(db)?)
            } else {
                None
            };
        Ok(Self { archive_heads, before, inspection })
    }

    pub(super) fn confirm(&self, observed: &MultiConsensusMetadata, db: &DB) -> io::Result<()> {
        require_writer_image(observed, &self.before)?;
        if self.inspection.is_some() != inspecting_stopped_gc2_owner(db) {
            return Err(availability::generation_changed("GC2 stopped reader changed during replay"));
        }
        bind_checked(db, &observed.props[VERIFIED])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stopped_history_scope_is_local_to_the_verified_open_and_startup_thread() {
        let root = kaspa_database::utils::get_kaspa_tempdir();
        let open = |name: &str| {
            kaspa_database::prelude::ConnBuilder::default().with_files_limit(16).with_db_path(root.path().join(name)).build().unwrap()
        };
        let db = open("existing");
        assert!(!inspecting_stopped_gc2_owner(&db));
        let scope = Inspection::enter(&db).unwrap();
        assert!(inspecting_stopped_gc2_owner(&db));
        assert!(Inspection::enter(&db).is_err());
        assert!(!inspecting_stopped_gc2_owner(&open("staged")));
        std::thread::scope(|s| {
            s.spawn(|| assert!(!inspecting_stopped_gc2_owner(&db)));
        });
        drop(db);
        let reopened = open("existing");
        assert!(!inspecting_stopped_gc2_owner(&reopened));
        drop(scope);
        let check = || -> io::Result<()> {
            let _scope = Inspection::enter(&reopened)?;
            assert!(inspecting_stopped_gc2_owner(&reopened));
            Err(invalid("selected view changed"))
        };
        assert!(check().is_err());
        assert!(!inspecting_stopped_gc2_owner(&reopened));
    }

    #[test]
    fn stopped_reader_does_not_initialize_missing_pruning_metadata() {
        let root = kaspa_database::utils::get_kaspa_tempdir();
        let db = kaspa_database::prelude::ConnBuilder::default()
            .with_files_limit(16)
            .with_db_path(root.path().join("missing"))
            .build()
            .unwrap();
        let before = db.latest_sequence_number();
        assert!(existing_inventory(&db).is_err());
        assert_eq!(before, db.latest_sequence_number());
        assert!(!inspecting_stopped_gc2_owner(&db));
    }

    #[test]
    fn stopped_history_cannot_reuse_a_changed_management_image_for_review() {
        let root = kaspa_database::utils::get_kaspa_tempdir();
        let db = kaspa_database::prelude::ConnBuilder::default()
            .with_files_limit(16)
            .with_db_path(root.path().join("review"))
            .build()
            .unwrap();
        let mut before = MultiConsensusMetadata { current_consensus_key: Some(1), max_key_used: 1, ..Default::default() };
        before.props.insert(VERIFIED.to_vec(), bind_checked(&db, &mark(1, &"ab".repeat(32))).unwrap());
        let replay = Reopen { archive_heads: None, before: before.clone(), inspection: Some(Inspection::enter(&db).unwrap()) };
        replay.confirm(&before, &db).unwrap();
        let mut changed = before.clone();
        changed.props.insert(trust::HEAD.to_vec(), vec![2]);
        assert!(replay.confirm(&changed, &db).is_err());
        before.staging_consensus_key = Some(2);
        assert!(replay.confirm(&before, &db).is_err());
    }
}
