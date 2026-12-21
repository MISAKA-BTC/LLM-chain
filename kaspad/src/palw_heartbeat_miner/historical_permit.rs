//! Private heartbeat constraints only. A legacy reader requires a top-level
//! `sink`, so it cannot downgrade the new wire form even if it ignores unknown keys.

use kaspa_consensus_core::{BlockHash, TransactionId, evm::EvmExecutionPayload, tx::Transaction};

#[derive(Debug, serde::Deserialize)]
#[serde(untagged, deny_unknown_fields, rename_all_fields = "camelCase")]
enum PermitWire {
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(from = "PermitWire")]
pub(super) struct HistoricalHeartbeatPermit {
    pub(super) sink: BlockHash,
    pub(super) daa: u64,
    pub(super) transaction_id: Option<TransactionId>,
    pub(super) require_local_paid_packet: bool,
    pub(super) coinbase_only: bool,
    revocable: bool,
}

impl From<PermitWire> for HistoricalHeartbeatPermit {
    fn from(value: PermitWire) -> Self {
        match value {
            PermitWire::RevocableCoinbaseOnly { revocable_coinbase_only_sink, daa } => Self {
                sink: revocable_coinbase_only_sink,
                daa,
                transaction_id: None,
                require_local_paid_packet: false,
                coinbase_only: true,
                revocable: true,
            },
            PermitWire::CoinbaseOnly { coinbase_only_sink, daa } => {
                Self { sink: coinbase_only_sink, daa, transaction_id: None, require_local_paid_packet: false, coinbase_only: true, revocable: false }
            }
            PermitWire::Ordinary { sink, daa, transaction_id, require_local_paid_packet } => {
                Self { sink, daa, transaction_id, require_local_paid_packet, coinbase_only: false, revocable: false }
            }
        }
    }
}

impl HistoricalHeartbeatPermit {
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

    pub(super) fn allows_body(&self, parents: &[BlockHash], transactions: &[Transaction], evm: &EvmExecutionPayload) -> bool {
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
