//! Read-only market evidence has its own immutable namespace. It never
//! participates in payment recovery, input inventory or dispatch CAS.
use super::{Error, NetworkId, Result, directory, disk};
use std::path::Path;

const LIMIT: usize = 16_384;
// Only an order comparison may contain the 131 distinct public credits.
const ORDER_LIMIT: usize = 128 * 1024;
// rememberPqAccountAt binds two individually bounded projections (current
// authority and the chosen receipt block) plus the original snapshot.
const PQ_LIMIT: usize = 2 * kaspa_rpc_core::pq_account::MAX_BYTES + LIMIT;

pub(in crate::utxo) async fn market_checkpoint(
    network: NetworkId, digest: [u8; 32], import: Option<Vec<u8>>, order: bool,
) -> Result<Vec<u8>> {
    let (namespace, limit) = if order { ("order-comparison-v1", ORDER_LIMIT) } else { ("market-checkpoint-v1", LIMIT) };
    checkpoint(network, digest, import, namespace, limit).await
}

/// Selected account details have their own bounded namespace. The
/// snapshot and identifying fields surround a full account asset view.
pub(in crate::utxo) async fn pq_checkpoint(
    network: NetworkId, digest: [u8; 32], import: Option<Vec<u8>>,
) -> Result<Vec<u8>> {
    checkpoint(network, digest, import, "pq-observation-v1", PQ_LIMIT).await
}

async fn checkpoint(
    network: NetworkId, digest: [u8; 32], import: Option<Vec<u8>>, namespace: &str, limit: usize,
) -> Result<Vec<u8>> {
    let key = format!("{namespace}-{network}-{}", faster_hex::hex_string(&digest));
    if let Some(bytes) = &import {
        check(bytes, None, limit)?;
    }
    #[cfg(target_arch = "wasm32")]
    if !workflow_core::runtime::is_node() {
        return browser(key, import, limit).await;
    }
    let path = directory(network)?.with_file_name(key);
    record(&path, import.as_deref(), limit)
}

fn check(bytes: &[u8], expected: Option<&[u8]>, limit: usize) -> Result<()> {
    if bytes.is_empty() || bytes.len() > limit || expected.is_some_and(|raw| raw != bytes) {
        return Err(Error::custom("invalid local market checkpoint"));
    }
    Ok(())
}

fn record(dir: &Path, import: Option<&[u8]>, limit: usize) -> Result<Vec<u8>> {
    // Reuse private permissions and atomic link publication. Revision 1
    // is the only permitted row. Never recreate a primary from a seal.
    let file = dir.join("1.payment");
    if let Some(raw) = import {
        if disk::revision(dir)? == 0 {
            let tmp = dir.join(format!("{}.tmp", rand::random::<u128>()));
            let result = disk::publish(dir, &tmp, &file, raw, || Ok(()));
            disk::remove(&tmp);
            result?;
        }
    }
    if disk::revision(dir)? != 1 {
        return Err(Error::custom("missing or damaged local market checkpoint"));
    }
    let bytes = disk::read(&file)?;
    check(&bytes, import, limit)?;
    // Only explicit imports may repair a missing second hard link.
    #[cfg(any(unix, target_arch = "wasm32"))]
    if import.is_some() {
        disk::check_seal(dir, &file, 1, &bytes)?;
    }
    Ok(bytes)
}

#[cfg(target_arch = "wasm32")]
async fn browser(key: String, import: Option<Vec<u8>>, limit: usize) -> Result<Vec<u8>> {
    use indexed_db_futures::prelude::*;
    use js_sys::Uint8Array;
    use wasm_bindgen::prelude::*;
    use workflow_core::task::call_async_no_send;
    call_async_no_send!(async move {
        let failed = |_| Error::custom("market checkpoint database unavailable");
        let mut req = IdbDatabase::open_u32("wallet-market-checkpoints-v1", 1).map_err(failed)?;
        req.set_on_upgrade_needed(Some(|event: &IdbVersionChangeEvent| -> std::result::Result<(), JsValue> {
            event.db().create_object_store("originals")?;
            Ok(())
        }));
        let db = req.await.map_err(failed)?;
        let mode = if import.is_some() { IdbTransactionMode::Readwrite } else { IdbTransactionMode::Readonly };
        let tx = db.transaction_on_one_with_mode("originals", mode).map_err(failed)?;
        let store = tx.object_store("originals").map_err(failed)?;
        let bytes = match store.get_owned(&key).map_err(failed)?.await.map_err(failed)? {
            Some(value) => {
                let array = value.dyn_into::<Uint8Array>().map_err(|_| Error::StaleUtxoObservation)?;
                if array.length() as usize > limit {
                    return Err(Error::StaleUtxoObservation);
                }
                let bytes = array.to_vec();
                check(&bytes, import.as_deref(), limit)?;
                bytes
            }
            None => {
                let bytes = import.ok_or_else(|| Error::custom("missing or damaged local market checkpoint"))?;
                store.add_key_val_owned(key.as_str(), &Uint8Array::from(bytes.as_slice())).map_err(failed)?;
                bytes
            }
        };
        drop(store);
        tx.await.into_result().map_err(failed)?;
        db.close();
        Ok(bytes)
    })
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn protected_payment_reopens_with_the_original_funding_and_independent_request() -> Result<()> {
        use kaspa_consensus_core::{
            Hash, Hash64, market_external_v2::{LockRow, Payment, PayoutPolicy, Prefix, Request},
            network::NetworkType, tx::TransactionOutpoint,
        };
        use kaspa_rpc_core::market_payout::{Funding, ProtectedPayment};
        let h = Hash64::from_u64_word;
        let network = NetworkId::new(NetworkType::Mainnet);
        let policy = PayoutPolicy {
            network: h(1), genesis: h(2), tx_profile: h(3), activation_daa: 10, service: h(4), asset: h(5),
            destination: h(6), escrow: h(7), owner: h(8), max_amount: 9_007_199_254_740_993,
            max_lock_fee: 41, max_payout_fee: 42, max_pending: 1, max_rows: 4, max_bytes: 1 << 20,
        };
        let funding = [9, 10, 11].map(|n| Funding { point: TransactionOutpoint::new(h(n), 3), accepting_block: h(n + 10) });
        let request = Request {
            network: policy.network, genesis: policy.genesis, owner: policy.owner, asset: policy.asset,
            amount: policy.max_amount.into(), destination: policy.destination, nonce: u64::MAX,
            source: Request::source_id(&funding[0].point), policy: policy.id(),
        };
        let row = LockRow {
            request, source_tx: h(9), source_index: 3, fee_tx: h(10), fee_index: 3, fee: 41,
            intent_tx: h(25), block: h(26), daa: 19,
            paid: Some(Payment {
                tx: h(28), block: h(29), daa: 21, fee_tx: h(11), fee_index: 3,
                prefix: Prefix { block: h(27), root: h(37) }, fee: 42,
            }),
        };
        let id = request.id()?;
        let protected = Prefix { block: h(30), root: h(40) };
        let wire = borsh::to_vec(&(policy, funding, row, protected))?;
        let params = Hash::from_u64_word(1);
        let schedule = Hash::from_u64_word(2);
        let raw = serde_json::json!({
            "kind":"market-payout-checkpoint-v1","network":network,"requestId":id,
            "consensusParamsId":params,"consensusScheduleId":schedule,"paymentHex":faster_hex::hex_string(&wire)
        }).to_string();
        ProtectedPayment::parse(&raw, network, id)?;
        let dir = std::env::temp_dir().join(format!("market-p2-{}", rand::random::<u128>()));
        record(&dir, Some(raw.as_bytes()), LIMIT)?;
        drop(raw);
        let restored = String::from_utf8(record(&dir, None, LIMIT)?).unwrap();
        let pin = ProtectedPayment::parse(&restored, network, id)?;
        assert_eq!(pin.identity(), (policy.genesis, params, schedule));
        assert_eq!(pin.request_id(), id);
        assert!(ProtectedPayment::parse(&restored, network, h(9)).is_err());
        assert!(ProtectedPayment::parse(&restored, NetworkId::new(NetworkType::Simnet), id).is_err());
        std::fs::remove_file(dir.join("1.payment"))?;
        std::fs::remove_file(dir.join("1.seal"))?;
        std::fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn pq_history_reopens_the_full_asset_view_without_relaxing_payment_limits() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("pq-observation-{}", rand::random::<u128>()));
        let bytes = vec![11u8; 2 * kaspa_rpc_core::pq_account::MAX_BYTES + LIMIT];
        assert_eq!(bytes.len(), PQ_LIMIT);
        assert!(check(&bytes, None, kaspa_rpc_core::pq_account::MAX_BYTES + LIMIT).is_err());
        assert!(check(&bytes, None, ORDER_LIMIT).is_err());
        assert!(check(&bytes, None, LIMIT).is_err());
        assert!(check(&vec![1u8; PQ_LIMIT + 1], None, PQ_LIMIT).is_err());
        assert_eq!(record(&dir, Some(&bytes), PQ_LIMIT)?, bytes);
        assert_eq!(record(&dir, None, PQ_LIMIT)?, bytes);
        assert!(record(&dir, Some(b"replacement"), PQ_LIMIT).is_err());
        std::fs::remove_file(dir.join("1.payment"))?;
        assert!(record(&dir, None, PQ_LIMIT).is_err());
        std::fs::remove_file(dir.join("1.seal"))?;
        std::fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn full_order_history_fits_without_relaxing_the_payout_checkpoint_limit() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("order-pin-{}", rand::random::<u128>()));
        let bytes = vec![1u8; ORDER_LIMIT];
        assert!(check(&bytes, None, LIMIT).is_err());
        assert!(check(&vec![1u8; ORDER_LIMIT + 1], None, ORDER_LIMIT).is_err());
        assert_eq!(record(&dir, Some(&bytes), ORDER_LIMIT)?, bytes);
        assert_eq!(record(&dir, None, ORDER_LIMIT)?, bytes);
        assert!(record(&dir, None, LIMIT).is_err());
        std::fs::remove_file(dir.join("1.payment"))?;
        std::fs::remove_file(dir.join("1.seal"))?;
        std::fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn market_import_survives_reopen_and_never_overwrites_or_recreates_a_missing_primary() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("market-pin-{}", rand::random::<u128>()));
        assert!(record(&dir, None, LIMIT).is_err());
        assert!(!dir.exists());
        let raw = b"trusted checkpoint";
        assert_eq!(record(&dir, Some(raw), LIMIT)?, raw);
        assert_eq!(record(&dir, Some(raw), LIMIT)?, raw);
        assert!(record(&dir, Some(b"different"), LIMIT).is_err());
        assert_eq!(record(&dir, None, LIMIT)?, raw);
        std::fs::remove_file(dir.join("1.payment"))?;
        assert!(record(&dir, None, LIMIT).is_err());
        assert!(record(&dir, Some(raw), LIMIT).is_err());
        std::fs::remove_file(dir.join("1.seal"))?;
        std::fs::remove_dir(dir)?;
        Ok(())
    }
}
