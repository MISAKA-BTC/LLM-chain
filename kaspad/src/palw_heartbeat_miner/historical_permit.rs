//! Private heartbeat constraints only. A legacy reader requires a top-level
//! `sink`, so it cannot downgrade the new wire form even if it ignores unknown keys.

use kaspa_consensus_core::{
    BlockHash, TransactionHash, TransactionId, evm::EvmExecutionPayload, hashing::tx::hash,
    palw_tb1::common_keys, subnets::SUBNETWORK_ID_PALW_LIFECYCLE, tx::Transaction,
};

// An untagged struct variant accepts named fields only, including inside the
// array. A positional pair must never stand in for an exact signed record.
#[derive(Debug, serde::Deserialize)]
#[serde(untagged, deny_unknown_fields, rename_all_fields = "camelCase")]
enum RoleKeyWire {
    Exact { transaction_id: TransactionId, signed_hash: TransactionHash },
}

#[derive(Debug, serde::Deserialize)]
#[serde(untagged, deny_unknown_fields, rename_all_fields = "camelCase")]
enum PermitWire {
    RoleKeyChoice {
        role_key_choice_sink: BlockHash,
        daa: u64,
        role_keys: Vec<RoleKeyWire>,
    },
    // Distinct key so even an old untagged reader cannot treat a cancellable
    // empty pass as an unconditional or legacy coinbase-only authorization.
    RevocableCoinbaseOnly {
        revocable_coinbase_only_sink: BlockHash,
        daa: u64,
    },
    CoinbaseOnly {
        coinbase_only_sink: BlockHash,
        daa: u64,
    },
    Ordinary {
        sink: BlockHash,
        daa: u64,
        transaction_id: Option<TransactionId>,
        #[serde(default)]
        require_local_paid_packet: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(try_from = "PermitWire")]
pub(super) struct HistoricalHeartbeatPermit {
    pub(super) sink: BlockHash,
    pub(super) daa: u64,
    pub(super) transaction_id: Option<TransactionId>,
    pub(super) require_local_paid_packet: bool,
    pub(super) coinbase_only: bool,
    revocable: bool,
    role_keys: Vec<(TransactionId, TransactionHash)>,
}

impl TryFrom<PermitWire> for HistoricalHeartbeatPermit {
    type Error = &'static str;

    fn try_from(value: PermitWire) -> Result<Self, Self::Error> {
        let empty = |sink, daa| Self {
            sink, daa, transaction_id: None, require_local_paid_packet: false,
            coinbase_only: false, revocable: false, role_keys: Vec::new(),
        };
        Ok(match value {
            PermitWire::RoleKeyChoice { role_key_choice_sink, daa, role_keys } => {
                if !(2..=4).contains(&role_keys.len()) {
                    return Err("expected two to four signed ROLE keys");
                }
                let mut permit = empty(role_key_choice_sink, daa);
                for RoleKeyWire::Exact { transaction_id, signed_hash } in role_keys {
                    if permit.role_keys.last().is_some_and(|(id, _)| *id >= transaction_id)
                        || permit.role_keys.iter().any(|(_, digest)| *digest == signed_hash)
                    {
                        return Err("ROLE key choices require increasing transaction IDs and distinct signed hashes");
                    }
                    permit.role_keys.push((transaction_id, signed_hash));
                }
                permit
            }
            PermitWire::RevocableCoinbaseOnly { revocable_coinbase_only_sink, daa } => Self {
                coinbase_only: true, revocable: true, ..empty(revocable_coinbase_only_sink, daa)
            },
            PermitWire::CoinbaseOnly { coinbase_only_sink, daa } => Self {
                coinbase_only: true, ..empty(coinbase_only_sink, daa)
            },
            PermitWire::Ordinary { sink, daa, transaction_id, require_local_paid_packet } => Self {
                transaction_id, require_local_paid_packet, ..empty(sink, daa)
            },
        })
    }
}

impl HistoricalHeartbeatPermit {
    pub(super) fn role_key_choice(&self) -> bool {
        !self.role_keys.is_empty()
    }

    pub(super) fn filters_transactions(&self) -> bool {
        self.transaction_id.is_some() || self.role_key_choice()
    }

    pub(super) fn allows_template(
        &self, paid_devnet: bool, selected: BlockHash, daa: u64,
        parents: &[BlockHash], transactions: &[Transaction], evm: &EvmExecutionPayload,
    ) -> bool {
        if !self.role_key_choice() {
            return self.allows_body(parents, transactions, evm);
        }
        let [coinbase, key] = transactions else { return false };
        paid_devnet && selected == self.sink && daa == self.daa && parents == [self.sink]
            && coinbase.is_coinbase() && coinbase.inputs.is_empty()
            && evm == &EvmExecutionPayload::default()
            && key.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE
            && key.payload.len() == common_keys::PAYLOAD_LEN && key.payload.starts_with(common_keys::TAG)
            && key.id_is_current() && self.role_keys.contains(&(key.id(), hash(key)))
    }

    /// The sole writer that creates this parent-specific record wins. An empty
    /// pass already past the final permit read cannot race a later cancellation
    /// through to the submission journal. Retain partial records on failure.
    pub(super) fn claim_empty_child(&self, path: &std::path::Path, child: [u8; 64]) -> std::io::Result<bool> {
        use std::{fs, io::{ErrorKind, Write}};
        if !self.revocable {
            return Ok(true);
        }
        let record = path.with_extension(format!("empty-{}", self.sink));
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = match options.open(&record) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::AlreadyExists => return Ok(false),
            Err(e) => return Err(e),
        };
        file.write_all(&child)?;
        file.sync_all()?;
        #[cfg(unix)]
        fs::File::open(record.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(std::path::Path::new(".")))?.sync_all()?;
        Ok(true)
    }

    fn allows_body(&self, parents: &[BlockHash], transactions: &[Transaction], evm: &EvmExecutionPayload) -> bool {
        !self.coinbase_only
            || (parents == [self.sink]
                && matches!(transactions, [tx] if tx.is_coinbase() && tx.inputs.is_empty())
                && evm.transactions.is_empty()
                && evm.system_ops.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        constants::TX_VERSION,
        evm::{DepositClaim, EvmSystemOp},
        subnets::{SUBNETWORK_ID_COINBASE, SUBNETWORK_ID_NATIVE},
        tx::{TransactionInput, TransactionOutpoint},
    };
    use serde_json::{Value, json};

    fn strict_wire() -> Value {
        json!({"coinbaseOnlySink": BlockHash::default(), "daa": 2853})
    }

    fn strict_permit() -> HistoricalHeartbeatPermit {
        serde_json::from_value(strict_wire()).unwrap()
    }

    fn key_tx(index: u32) -> Transaction {
        let input = TransactionInput::new(TransactionOutpoint::new(TransactionId::default(), index), vec![7], 0, 1);
        let mut payload = vec![0; common_keys::PAYLOAD_LEN];
        payload[..8].copy_from_slice(common_keys::TAG);
        Transaction::new(TX_VERSION, vec![input], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload)
    }

    fn choice_wire(keys: &[Transaction]) -> Value {
        let mut keys: Vec<_> = keys.iter().map(|tx| json!({"transactionId":tx.id(),"signedHash":hash(tx)})).collect();
        keys.sort_by(|a, b| a["transactionId"].as_str().cmp(&b["transactionId"].as_str()));
        json!({"roleKeyChoiceSink":BlockHash::from_bytes([8; 64]),"daa":17,"roleKeys":keys})
    }

    #[test]
    fn role_key_choices_require_two_to_four_distinct_sorted_exact_records() {
        let keys: Vec<_> = (0..5).map(key_tx).collect();
        let parse = serde_json::from_value::<HistoricalHeartbeatPermit>;
        for count in 0..=5 {
            assert_eq!(parse(choice_wire(&keys[..count])).is_ok(), (2..=4).contains(&count));
        }
        let wire = choice_wire(&keys[..2]);
        for field in ["sink", "coinbaseOnlySink", "revocableCoinbaseOnlySink", "transactionId", "requireLocalPaidPacket", "extra"] {
            let mut bad = wire.clone();
            bad[field] = Value::Null;
            assert!(parse(bad).is_err(), "{field}");
        }
        for field in ["roleKeyChoiceSink", "daa", "roleKeys"] {
            let mut bad = wire.clone();
            bad.as_object_mut().unwrap().remove(field);
            assert!(parse(bad).is_err(), "{field}");
        }
        let mut reversed = wire.clone();
        reversed["roleKeys"].as_array_mut().unwrap().reverse();
        assert!(parse(reversed).is_err());
        for field in ["transactionId", "signedHash"] {
            for invalid in [Value::Null, json!("01"), json!("z".repeat(128)), wire["roleKeys"][0][field].clone()] {
                let mut bad = wire.clone();
                bad["roleKeys"][1][field] = invalid;
                assert!(parse(bad).is_err(), "{field}");
            }
        }
        let entry = &wire["roleKeys"][0];
        for bad_entry in [json!({}), json!([entry["transactionId"],entry["signedHash"]]), json!({
            "transactionId": entry["transactionId"], "signedHash": entry["signedHash"], "extra": false
        })] {
            let mut bad = wire.clone();
            bad["roleKeys"][0] = bad_entry;
            assert!(parse(bad).is_err());
        }
        let mut duplicate = serde_json::to_string(&wire).unwrap();
        duplicate.insert_str(1, r#""daa":17,"#);
        assert!(serde_json::from_str::<HistoricalHeartbeatPermit>(&duplicate).is_err());
    }

    #[test]
    fn choice_rechecks_parent_clock_full_transaction_and_exclusive_body() {
        let keys = [key_tx(1), key_tx(2), key_tx(3), key_tx(4)];
        let permit: HistoricalHeartbeatPermit = serde_json::from_value(choice_wire(&keys)).unwrap();
        let coinbase = Transaction::new(TX_VERSION, vec![], vec![], 0, SUBNETWORK_ID_COINBASE, 0, vec![]);
        let sink = permit.sink;
        let other = BlockHash::from_bytes([9; 64]);
        let evm = EvmExecutionPayload::default();
        let check = |p: &HistoricalHeartbeatPermit, body: &[Transaction]| p.allows_template(true, sink, 17, &[sink], body, &evm);
        for key in &keys {
            assert!(check(&permit, &[coinbase.clone(), key.clone()]));
        }
        let body = [coinbase.clone(), keys[0].clone()];
        assert!(!permit.allows_template(false, sink, 17, &[sink], &body, &evm));
        assert!(!permit.allows_template(true, other, 17, &[sink], &body, &evm));
        assert!(!permit.allows_template(true, sink, 18, &[sink], &body, &evm));
        for parents in [vec![], vec![other], vec![sink, other]] {
            assert!(!permit.allows_template(true, sink, 17, &parents, &body, &evm));
        }
        assert!(!check(&permit, &body[..1]));
        assert!(!check(&permit, &[keys[0].clone(), coinbase.clone()]));
        assert!(!check(&permit, &[coinbase.clone(), keys[0].clone(), keys[1].clone()]));
        assert!(!check(&permit, &[coinbase.clone(), key_tx(5)]));
        for payload in [
            EvmExecutionPayload { transactions: vec![vec![1]], ..evm.clone() },
            EvmExecutionPayload { extra_data: vec![1], ..evm.clone() },
            EvmExecutionPayload { system_ops: vec![EvmSystemOp::DepositClaim(DepositClaim {
                deposit_outpoint: TransactionOutpoint::new(TransactionId::default(), 0),
                evm_address: Default::default(), amount_sompi: 1, claim_tip_sompi: 0,
            })], ..evm.clone() },
        ] {
            assert!(!permit.allows_template(true, sink, 17, &[sink], &body, &payload));
        }
        let mut resigned = keys[0].clone();
        resigned.inputs[0].signature_script[0] ^= 1;
        resigned.finalize();
        assert_eq!(resigned.id(), keys[0].id());
        assert!(!check(&permit, &[coinbase.clone(), resigned]));
        let changed_mass = keys[0].clone();
        changed_mass.set_mass(1);
        assert!(!check(&permit, &[coinbase.clone(), changed_mass]));
        for mut wrong in [key_tx(6), key_tx(7), key_tx(8)] {
            match wrong.inputs[0].previous_outpoint.index {
                6 => wrong.payload[..8].copy_from_slice(common_keys::SPLIT_TAG),
                7 => wrong.subnetwork_id = SUBNETWORK_ID_NATIVE,
                _ => wrong.payload.truncate(8),
            }
            wrong.finalize();
            let exact = serde_json::from_value(choice_wire(&[wrong.clone(), keys[0].clone()])).unwrap();
            assert!(!check(&exact, &[coinbase.clone(), wrong]));
        }
    }

    #[test]
    fn between_parent_permits_only_the_initial_poll_can_wait() {
        use super::super::{poll_historical_heartbeat_permit as poll, read_historical_heartbeat_permit as read};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("permit.json");
        assert!(poll(&path).unwrap().is_none());
        assert!(read(&path).is_err());
        assert!(poll(dir.path()).is_err());
        for bad in [vec![], b"{".to_vec(), vec![b' '; 2049]] {
            std::fs::write(&path, bad).unwrap();
            assert!(poll(&path).is_err());
        }
        let keys = [key_tx(1), key_tx(2)];
        std::fs::write(&path, serde_json::to_vec(&choice_wire(&keys)).unwrap()).unwrap();
        let original = poll(&path).unwrap().unwrap();
        assert_eq!(read(&path).unwrap(), original);
        std::fs::remove_file(&path).unwrap();
        assert!(poll(&path).unwrap().is_none());
        assert!(read(&path).is_err());
        let next = [key_tx(3), key_tx(4)];
        std::fs::write(&path, serde_json::to_vec(&choice_wire(&next)).unwrap()).unwrap();
        assert_ne!(poll(&path).unwrap().unwrap(), original);
    }

    #[test]
    fn four_key_permit_fits_the_private_reader_and_rewrites_invalidate_the_solution() {
        use super::super::read_historical_heartbeat_permit as read;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("permit.json");
        let keys = [key_tx(1), key_tx(2), key_tx(3), key_tx(4)];
        let write = |wire: Value, size| {
            let mut bytes = serde_json::to_vec(&wire).unwrap();
            bytes.resize(size, b' ');
            std::fs::write(&path, bytes).unwrap();
        };
        let wire = choice_wire(&keys);
        let len = serde_json::to_vec(&wire).unwrap().len();
        assert!(len > 1024 && len < 2048);
        write(wire.clone(), len);
        let permit = read(&path).unwrap();
        assert!(permit.filters_transactions() && !permit.coinbase_only && !permit.require_local_paid_packet);
        write(choice_wire(&keys[..3]), 1024 + 256);
        assert_ne!(read(&path).unwrap(), permit);
        write(wire.clone(), 2048);
        assert_eq!(read(&path).unwrap(), permit);
        write(wire, 2049);
        assert!(read(&path).is_err());
        write(strict_wire(), 1025);
        assert!(read(&path).is_err());
    }

    #[test]
    fn revocable_empty_pass_is_exclusive_with_controller_cancellation() {
        use std::fs;
        let dir = std::env::temp_dir().join(format!("tb1-cancel-empty-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("heartbeat-permit.json");
        let parent = BlockHash::from_bytes([9; 64]);
        let wire = json!({"revocableCoinbaseOnlySink":parent,"daa":1});
        let permit: HistoricalHeartbeatPermit = serde_json::from_value(wire.clone()).unwrap();
        assert!(permit.coinbase_only && permit.revocable && permit.transaction_id.is_none());
        for name in ["sink", "transactionId", "coinbaseOnlySink", "requireLocalPaidPacket"] {
            let mut mixed = wire.clone();
            mixed[name] = if name == "requireLocalPaidPacket" { json!(false) } else { json!(parent) };
            assert!(serde_json::from_value::<HistoricalHeartbeatPermit>(mixed).is_err());
        }
        let record = path.with_extension(format!("empty-{parent}"));
        fs::write(&record, b"cancel").unwrap();
        assert!(!permit.claim_empty_child(&path, [1; 64]).unwrap());
        assert_eq!(fs::read(&record).unwrap(), b"cancel");
        fs::write(&record, []).unwrap();
        assert!(!permit.claim_empty_child(&path, [1; 64]).unwrap());
        fs::remove_file(&record).unwrap();
        assert!(strict_permit().claim_empty_child(&path, [1; 64]).unwrap());
        assert!(permit.claim_empty_child(&path, [2; 64]).unwrap());
        assert!(!permit.claim_empty_child(&path, [3; 64]).unwrap());
        assert_eq!(fs::read(&record).unwrap(), [2; 64]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn old_reader_even_if_it_ignores_unknown_fields_cannot_downgrade_strict_permit() {
        #[derive(serde::Deserialize)]
        struct OldPermit {
            sink: BlockHash,
            daa: u64,
        }
        assert!(serde_json::from_value::<OldPermit>(strict_wire()).is_err());
        assert!(serde_json::from_value::<OldPermit>(choice_wire(&[key_tx(1), key_tx(2)])).is_err());
        let old: OldPermit = serde_json::from_value(json!({"sink": BlockHash::default(), "daa": 2853})).unwrap();
        assert_eq!((old.sink, old.daa), (strict_permit().sink, strict_permit().daa));
        assert!(strict_permit().coinbase_only);
    }

    #[test]
    fn ordinary_inclusion_and_paid_packet_forms_retain_their_identity() {
        let h = BlockHash::default();
        for (wire, tx, local) in [
            (json!({"sink":h,"daa":1}), None, false),
            (json!({"sink":h,"daa":1,"transactionId":h}), Some(h), false),
            (json!({"sink":h,"daa":1,"requireLocalPaidPacket":true}), None, true),
        ] {
            let actual: HistoricalHeartbeatPermit = serde_json::from_value(wire).unwrap();
            assert_eq!(
                (actual.sink, actual.daa, actual.transaction_id, actual.require_local_paid_packet, actual.coinbase_only),
                (h, 1, tx, local, false)
            );
        }
    }

    #[test]
    fn strict_permit_rejects_mixed_unknown_or_incomplete_authority() {
        for (key, val) in [
            ("sink", json!(BlockHash::default())),
            ("transactionId", json!(BlockHash::default())),
            ("requireLocalPaidPacket", json!(true)),
            ("requireLocalPaidPacket", json!(false)),
            ("unknown", json!(false)),
        ] {
            let mut value = strict_wire();
            value[key] = val;
            assert!(serde_json::from_value::<HistoricalHeartbeatPermit>(value).is_err(), "{key}");
        }
        for value in [json!({"daa":1}), json!({"coinbaseOnlySink":BlockHash::default()}), json!({"coinbaseOnlySink":true,"daa":1})] {
            assert!(serde_json::from_value::<HistoricalHeartbeatPermit>(value).is_err());
        }
    }

    #[test]
    fn coinbase_only_excludes_extra_parents_transactions_inputs_and_evm_work() {
        let permit = strict_permit();
        let coinbase = Transaction::new(TX_VERSION, vec![], vec![], 0, SUBNETWORK_ID_COINBASE, 0, vec![]);
        let ordinary = Transaction::new(TX_VERSION, vec![], vec![], 0, SUBNETWORK_ID_NATIVE, 0, vec![]);
        let inputs = vec![TransactionInput::new(TransactionOutpoint::new(TransactionId::default(), 0), vec![], 0, 0)];
        let spends = Transaction::new(TX_VERSION, inputs, vec![], 0, SUBNETWORK_ID_COINBASE, 0, vec![]);
        let parent = [permit.sink];
        let evm = EvmExecutionPayload::default();
        let body = std::slice::from_ref(&coinbase);
        assert!(permit.allows_body(&parent, body, &evm));
        assert!(!permit.allows_body(&[], body, &evm));
        assert!(!permit.allows_body(&[BlockHash::from_bytes([3; 64])], body, &evm));
        assert!(!permit.allows_body(&[permit.sink, BlockHash::from_bytes([4; 64])], body, &evm));
        assert!(!permit.allows_body(&parent, &[], &evm));
        assert!(!permit.allows_body(&parent, &[ordinary.clone()], &evm));
        assert!(!permit.allows_body(&parent, &[coinbase.clone(), ordinary], &evm));
        assert!(!permit.allows_body(&parent, &[coinbase.clone(), coinbase.clone()], &evm));
        assert!(!permit.allows_body(&parent, &[spends], &evm));
        assert!(!permit.allows_body(&parent, body, &EvmExecutionPayload { transactions: vec![vec![2]], ..evm.clone() }));
        let claim = DepositClaim {
            deposit_outpoint: TransactionOutpoint::new(TransactionId::default(), 0),
            evm_address: Default::default(),
            amount_sompi: 1,
            claim_tip_sompi: 0,
        };
        assert!(!permit.allows_body(
            &parent,
            body,
            &EvmExecutionPayload { system_ops: vec![EvmSystemOp::DepositClaim(claim)], ..evm }
        ));
    }
}
