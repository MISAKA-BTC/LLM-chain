use std::sync::Arc;

use kaspa_database::{
    prelude::{CachedDbItem, DB, DirectDbWriter, StoreResult},
    registry::DatabaseStorePrefixes,
};

use crate::model::{CirculatingSupply, CirculatingSupplyDiff};

pub(super) fn apply_delta(current: u64, delta: CirculatingSupplyDiff) -> StoreResult<u64> {
    i128::from(current)
        .checked_add(delta)
        .and_then(|next| u64::try_from(next).ok())
        .ok_or_else(|| kaspa_database::prelude::StoreError::DataInconsistency("circulating supply outside u64".into()))
}

/// Reader API for `UtxoIndexTipsStore`.
pub trait CirculatingSupplyStoreReader {
    fn get(&self) -> StoreResult<u64>;
}

pub trait CirculatingSupplyStore: CirculatingSupplyStoreReader {
    fn update_circulating_supply(&mut self, supply_delta: CirculatingSupplyDiff) -> StoreResult<u64>;
    fn insert(&mut self, circulating_supply: u64) -> StoreResult<()>;
    fn remove(&mut self) -> StoreResult<()>;
}

/// A DB + cache implementation of `UtxoIndexTipsStore` trait
#[derive(Clone)]
pub struct DbCirculatingSupplyStore {
    db: Arc<DB>,
    access: CachedDbItem<u64>,
}

impl DbCirculatingSupplyStore {
    pub(super) fn stage(&self, batch: &mut rocksdb::WriteBatch, value: &u64) -> StoreResult<()> {
        self.access.stage_write(kaspa_database::prelude::BatchDbWriter::new(batch), value)
    }

    pub(super) fn published(&self) {
        self.access.invalidate_cache();
    }

    pub fn new(db: Arc<DB>) -> Self {
        Self { db: Arc::clone(&db), access: CachedDbItem::new(db, DatabaseStorePrefixes::CirculatingSupply.into()) }
    }
}

impl CirculatingSupplyStoreReader for DbCirculatingSupplyStore {
    fn get(&self) -> StoreResult<u64> {
        self.access.read()
    }
}

impl CirculatingSupplyStore for DbCirculatingSupplyStore {
    fn update_circulating_supply(&mut self, supply_delta: CirculatingSupplyDiff) -> StoreResult<u64> {
        if supply_delta == 0 {
            return self.get();
        }

        let next = apply_delta(self.get()?, supply_delta)?;
        self.insert(next)?;
        Ok(next)
    }

    fn insert(&mut self, circulating_supply: CirculatingSupply) -> StoreResult<()> {
        self.access.write(DirectDbWriter::new(&self.db), &circulating_supply)
    }

    fn remove(&mut self) -> StoreResult<()> {
        self.access.remove(DirectDbWriter::new(&self.db))
    }
}
