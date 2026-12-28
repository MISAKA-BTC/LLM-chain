//! Recover a user's local SafeJSON backup after losing the signer response.
//! The backup has no authority to sign, submit, release inputs or imply acceptance.
use super::{Error, NetworkId, Phase, Result, State, TransactionId, resume::checked_fee, store};
use crate::utxo::{UtxoContext, UtxoEntryId};
use kaspa_addresses::Address;
use kaspa_consensus_client::string::SerializableTransaction;
use kaspa_consensus_core::{
    hashing::{sighash::SigHashReusedValuesUnsync, sighash_type::SIG_HASH_ALL},
    mldsa87_primitives::{MLDSA87_PUBKEY_LEN, MLDSA87_SIGNATURE_LEN, p2pkh_mldsa87_payload},
    subnets::SUBNETWORK_ID_NATIVE,
    tx::{PopulatedTransaction, SignableTransaction, TransactionOutpoint, UtxoEntry},
};
use kaspa_txscript::{ScriptPolicy, TxScriptEngine, caches::Cache, extract_script_pub_key_address};
use sha2::{Digest, Sha256};

pub(super) fn source_digest(tx: &SignableTransaction) -> Result<[u8; 32]> {
    if tx.tx.inputs.len() != tx.entries.len() || tx.entries.iter().any(Option::is_none) {
        return Err(Error::custom("missing signing input data"));
    }
    Ok(Sha256::digest(borsh::to_vec(&tx.entries)?).into())
}

struct Backup {
    signed: SignableTransaction,
    digest: [u8; 32],
}

fn invalid() -> Error {
    Error::custom("invalid local signed payment backup")
}

impl Backup {
    fn read(id: TransactionId, json: &str, expected: &str, network: NetworkId) -> Result<Self> {
        if expected.len() != 64 || json.is_empty() || json.len() > 16 * 1024 * 1024 {
            return Err(invalid());
        }
        let digest: [u8; 32] = Sha256::digest(json.as_bytes()).into();
        if faster_hex::hex_string(&digest) != expected {
            return Err(invalid());
        }
        let backup = SerializableTransaction::deserialize_from_json(json).map_err(|_| invalid())?;
        // The general SafeJSON decoder defaults a missing or invalid mass to zero.
        if backup.id != id || backup.mass.parse::<u64>().is_err() || backup.inputs.is_empty() || backup.outputs.is_empty()
            || backup.subnetwork_id != SUBNETWORK_ID_NATIVE || !backup.payload.is_empty()
        {
            return Err(invalid());
        }
        for input in &backup.inputs {
            let source = &input.utxo;
            let address = extract_script_pub_key_address(&source.script_public_key, network.into()).map_err(|_| invalid())?;
            if p2pkh_mldsa87_payload(&source.script_public_key).is_none() || source.address.as_ref().is_some_and(|a| a != &address) {
                return Err(invalid());
            }
        }
        let signed = SignableTransaction::try_from(backup).map_err(|_| invalid())?;
        if signed.tx.id() != id || signed.tx.gas != 0 || !signed.tx.id_is_current() {
            return Err(invalid());
        }
        Ok(Self { signed, digest })
    }

    fn verify(&self, fee: u64) -> Result<()> {
        let signed = &self.signed;
        let total = signed.entries.iter().try_fold(0u64, |sum, entry| sum.checked_add(entry.as_ref()?.amount)).ok_or_else(invalid)?;
        if checked_fee(&signed.tx, total, fee)? != fee {
            return Err(Error::custom("recovered payment fee differs from intent"));
        }
        let entries = signed.entries.iter().cloned().collect::<Option<Vec<_>>>().ok_or_else(invalid)?;
        let populated = PopulatedTransaction::new(&signed.tx, entries);
        let reused = SigHashReusedValuesUnsync::new();
        let cache = Cache::new(128);
        for (index, input) in signed.tx.inputs.iter().enumerate() {
            // Require the wallet's two canonical pushes and full-output authorization.
            // The consensus engine checks the key against the source and the signature.
            const S: usize = MLDSA87_SIGNATURE_LEN + 1;
            const K: usize = MLDSA87_PUBKEY_LEN;
            let script = &input.signature_script;
            if script.len() != 3 + S + 3 + K || !script.starts_with(&[0x4d, S as u8, (S >> 8) as u8])
                || script[3 + S - 1] != SIG_HASH_ALL.to_u8()
                || !script[3 + S..].starts_with(&[0x4d, K as u8, (K >> 8) as u8])
            {
                return Err(invalid());
            }
            let mut engine = TxScriptEngine::from_transaction_input(&populated, input, index, &populated.entries[index], &reused, &cache)
                .with_script_policy(ScriptPolicy::PQ_ONLY);
            engine.execute().map_err(|_| invalid())?;
        }
        Ok(())
    }
}

impl State {
    fn recover(
        &mut self,
        backup: Backup,
        network: NetworkId,
        owns: impl Fn(TransactionOutpoint, &Address, &UtxoEntry, bool) -> bool,
    ) -> Result<bool> {
        let tx = &backup.signed.tx;
        let row = self.rows.iter().find(|r| r.original.id() == tx.id()).ok_or_else(|| Error::custom("missing payment signing intent"))?;
        let sources = source_digest(&backup.signed)?;
        let (fee, legacy, installed) = match row.phase {
            Phase::Signing { fee } | Phase::LegacySigningBound { fee, .. } => (fee, true, false),
            Phase::SigningBound { fee, sources: expected, .. } if expected == sources => (fee, false, false),
            Phase::Recovered { fee, sources: expected, backup: digest, .. }
                if expected == sources && digest == backup.digest && row.original == *tx => (fee, false, true),
            _ => return Err(Error::custom("payment backup conflicts with existing journal")),
        };
        for (input, entry) in tx.inputs.iter().zip(&backup.signed.entries) {
            let entry = entry.as_ref().ok_or_else(invalid)?;
            let address = extract_script_pub_key_address(&entry.script_public_key, network.into()).map_err(|_| invalid())?;
            if !owns(input.previous_outpoint, &address, entry, legacy) {
                return Err(Error::custom("payment backup requires matching wallet sources"));
            }
        }
        if installed {
            return Ok(false);
        }
        backup.verify(fee)?;
        let phase = Phase::Recovered { fee, genesis: row.phase.genesis(), sources, backup: backup.digest };
        let unsigned = row.original.clone();
        self.install_original(&unsigned, backup.signed.tx, fee, phase)?;
        Ok(true)
    }
}

impl UtxoContext {
    /// Supply the original SafeJSON and its separately retained SHA-256. This
    /// operation is local only. Call payment_status to check selected history.
    pub async fn recover_signed_payment(&self, id: TransactionId, json: &str, backup_sha256: &str) -> Result<String> {
        let processor = self.processor();
        let network = processor.network_id()?;
        let generation = processor.utxo_observation_generation();
        let backup = Backup::read(id, json, backup_sha256, network)?;
        let mut state = store::load(network).await?;
        let current = || {
            if !self.network_matches_processor() || processor.network_id()? != network {
                return Err(Error::UtxoContextNetworkMismatch);
            }
            Ok(())
        };
        current()?;
        let addresses = self.addresses();
        let changed = state.recover(backup, network, |point, address, source, legacy| {
            if !addresses.contains(address) {
                return false;
            }
            // Old signing intents did not commit to UTXO metadata. Require
            // those exact entries from this wallet's rescan in that case.
            !legacy || self.context().map.get(&UtxoEntryId::from(point)).is_some_and(|local| {
                local.address().as_ref() == Some(address) && UtxoEntry::from(local.utxo.as_ref()) == *source
            })
        })?;
        processor.with_utxo_observation_generation(generation, current)?;
        if changed {
            store::save(network, &mut state).await?;
        }
        if store::load(network).await?.revision != state.revision {
            return Err(Error::StaleUtxoObservation);
        }
        processor.with_utxo_observation_generation(generation, || {
            current()?;
            let row = state.rows.iter().find(|row| row.original.id() == id).ok_or(Error::StaleUtxoObservation)?;
            row.status(&state, Some("selectedHistoryPending"))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        network::NetworkType,
        tx::{Transaction, TransactionInput, TransactionOutput},
    };
    use kaspa_rpc_core::{GetVirtualChainFromBlockResponse, RpcAcceptedTransactionIds};
    use kaspa_wallet_keys::kaspa_pq::{derive_keypair, sign_transaction_inputs_mldsa87};
    use std::collections::HashSet;

    #[test]
    fn local_backup_binds_every_input_fee_and_signature_without_granting_dispatch() -> Result<()> {
        let network = NetworkId::new(NetworkType::Mainnet);
        let h = TransactionId::from_u64_word;
        let key = derive_keypair("mainnet", 0, 0, 0, &[7; 64]);
        let owner = key.address(network.into());
        let script = kaspa_txscript::pay_to_address_script(&owner);
        let inputs = (0..2).map(|i| TransactionInput::new(TransactionOutpoint::new(h(1), i), vec![], 0, 1)).collect();
        let outputs = vec![TransactionOutput::new(500, script.clone()), TransactionOutput::new(450, script.clone())];
        let tx = Transaction::new(0, inputs, outputs, 0, SUBNETWORK_ID_NATIVE, 0, vec![]).with_mass(123);
        let id = tx.id();
        let mut populated = SignableTransaction::with_entries(
            tx.clone(), vec![UtxoEntry::new(400, script.clone(), 7, false), UtxoEntry::new(600, script, 9, false)],
        );
        let mut state = State::empty(network);
        state.add(tx, h(2))?;
        let bound = Phase::SigningBound { fee: 50, genesis: h(3), sources: source_digest(&populated)? };
        state.rows[0].phase = bound;
        state.revision = 1;
        let initial = store::encode(&state)?;
        let mut state = store::decode(&initial, network)?;
        assert!(state.check_genesis(h(4)).is_err());
        assert_eq!(sign_transaction_inputs_mldsa87(&key, &mut populated, |i, _| [i as u8; 32]), 2);
        let original = SerializableTransaction::from_signable_transaction(&populated).unwrap();
        let read = |data: &SerializableTransaction| {
            let json = data.serialize_to_json().unwrap();
            Backup::read(id, &json, &format!("{:x}", Sha256::digest(json.as_bytes())), network)
        };
        let owns = |_: TransactionOutpoint, from: &Address, _: &UtxoEntry, legacy: bool| *from == owner && !legacy;
        assert!(Backup::read(id, &original.serialize_to_json().unwrap(), &"0".repeat(64), network).is_err());
        let mut bad = original.clone();
        bad.outputs.swap(0, 1);
        assert!(read(&bad).is_err());
        let mut bad = original.clone();
        bad.inputs.swap(0, 1);
        assert!(read(&bad).is_err());
        let mut bad = original.clone();
        bad.inputs[1].utxo.amount = "601".into();
        assert!(state.recover(read(&bad)?, network, owns).is_err());
        let mut bad = original.clone();
        bad.inputs[1].signature_script[10] ^= 1;
        assert!(state.recover(read(&bad)?, network, owns).is_err());
        let mut bad = original.clone();
        bad.mass = "124".into();
        assert!(state.recover(read(&bad)?, network, owns).is_err());
        assert!(state.recover(read(&original)?, network, |point, _, _, _| point.index == 0).is_err());
        assert_eq!(store::encode(&state)?, initial);

        state.rows[0].phase = Phase::Signing { fee: 51 };
        assert!(state.recover(read(&original)?, network, |_, _, _, _| true).is_err());
        state.rows[0].phase = Phase::Signing { fee: 50 };
        assert!(state.recover(read(&original)?, network, owns).is_err());
        assert!(state.recover(read(&original)?, network, |_, _, _, legacy| legacy)?);

        let mut state = store::decode(&initial, network)?;
        assert!(state.recover(read(&original)?, network, owns)?);
        state.revision += 1;
        let saved = store::encode(&state)?;
        let mut loaded = store::decode(&saved, network)?;
        assert!(!loaded.recover(read(&original)?, network, owns)?);
        assert!(loaded.recover(read(&bad)?, network, owns).is_err());
        assert_eq!(store::encode(&loaded)?, saved);
        assert!(loaded.check_genesis(h(4)).is_err());
        assert_eq!(loaded.rows[0].original, populated.tx);
        let status: serde_json::Value = serde_json::from_str(&loaded.rows[0].status(&loaded, Some("selectedHistoryPending"))?).unwrap();
        assert_eq!(status["dispatch"], "dispatchUnknown");
        assert_eq!(status["firstDispatchReviewable"], false);
        assert_eq!(status["localRecovery"]["feeSompi"], "50");
        assert!(status["selectedBlock"].is_null());
        let page = GetVirtualChainFromBlockResponse::new(vec![], vec![h(5)], vec![
            RpcAcceptedTransactionIds { accepting_block_hash: h(5), accepted_transaction_ids: vec![id] },
        ]);
        loaded.apply(page, 55, h(5), &mut HashSet::new())?;
        assert_eq!(loaded.acceptance(id), Some(Some((h(5), 55))));
        let removed = GetVirtualChainFromBlockResponse::new(vec![h(5)], vec![], vec![]);
        loaded.apply(removed, 55, h(2), &mut HashSet::new())?;
        assert_eq!(loaded.rows[0].revoked, Some(h(5)));
        assert_eq!(loaded.points().count(), 2);
        let status: serde_json::Value = serde_json::from_str(&loaded.rows[0].status(&loaded, None)?).unwrap();
        assert_eq!(status["resumeCondition"], "awaitSelectedOriginalWithoutResending");
        assert_eq!(status["firstDispatchReviewable"], false);
        assert!(!loaded.recover(read(&original)?, network, owns)?);
        assert_eq!(loaded.rows[0].revoked, Some(h(5)));
        Ok(())
    }
}
