//! Private heartbeat constraints only. A legacy reader requires a top-level
//! `sink`, so it cannot downgrade the new wire form even if it ignores unknown keys.

use kaspa_consensus_core::{
    BlockHash, TransactionHash, TransactionId, evm::EvmExecutionPayload, hashing::tx::hash,
    coinbase::{coinbase_payload_extra_data, palw_coinbase_marker},
    palw_tb1::{common_keys, ready_carrier::{COMMON_READY_PACKET_BYTES, COMMON_READY_TAG}},
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE, tx::Transaction,
};

// An untagged struct variant accepts named fields only, including inside the
// array. A positional pair must never stand in for an exact signed record.
#[derive(Debug, serde::Deserialize)]
#[serde(untagged, deny_unknown_fields, rename_all_fields = "camelCase")]
enum SignedRowWire {
    Exact { transaction_id: TransactionId, signed_hash: TransactionHash },
}

#[derive(Debug, serde::Deserialize)]
#[serde(untagged, deny_unknown_fields, rename_all_fields = "camelCase")]
enum PermitWire {
    ReadyBatch {
        ready_batch_sink: BlockHash,
        daa: u64,
        transaction_id: TransactionId,
        ready_batch: Vec<SignedRowWire>,
    },
    RoleKeyChoice {
        role_key_choice_sink: BlockHash,
        daa: u64,
        role_keys: Vec<SignedRowWire>,
    },
    // Distinct key so even an old untagged reader cannot treat a cancellable
    // empty pass as an unconditional or legacy coinbase-only authorization.
    RevocableCoinbaseOnly {
        revocable_coinbase_only_sink: BlockHash,
        daa: u64,
    },
    // An observation constraint, never a parent selector. A legacy reader
    // must reject this even when it tolerates unknown fields.
    MergeCoinbaseOnly {
        merge_coinbase_only_sink: BlockHash,
        other_parent: BlockHash,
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
    merge_parent: Option<BlockHash>,
    revocable: bool,
    role_keys: Vec<(TransactionId, TransactionHash)>,
    ready_batch: Vec<(TransactionId, TransactionHash)>,
}

impl TryFrom<PermitWire> for HistoricalHeartbeatPermit {
    type Error = &'static str;

    fn try_from(value: PermitWire) -> Result<Self, Self::Error> {
        let empty = |sink, daa| Self {
            sink, daa, transaction_id: None, require_local_paid_packet: false,
            coinbase_only: false, merge_parent: None, revocable: false, role_keys: Vec::new(), ready_batch: Vec::new(),
        };
        Ok(match value {
            PermitWire::ReadyBatch { ready_batch_sink, daa, transaction_id, ready_batch } => {
                if !(1..=16).contains(&ready_batch.len()) {
                    return Err("expected one to sixteen signed Ready rows");
                }
                let mut permit = empty(ready_batch_sink, daa);
                permit.ready_batch = signed_rows(ready_batch)?;
                if !permit.ready_batch.iter().any(|(id, _)| *id == transaction_id) {
                    return Err("Ready anchor missing from signed rows");
                }
                permit.transaction_id = Some(transaction_id);
                permit
            }
            PermitWire::RoleKeyChoice { role_key_choice_sink, daa, role_keys } => {
                if !(1..=4).contains(&role_keys.len()) {
                    return Err("expected one to four signed ROLE keys");
                }
                let mut permit = empty(role_key_choice_sink, daa);
                permit.role_keys = signed_rows(role_keys)?;
                permit
            }
            PermitWire::RevocableCoinbaseOnly { revocable_coinbase_only_sink, daa } => Self {
                coinbase_only: true, revocable: true, ..empty(revocable_coinbase_only_sink, daa)
            },
            PermitWire::MergeCoinbaseOnly { merge_coinbase_only_sink: sink, other_parent, daa } => {
                if sink == other_parent || sink == BlockHash::default() || other_parent == BlockHash::default() {
                    return Err("two distinct nonzero parent hashes required");
                }
                Self { coinbase_only: true, merge_parent: Some(other_parent), ..empty(sink, daa) }
            }
            PermitWire::CoinbaseOnly { coinbase_only_sink, daa } => Self {
                coinbase_only: true, ..empty(coinbase_only_sink, daa)
            },
            PermitWire::Ordinary { sink, daa, transaction_id, require_local_paid_packet } => Self {
                transaction_id, require_local_paid_packet, ..empty(sink, daa)
            },
        })
    }
}

fn signed_rows(rows: Vec<SignedRowWire>) -> Result<Vec<(TransactionId, TransactionHash)>, &'static str> {
    let mut exact = Vec::with_capacity(rows.len());
    for SignedRowWire::Exact { transaction_id, signed_hash } in rows {
        if exact.last().is_some_and(|(id, _)| *id >= transaction_id)
            || exact.iter().any(|(_, digest)| *digest == signed_hash)
        {
            return Err("expected increasing transaction IDs and distinct signed hashes");
        }
        exact.push((transaction_id, signed_hash));
    }
    Ok(exact)
}

impl HistoricalHeartbeatPermit {
    pub(super) fn ready_batch(&self) -> bool {
        !self.ready_batch.is_empty()
    }

    pub(super) fn single_use(&self) -> bool {
        self.role_key_choice() || self.ready_batch()
    }

    pub(super) fn journal_once(&self) -> bool {
        self.single_use() || self.merge_parent.is_some()
    }

    pub(super) fn matches_parents(&self, parents: &[BlockHash]) -> bool {
        match self.merge_parent {
            Some(side) => parents.len() == 2 && parents.contains(&self.sink) && parents.contains(&side),
            None => parents == [self.sink],
        }
    }

    fn allows_ready_rows(&self, rows: &[Transaction]) -> bool {
        let Some(anchor) = self.transaction_id else { return false };
        if rows.is_empty() || rows.len() > self.ready_batch.len() {
            return false;
        }
        let mut seen = std::collections::HashSet::new();
        let mut spent = std::collections::HashSet::new();
        rows.iter().all(|tx| {
            tx.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE
                && tx.payload.len() == COMMON_READY_PACKET_BYTES && tx.payload.starts_with(COMMON_READY_TAG)
                && tx.id_is_current() && seen.insert(tx.id()) && self.ready_batch.contains(&(tx.id(), hash(tx)))
                && !tx.inputs.is_empty() && tx.inputs.iter().all(|input| {
                    !input.signature_script.is_empty() && spent.insert(input.previous_outpoint)
                })
        }) && seen.contains(&anchor) && spent.iter().all(|input| !seen.contains(&input.transaction_id))
    }

    /// Only before template construction. An unreviewed arrival may wait for
    /// the next permit. A changed witness of a reviewed ID fails the pass.
    fn select_ready(&self, rows: &[Transaction], displaced: Option<&Transaction>) -> Option<Vec<Transaction>> {
        let selected: Vec<_> = rows.iter().chain(displaced)
            .filter(|tx| self.ready_batch.iter().any(|(id, _)| *id == tx.id()))
            .cloned().collect();
        if !self.allows_ready_rows(&selected) {
            return None;
        }
        if let Some(anchor) = displaced {
            // A full template may have displaced the anchor for Mass. In
            // this case rebuild with just the approved anchor.
            return (Some(anchor.id()) == self.transaction_id).then(|| vec![anchor.clone()]);
        }
        Some(selected)
    }

    fn exact_key(&self, key: &Transaction) -> bool {
        key.subnetwork_id == SUBNETWORK_ID_PALW_LIFECYCLE
            && key.payload.len() == common_keys::PAYLOAD_LEN && key.payload.starts_with(common_keys::TAG)
            && key.id_is_current() && self.role_keys.contains(&(key.id(), hash(key)))
            && !key.inputs.is_empty() && key.inputs.iter().all(|i| !i.signature_script.is_empty())
    }

    // A late key can win the ordinary singleton slot on every retry. A
    // frozen permit cannot grow. Pick one exact original in permit order,
    // keeping all remaining keys in the pool for a new parent. Never skip
    // a changed witness or accept two versions of a reviewed ID.
    fn role_candidates<'a>(&self, rows: impl Iterator<Item = &'a Transaction>) -> Option<impl Iterator<Item = &'a Transaction>> {
        let mut available = [None; 4];
        for row in rows {
            let Some(i) = self.role_keys.iter().position(|(id, _)| *id == row.id()) else { continue };
            if !self.exact_key(row) || available.get_mut(i)?.replace(row).is_some() {
                return None;
            }
        }
        Some(available.into_iter().flatten())
    }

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
        if self.merge_parent.is_some() {
            // Inspect the unchanged native template. Do not rebuild, filter
            // transactions, inject a parent, or displace an existing duty.
            return paid_devnet && selected == self.sink && daa == self.daa
                && self.allows_body(parents, transactions, evm)
                && evm == &EvmExecutionPayload::default()
                && coinbase_payload_extra_data(&transactions[0].payload).is_some_and(|extra| palw_coinbase_marker(extra).is_none());
        }
        if !self.single_use() {
            return self.allows_body(parents, transactions, evm);
        }
        let Some((coinbase, rows)) = transactions.split_first() else { return false };
        if !paid_devnet || selected != self.sink || daa != self.daa || parents != [self.sink]
            || !coinbase.is_coinbase() || !coinbase.inputs.is_empty() || evm != &EvmExecutionPayload::default()
        {
            return false;
        }
        if self.ready_batch() {
            return self.allows_ready_rows(rows);
        }
        let [key] = rows else { return false };
        // A marker can dispatch an unrelated transition instead of
        // CommonDutyKeys. Do not mine a key that cannot be applied.
        coinbase_payload_extra_data(&coinbase.payload).and_then(palw_coinbase_marker).is_none() && self.exact_key(key)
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
            || (self.matches_parents(parents)
                && matches!(transactions, [tx] if tx.is_coinbase() && tx.inputs.is_empty())
                && evm.transactions.is_empty()
                && evm.system_ops.is_empty())
    }
}

impl super::PalwHeartbeatMinerService {
    /// Reuse the uncached native builder and its full Mass and body checks.
    /// The returned template is adapted and must pass allows_template before
    /// mining, before journaling and after the final transaction ID refresh.
    pub(super) async fn rebuild_permitted_heartbeat(
        &self,
        session: &kaspa_consensusmanager::ConsensusProxy,
        ordinary: &kaspa_consensus_core::block::BlockTemplate,
        miner_data: kaspa_consensus_core::coinbase::MinerData,
        permit: &HistoricalHeartbeatPermit,
    ) -> Result<Option<(kaspa_consensus_core::block::BlockTemplate, u64)>, String> {
        use kaspa_mining::model::tx_query::TransactionQuery;
        let Some((coinbase, rows)) = ordinary.block.transactions.split_first() else { return Ok(None) };
        if !self.flow_context.config.params.is_paid_devnet()
            || ordinary.selected_parent_hash != permit.sink || ordinary.block.header.daa_score != permit.daa
            || ordinary.block.header.direct_parents() != [permit.sink]
            || ordinary.block.evm_payload != EvmExecutionPayload::default()
            || !coinbase.is_coinbase() || !coinbase.inputs.is_empty()
        {
            return Ok(None);
        }
        if permit.role_key_choice() {
            if coinbase_payload_extra_data(&coinbase.payload).and_then(palw_coinbase_marker).is_some() {
                return Ok(None);
            }
            // This isolated trial has no ordinary traffic. Do not displace
            // any unrelated obligation, in particular a Court or Ready row.
            if rows.iter().any(|tx| tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE
                || tx.payload.len() != common_keys::PAYLOAD_LEN || !tx.payload.starts_with(common_keys::TAG))
            {
                return Ok(None);
            }
            let mut displaced = Vec::with_capacity(permit.role_keys.len());
            for &(id, _) in &permit.role_keys {
                if !rows.iter().any(|tx| tx.id() == id)
                    && let Some(row) = self.mining_manager.clone().get_transaction(id, TransactionQuery::TransactionsOnly).await
                {
                    if row.tx.id() != id { return Ok(None); }
                    displaced.push(row.tx);
                }
            }
            let Some(candidates) = permit.role_candidates(rows.iter().chain(displaced.iter().map(|tx| tx.as_ref()))) else {
                return Ok(None);
            };
            for key in candidates {
                // The native builder may omit an ineligible singleton.
                // Only try the next reviewed original on this same parent.
                if session.async_get_sink().await != permit.sink || session.get_virtual_daa_score() != permit.daa {
                    return Ok(None);
                }
                kaspa_core::debug!(
                    "[palw-heartbeat-miner] rebuilding isolated ROLE parent={} daa={} ordinary={:?} permitted={} pooled={} candidate={}",
                    permit.sink, permit.daa, rows.iter().map(|tx| tx.id()).collect::<Vec<_>>(),
                    permit.role_keys.len(), displaced.len(), key.id(),
                );
                if let Some(candidate) = self.checked_local_template(session, ordinary, miner_data.clone(), vec![key.clone()], None).await? {
                    return Ok(Some(candidate));
                }
            }
            return Ok(None);
        }
        let Some(anchor) = permit.transaction_id else { return Ok(None) };
        let displaced = if rows.iter().any(|tx| tx.id() == anchor) {
            None
        } else {
            // If the ordinary template filled up, only consider the exact
            // approved anchor from the transaction pool, never an orphan.
            self.mining_manager.clone().get_transaction(anchor, TransactionQuery::TransactionsOnly).await.map(|row| row.tx)
        };
        let Some(selected) = permit.select_ready(rows, displaced.as_deref()) else { return Ok(None) };
        self.checked_local_template(session, ordinary, miner_data, selected, None).await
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

    fn ready_tx(index: u32) -> Transaction {
        let mut tx = key_tx(index);
        tx.payload.resize(COMMON_READY_PACKET_BYTES, 0);
        tx.payload[..8].copy_from_slice(COMMON_READY_TAG);
        tx.payload[8..12].copy_from_slice(&64u32.to_be_bytes());
        tx.finalize();
        tx
    }

    fn ready_wire(rows: &[Transaction], anchor: TransactionId) -> Value {
        let sorted = choice_wire(rows);
        json!({"readyBatchSink":sorted["roleKeyChoiceSink"], "daa":17,
            "transactionId":anchor, "readyBatch":sorted["roleKeys"]})
    }

    #[test]
    fn ready_batch_requires_one_to_sixteen_sorted_exact_rows_and_an_anchor() {
        let rows: Vec<_> = (0..17).map(ready_tx).collect();
        let parse = serde_json::from_value::<HistoricalHeartbeatPermit>;
        for count in 0..=17 {
            assert_eq!(parse(ready_wire(&rows[..count], rows[0].id())).is_ok(), (1..=16).contains(&count));
        }
        assert!(parse(ready_wire(&rows[1..], rows[0].id())).is_err());
        let wire = ready_wire(&rows[..2], rows[0].id());
        for field in ["sink", "coinbaseOnlySink", "roleKeyChoiceSink", "roleKeys", "requireLocalPaidPacket", "extra"] {
            let mut bad = wire.clone();
            bad[field] = Value::Null;
            assert!(parse(bad).is_err(), "{field}");
        }
        for field in ["readyBatchSink", "daa", "transactionId", "readyBatch"] {
            let mut bad = wire.clone();
            bad.as_object_mut().unwrap().remove(field);
            assert!(parse(bad).is_err(), "{field}");
        }
        let mut reversed = wire.clone();
        reversed["readyBatch"].as_array_mut().unwrap().reverse();
        assert!(parse(reversed).is_err());
        for field in ["transactionId", "signedHash"] {
            for invalid in [Value::Null, json!("00"), wire["readyBatch"][0][field].clone()] {
                let mut bad = wire.clone();
                bad["readyBatch"][1][field] = invalid;
                assert!(parse(bad).is_err(), "{field}");
            }
        }
        let row = &wire["readyBatch"][0];
        for bad_row in [json!({}), json!([row["transactionId"], row["signedHash"]]), json!({
            "transactionId":row["transactionId"], "signedHash":row["signedHash"], "extra":true
        })] {
            let mut bad = wire.clone();
            bad["readyBatch"][0] = bad_row;
            assert!(parse(bad).is_err());
        }
        let mut duplicate = serde_json::to_string(&wire).unwrap();
        duplicate.insert_str(1, r#""daa":17,"#);
        assert!(serde_json::from_str::<HistoricalHeartbeatPermit>(&duplicate).is_err());
    }

    #[test]
    fn ready_batch_has_a_separate_reader_limit_and_pins_all_rows() {
        use super::super::read_historical_heartbeat_permit as read;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("permit.json");
        let rows: Vec<_> = (0..16).map(ready_tx).collect();
        let wire = ready_wire(&rows, rows[1].id());
        let mut bytes = serde_json::to_vec(&wire).unwrap();
        assert!(bytes.len() > 2048 && bytes.len() < 6144);
        bytes.resize(6144, b' ');
        std::fs::write(&path, &bytes).unwrap();
        let p = read(&path).unwrap();
        assert!(p.ready_batch() && p.single_use() && p.filters_transactions());
        assert!(!p.role_key_choice() && !p.coinbase_only && !p.require_local_paid_packet);
        assert!(p.allows_ready_rows(&rows));
        bytes.push(b' ');
        std::fs::write(&path, bytes).unwrap();
        assert!(read(&path).is_err());
        for changed in [ready_wire(&rows, rows[0].id()), ready_wire(&rows[..15], rows[1].id())] {
            std::fs::write(&path, serde_json::to_vec(&changed).unwrap()).unwrap();
            assert_ne!(read(&path).unwrap(), p);
        }
    }

    #[test]
    fn ready_selection_excludes_late_arrivals_but_final_check_never_filters_the_body() {
        let mut rows: Vec<_> = (0..8).map(ready_tx).collect();
        let p: HistoricalHeartbeatPermit = serde_json::from_value(ready_wire(&rows[..7], rows[2].id())).unwrap();
        let coinbase = Transaction::new(TX_VERSION, vec![], vec![], 0, SUBNETWORK_ID_COINBASE, 0, vec![]);
        let evm = EvmExecutionPayload::default();
        let check = |body: &[Transaction]| p.allows_template(true, p.sink, 17, &[p.sink], body, &evm);
        rows.swap(0, 7);
        let selected = p.select_ready(&rows, None).unwrap();
        assert_eq!(selected.iter().map(hash).collect::<Vec<_>>(), rows[1..].iter().map(hash).collect::<Vec<_>>());
        assert_eq!(rows.len(), 8);
        let mut body = vec![coinbase.clone()];
        body.extend_from_slice(&rows);
        assert!(!check(&body));
        body.remove(1);
        assert!(check(&body));
        assert!(!check(&body[..1]));
        let anchor = &rows[2];
        assert!(check(&[coinbase.clone(), anchor.clone()]));
        assert!(!check(&[coinbase.clone(), rows[1].clone()]));
        assert!(!check(&[coinbase.clone(), anchor.clone(), anchor.clone()]));
        assert!(!check(&[coinbase.clone(), anchor.clone(), rows[0].clone()]));
        assert!(!check(&[coinbase.clone(), anchor.clone(), key_tx(21)]));
        assert!(!check(&[anchor.clone(), coinbase]));
        assert!(p.select_ready(&rows[..2], None).is_none());
        let displaced = p.select_ready(&rows[..2], Some(anchor)).unwrap();
        assert_eq!(displaced.len(), 1);
        assert_eq!(hash(&displaced[0]), hash(anchor));
        let mut resigned = anchor.clone();
        resigned.inputs[0].signature_script[0] ^= 1;
        resigned.finalize();
        assert_eq!(resigned.id(), anchor.id());
        assert!(p.select_ready(&rows[..2], Some(&resigned)).is_none());
        body[2] = resigned;
        assert!(!check(&body));
        assert!(p.select_ready(&body[1..], None).is_none());
        body[2] = anchor.clone();
        body[2].set_mass(1);
        assert!(!check(&body));
    }

    #[test]
    fn ready_batch_checks_parent_clock_network_payload_and_spent_inputs() {
        let row = ready_tx(1);
        let coinbase = Transaction::new(TX_VERSION, vec![], vec![], 0, SUBNETWORK_ID_COINBASE, 0, vec![]);
        let body = [coinbase, row.clone()];
        let p: HistoricalHeartbeatPermit = serde_json::from_value(ready_wire(&body[1..], row.id())).unwrap();
        let sink = p.sink;
        let other = BlockHash::from_bytes([9; 64]);
        let evm = EvmExecutionPayload::default();
        assert!(p.allows_template(true, sink, 17, &[sink], &body, &evm));
        assert!(!p.allows_template(false, sink, 17, &[sink], &body, &evm));
        assert!(!p.allows_template(true, other, 17, &[sink], &body, &evm));
        assert!(!p.allows_template(true, sink, 18, &[sink], &body, &evm));
        for parents in [vec![], vec![other], vec![sink, other]] {
            assert!(!p.allows_template(true, sink, 17, &parents, &body, &evm));
        }
        for payload in [
            EvmExecutionPayload { transactions: vec![vec![1]], ..evm.clone() },
            EvmExecutionPayload { extra_data: vec![1], ..evm.clone() },
        ] {
            assert!(!p.allows_template(true, sink, 17, &[sink], &body, &payload));
        }
        for case in 0..6 {
            let mut wrong = ready_tx(2);
            match case {
                0 => wrong.payload[..8].copy_from_slice(b"TB1RDY02"),
                1 => wrong.payload.truncate(8),
                2 => wrong.subnetwork_id = SUBNETWORK_ID_NATIVE,
                3 => wrong.inputs[0].signature_script.clear(),
                4 => {
                    wrong.inputs[0].previous_outpoint = row.inputs[0].previous_outpoint;
                    wrong.payload[32] ^= 1;
                }
                _ => wrong.inputs[0].previous_outpoint.transaction_id = row.id(),
            }
            wrong.finalize();
            let rows = [row.clone(), wrong];
            let exact: HistoricalHeartbeatPermit = serde_json::from_value(ready_wire(&rows, row.id())).unwrap();
            assert!(!exact.allows_ready_rows(&rows));
        }
    }

    #[test]
    fn role_key_choices_require_one_to_four_distinct_sorted_exact_records() {
        let keys: Vec<_> = (0..5).map(key_tx).collect();
        let parse = serde_json::from_value::<HistoricalHeartbeatPermit>;
        for count in 0..=5 {
            assert_eq!(parse(choice_wire(&keys[..count])).is_ok(), (1..=4).contains(&count));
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
    fn late_role_winner_cannot_starve_a_frozen_permit_or_become_its_child() {
        let keys = [key_tx(1), key_tx(2), key_tx(3), key_tx(4)];
        for count in 1..=4 {
            let permit: HistoricalHeartbeatPermit = serde_json::from_value(choice_wire(&keys[..count])).unwrap();
            let expected = permit.role_keys[0].0;
            assert!(permit.role_candidates(keys[count..].iter()).unwrap().next().is_none());
            for shift in 0..4 {
                let mut observed = keys.clone();
                observed.rotate_left(shift);
                let mut candidates = permit.role_candidates(observed.iter()).unwrap();
                let chosen = candidates.next().unwrap();
                assert!(candidates.map(|tx| tx.id()).eq(permit.role_keys.iter().skip(1).map(|row| row.0)));
                assert_eq!(chosen.id(), expected);
                assert!(permit.exact_key(chosen));
                assert_eq!(permit.role_candidates(observed.iter().rev()).unwrap().next().unwrap().id(), expected);
            }
        }
    }

    #[test]
    fn no_role_fallback_across_signed_hash_changes_duplicates_or_missing_signatures() {
        let keys = [key_tx(1), key_tx(2)];
        let permit: HistoricalHeartbeatPermit = serde_json::from_value(choice_wire(&keys)).unwrap();
        assert!(permit.role_candidates(keys.iter().chain([&keys[0]])).is_none());
        let mut changed = keys.clone();
        changed[1].inputs[0].signature_script[0] ^= 1;
        changed[1].finalize();
        assert_eq!(changed[1].id(), keys[1].id());
        assert!(permit.role_candidates(changed.iter()).is_none());
        changed[1].inputs[0].signature_script.clear();
        changed[1].finalize();
        let empty: HistoricalHeartbeatPermit = serde_json::from_value(choice_wire(&changed)).unwrap();
        assert!(empty.role_candidates(changed.iter()).is_none());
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
        let mut marked = coinbase.clone();
        marked.payload = vec![0; kaspa_consensus_core::coinbase::COINBASE_PAYLOAD_FIXED_PREFIX_LEN + 64];
        marked.finalize();
        assert!(!check(&permit, &[marked, keys[0].clone()]));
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
        assert!(serde_json::from_value::<OldPermit>(ready_wire(&[ready_tx(1)], ready_tx(1).id())).is_err());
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
    fn exact_merge_observes_only_the_native_two_parent_coinbase() {
        let sink = BlockHash::from_u64_word(10);
        let side = BlockHash::from_u64_word(11);
        let other = BlockHash::from_u64_word(12);
        let wire = json!({"mergeCoinbaseOnlySink":sink,"otherParent":side,"daa":91});
        let permit: HistoricalHeartbeatPermit = serde_json::from_value(wire.clone()).unwrap();
        assert!(permit.coinbase_only && permit.journal_once() && !permit.single_use() && !permit.filters_transactions());
        let mut tx = Transaction::new(TX_VERSION, vec![], vec![], 0, SUBNETWORK_ID_COINBASE, 0, vec![]);
        let evm = EvmExecutionPayload::default();
        for n in [0, kaspa_consensus_core::coinbase::COINBASE_PAYLOAD_FIXED_PREFIX_LEN + 64] {
            tx.payload = vec![0; n];
            assert!(!permit.allows_template(true, sink, 91, &[side, sink], std::slice::from_ref(&tx), &evm));
        }
        tx.payload = vec![0; kaspa_consensus_core::coinbase::COINBASE_PAYLOAD_FIXED_PREFIX_LEN];
        let body = std::slice::from_ref(&tx);
        for parents in [[side, sink], [sink, side]] {
            assert!(permit.allows_template(true, sink, 91, &parents, body, &evm));
            assert!(!permit.allows_template(false, sink, 91, &parents, body, &evm));
            assert!(!permit.allows_template(true, side, 91, &parents, body, &evm));
            assert!(!permit.allows_template(true, sink, 92, &parents, body, &evm));
            assert!(!permit.allows_template(true, sink, 91, &parents, &[], &evm));
            assert!(!permit.allows_template(true, sink, 91, &parents, &[tx.clone(), key_tx(0)], &evm));
            assert!(!permit.allows_template(true, sink, 91, &parents, body,
                &EvmExecutionPayload { transactions: vec![vec![1]], ..evm.clone() }));
        }
        for parents in [&[sink][..], &[side, side], &[sink, sink], &[sink, other], &[sink, side, other]] {
            assert!(!permit.allows_template(true, sink, 91, parents, body, &evm));
        }
        for (key, value) in [("otherParent", json!(sink)), ("otherParent", json!(BlockHash::default())),
                             ("sink", json!(sink)), ("coinbaseOnlySink", json!(sink)), ("transactionId", json!(other))] {
            let mut bad = wire.clone();
            bad[key] = value;
            assert!(serde_json::from_value::<HistoricalHeartbeatPermit>(bad).is_err());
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
