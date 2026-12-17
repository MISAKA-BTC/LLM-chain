use kaspa_wallet_core::{
    error::Error,
    storage::{
        local::transaction::{fsio, indexdb},
        Binding, TransactionData, TransactionId, TransactionRecord, TransactionRecordStore,
    },
    utxo::UtxoContextId,
};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub async fn probe_history(node: bool, legacy: bool) -> Result<String, JsValue> {
    let s: Box<dyn TransactionRecordStore> = if node {
        Box::new(fsio::TransactionStore::new(".", "offline"))
    } else {
        Box::new(indexdb::TransactionStore::new("offline"))
    };
    let r = record();
    let (b, n, i) = (r.binding(), r.network_id(), r.id());
    if legacy {
        let previous = s.load_single(b, n, i).await?;
        if previous.note.as_deref() != Some("retained")
            || previous.id != r.id
            || previous.binding.to_hex() != r.binding.to_hex()
            || previous.unixtime_msec != r.unixtime_msec
        {
            return Ok("legacy".into());
        }
    } else {
        if !matches!(s.load_single(b, n, i).await, Err(Error::NoRecordsFound)) {
            return Ok("missing".into());
        }
        if !s.store_discovered(&r).await? {
            return Ok("insert".into());
        }
        let mut edited = r.clone();
        edited.note = Some("retained".into());
        s.store(&[&edited]).await?;
    }
    if s.store_discovered(&r).await?
        || s.load_single(b, n, i).await?.note.as_deref() != Some("retained")
    {
        return Ok("note".into());
    }
    let mut second = r.clone();
    second.id = TransactionId::from_bytes([2; 64]);
    match s.store_discovered(&second).await {
        Ok(true) => {}
        Ok(false) => return Ok("duplicate".into()),
        Err(e) => return Ok(format!("timestamp:{e}")),
    }
    if s.load_single(b, n, second.id()).await?.id != second.id {
        return Ok("read".into());
    }
    let range = s.load_range(b, n, None, 0..2).await?;
    if range.total != 2
        || range.transactions.len() != 2
        || range.transactions[0].id == range.transactions[1].id
    {
        return Ok("range".into());
    }
    Ok("pass".into())
}

fn record() -> TransactionRecord {
    TransactionRecord {
        id: TransactionId::from_bytes([1; 64]),
        unixtime_msec: Some(123456),
        value: 0,
        binding: Binding::Custom(UtxoContextId::new(Default::default())),
        block_daa_score: 30664,
        network_id: "testnet-12".parse().unwrap(),
        transaction_data: TransactionData::External {
            utxo_entries: vec![],
            aggregate_input_value: 0,
        },
        note: None,
        metadata: None,
    }
}

#[wasm_bindgen]
pub fn legacy_seed() -> Vec<u8> {
    let mut r = record();
    r.note = Some("retained".into());
    borsh::to_vec(&kaspa_wallet_core::storage::Encryptable::from(r)).unwrap()
}
#[wasm_bindgen]
pub fn legacy_name() -> String {
    let r = record();
    indexdb::TransactionStore::new("offline")
        .make_db_name(&r.binding.to_hex(), &r.network_id.to_string())
}
#[wasm_bindgen]
pub fn legacy_id() -> String {
    record().id.to_string()
}
