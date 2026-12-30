//! An existing, unpruned local owner can be checked against the pinned
//! inventory in place. This path never restores pages or changes DB owners.
use super::*;
use crate::model::stores::pruning::{DbPruningStore, PruningStoreReader};

pub(super) struct Archive {
    before: MultiConsensusMetadata,
    bound: Vec<u8>,
    pub(super) previous: Option<(BlockHash, BlockHash)>,
}

fn prior_heads(meta: &MultiConsensusMetadata) -> io::Result<Option<(BlockHash, BlockHash)>> {
    match (meta.props.get(ARCHIVE), meta.props.get(VERIFIED)) {
        (None, None) => Ok(None),
        (Some(record), Some(token)) if meta.props.contains_key(trust::HEAD) => {
            let bytes = record.strip_prefix(token.as_slice()).ok_or_else(|| invalid("GC2 archive pin or identity changed"))?;
            let (tip, confirmed): (BlockHash, BlockHash) = borsh::from_slice(bytes)?;
            if [tip, confirmed].contains(&BlockHash::default()) {
                return Err(invalid("empty GC2 archival history"));
            }
            Ok(Some((tip, confirmed)))
        }
        _ => Err(invalid("missing GC2 archive custody record")),
    }
}

fn active(meta: &MultiConsensusMetadata) -> io::Result<(u64, Option<(BlockHash, BlockHash)>)> {
    let key = meta.current_consensus_key.ok_or_else(|| invalid("GC2 archive requires an existing local generation"))?;
    if !meta.is_archival_node
        || meta.staging_consensus_key.is_some()
        || [PENDING, CHECKING, RETIRING, DISCARD].iter().any(|name| meta.props.contains_key(*name))
        || meta.props.get(VERIFIED).is_some_and(|v| v.len() <= 72 || !valid_intent(key, v))
        || (!meta.props.contains_key(VERIFIED) && meta.props.keys().any(|k| k.starts_with(b"gc2/t13/trust/")))
    {
        return Err(invalid("GC2 archive requires an uninterrupted local archival owner"));
    }
    Ok((key, prior_heads(meta)?))
}

fn retained(db: &Arc<DB>, genesis: BlockHash) -> io::Result<()> {
    let store = DbPruningStore::new(db.clone());
    if store.retention_checkpoint().map_err(availability::completed)? != genesis
        || store.retention_period_root().map_err(availability::completed)? != genesis
    {
        return Err(invalid("GC2 archive no longer retains history from genesis"));
    }
    Ok(())
}

pub(super) fn reopen(meta: &MultiConsensusMetadata, db: &Arc<DB>, config: &Config) -> io::Result<Option<(BlockHash, BlockHash)>> {
    if config.is_archival {
        let (_, previous) = active(meta)?;
        trust::require_local_archive(&config.params)?;
        retained(db, config.genesis.hash)?;
        return Ok(previous);
    } else if meta.props.contains_key(ARCHIVE) {
        return Err(invalid("GC2 archival custody cannot reopen as pruned"));
    }
    Ok(None)
}

pub(super) fn prepare(
    factory: &Factory,
    store: &MultiConsensusManagementStore,
    meta: MultiConsensusMetadata,
    profile: Gc2Profile,
    generation: Arc<Generation>,
) -> io::Result<Option<Import>> {
    let params = &factory.config.params;
    trust::require_local_archive(params)?;
    let (key, previous) = active(&meta)?;
    let entry = store.named(key)?;
    let path = factory.db_root_dir.join(&entry.directory_name);
    let db = read_local(&path)?;
    retained(&db, params.genesis.hash)?;
    let mut bound = mark(key, &generation.pin);
    if let Some(token) = meta.props.get(VERIFIED) {
        bind_checked(&db, token)?;
        if token.starts_with(&bound) {
            // The live archive can have advanced past the inventory. Use
            // ordinary cold replay, including read-only stopped handoffs.
            if previous.is_none_or(|(tip, _)| tip != generation.block()) {
                return Err(invalid("GC2 archive checkpoint differs from its pinned inventory"));
            }
            return Ok(None);
        }
    }
    if trust::recovering(params)? && !trust::permit_successor(params, &meta.props, false)? {
        return Err(invalid("cannot replace an archival pin during cold recovery"));
    }
    freshness::ready(params, true)?;
    let db = check_incumbent(db)?;
    bound.extend_from_slice(&db.get_db_identity().map_err(availability::database)?);
    if bound.len() <= 72 || !valid_intent(key, &bound) {
        return Err(invalid("invalid local archive identity"));
    }
    Ok(Some(Import {
        archive: Some(Archive { before: meta, bound, previous }),
        generation,
        checking: false,
        allow_create: false,
        profile,
        entry,
        prior: None,
        reservation: None,
        local: None,
        envelope: 0,
        path,
    }))
}

impl Archive {
    pub(super) fn record(&self, db: &Arc<DB>, tip: BlockHash) -> io::Result<Vec<u8>> {
        let row = DbGc2LedgerStore::new(db.clone())
            .virtual_record()
            .map_err(availability::completed)?
            .ok_or_else(|| invalid("missing archival execution"))?;
        let confirmed = row.confirmed_head().ok_or_else(|| invalid("missing archival confirmation"))?;
        if row.ledger_tip != tip {
            return Err(availability::generation_changed("GC2 archive tip changed"));
        }
        let mut record = self.bound.clone();
        record.extend_from_slice(&borsh::to_vec(&(tip, confirmed))?);
        Ok(record)
    }

    pub(super) fn confirm(&self, observed: &MultiConsensusMetadata, db: &DB) -> io::Result<Vec<u8>> {
        if &self.before != observed {
            return Err(availability::generation_changed("GC2 archival owner changed during verification"));
        }
        bind_checked(db, &self.bound)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_archive_never_adopts_a_staged_or_portably_verified_owner() {
        let mut meta = MultiConsensusMetadata { is_archival_node: true, ..Default::default() };
        assert!(active(&meta).is_err());
        meta.current_consensus_key = Some(3);
        meta.max_key_used = 3;
        assert_eq!(active(&meta).unwrap(), (3, None));
        let mut token = mark(3, &"ab".repeat(32));
        token.extend_from_slice(b"archive");
        meta.props.insert(VERIFIED.to_vec(), token.clone());
        assert!(active(&meta).is_err());
        let heads = (BlockHash::from_u64_word(9), BlockHash::from_u64_word(7));
        token.extend_from_slice(&borsh::to_vec(&heads).unwrap());
        meta.props.insert(ARCHIVE.to_vec(), token);
        assert!(active(&meta).is_err());
        meta.props.insert(trust::HEAD.to_vec(), vec![1]);
        assert_eq!(active(&meta).unwrap(), (3, Some(heads)));
        for prop in [CHECKING, PENDING, RETIRING, DISCARD] {
            let mut pending = meta.clone();
            pending.props.insert(prop.to_vec(), vec![1]);
            assert!(active(&pending).is_err());
        }
        meta.staging_consensus_key = Some(4);
        assert!(active(&meta).is_err());
        meta.staging_consensus_key = None;
        meta.is_archival_node = false;
        assert!(active(&meta).is_err());
        meta.is_archival_node = true;
        meta.props.get_mut(ARCHIVE).unwrap().push(1);
        assert!(active(&meta).is_err());
    }

    #[test]
    fn local_archive_rechecks_genesis_retention_and_same_physical_owner() {
        let temp = kaspa_database::utils::get_kaspa_tempdir();
        let open = |name: &str| {
            kaspa_database::prelude::ConnBuilder::default().with_files_limit(16).with_db_path(temp.path().join(name)).build().unwrap()
        };
        let db = open("original");
        let genesis = BlockHash::from_u64_word(1);
        let other = BlockHash::from_u64_word(2);
        let mut store = DbPruningStore::new(db.clone());
        let mut update = |root, checkpoint| {
            let mut batch = WriteBatch::default();
            store.set_retention_period_root(&mut batch, root).unwrap();
            store.set_retention_checkpoint(&mut batch, checkpoint).unwrap();
            db.write(batch).unwrap();
        };
        for (root, checkpoint) in [(genesis, other), (other, genesis), (other, other)] {
            update(root, checkpoint);
            assert!(retained(&db, genesis).is_err());
        }
        update(genesis, genesis);
        retained(&db, genesis).unwrap();
        let before =
            MultiConsensusMetadata { is_archival_node: true, current_consensus_key: Some(1), max_key_used: 1, ..Default::default() };
        let mut bound = mark(1, &"aa".repeat(32));
        bound.extend_from_slice(&db.get_db_identity().unwrap());
        let archive = Archive { before: before.clone(), bound, previous: None };
        assert_eq!(archive.confirm(&before, &db).unwrap(), archive.bound);
        assert!(archive.confirm(&before, &open("replacement")).is_err());
        let mut changed = before;
        changed.max_key_used = 2;
        assert!(archive.confirm(&changed, &db).is_err());
    }
}
