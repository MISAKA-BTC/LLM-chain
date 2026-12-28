//! Lookup stays available after a rotation, account freeze or spent fee.
//! Neither nonce advancement nor the presence of an account proves execution.
use super::*;
use kaspa_consensus_core::tx::Transaction;
use kaspa_rpc_core::{GetEvmTransactionReceiptResponse, GetEvmTxInclusionStatusResponse};
use serde_json::Value;
use std::io::Write;

#[derive(Debug, clap::Args)]
pub struct Receipt {
    #[arg(long)]
    pub(in crate::paid_submission::falcon) owner: Hash64,
    #[arg(long)]
    operation: Hash64,
    /// Compare with the preceding successful read at this endpoint.
    #[arg(long)]
    remember: bool,
}

impl Receipt {
    pub(in crate::paid_submission::falcon) async fn observe(&self, review: &account::Review<'_>, ctx: &Ctx) -> CliResult {
        let root = dirs::home_dir().filter(|p| p.is_absolute()).ok_or_else(|| error("missing account journal home"))?
            .join(".misaka-account-v1");
        let directory = root.join(self.operation.to_string());
        for dir in [&root, &directory] {
            let meta = dir.symlink_metadata().map_err(error)?;
            if !meta.is_dir() || meta.permissions().mode() & 0o077 != 0 {
                return Err(error("expected protected account journal"));
            }
        }
        let intent = read::<Intent>(&directory.join("review.json"), 4096)?.ok_or_else(|| error("missing account operation"))?;
        let node = review.node;
        let params = &node.params;
        if intent.genesis != params.genesis.hash || intent.owner != self.owner || intent.slot != self.operation
            || intent.profile != digest(&(params.net.to_string(), params.consensus_params_id(), params.consensus_schedule_id()))?
            || (review.launch.falcon.is_none() && !matches!(intent.kind, Kind::Carrier(_)))
        {
            return Err(error("different account operation, owner or profile"));
        }
        let journal = Journal::resume(&directory, digest(&intent)?)?;
        let ledger = Outbox { directory, intent, journal, resumed:true };
        let intent = &ledger.intent;
        let raw = ledger.retain(|| Err(error("receipt cannot create signatures")))?;
        let binding = ledger.grant(&raw)?;
        let stage = ledger.delivery(binding)?;
        let endpoint = node.client.url().ok_or_else(|| error("missing account endpoint"))?;
        let evm = intent.evm_endpoint.then_some(ctx.evm_rpc.as_str());
        let destination = digest(&(endpoint, evm))?;
        let (original, _) = membership(node, intent.selected).await?;
        if original != intent.committed_root {
            return Err(error("account review header commitment changed"));
        }
        let mut report = json!({
            "kind":intent.kind,"operation":intent.slot,"owner":intent.owner,"genesis":intent.genesis,
            "originalSelected":intent.selected,"originalParent":intent.parent,"originalRoot":intent.root,
            "originalEndpointMatches":destination == intent.endpoint,"submission":stage,"resendAuthorized":false,
            "confirmedPolicyChange":null
        });
        let unchanged = || {
            if ledger.delivery(binding)? != stage || !node.client.same_read_session(&review.window.session) {
                return Err(error("account transport changed during receipt read"));
            }
            Ok(())
        };
        review.stable().await?;
        match intent.kind {
            Kind::Carrier(expected) => {
                report["expectedAuthority"] = json!(expected);
                if review.daa >= review.launch.activation_daa {
                    let (snapshot, auth) = review.inspect().await?;
                    report["policyObservation"] = json!({
                        "tip":review.pinned, "importEpoch":review.window.epoch.map(|v|v.to_string()), "owner":snapshot.owner, "account":snapshot.account,
                        "matchesExpected":snapshot.account == Some(expected),
                        "normalActive":snapshot.normal_active,"committedAuthority":auth["committedAuthority"]
                    });
                }
                let tx: Transaction = borsh::from_slice(&raw).map_err(error)?;
                let owner = tx.payload.get(9..73).filter(|_| tx.payload.starts_with(misaka_pq_auth::account::COMMAND_MAGIC))
                    .or_else(|| tx.payload.get(8..72).filter(|_| tx.payload.starts_with(BIND)));
                if !tx.id_is_current() || borsh::to_vec(&tx).map_err(error)? != raw || tx.inputs.len() != 1
                    || owner != Some(intent.owner.as_byte_slice().as_slice())
                {
                    return Err(error("wrong retained account carrier"));
                }
                ledger.reserve_input(tx.inputs[0].previous_outpoint, true)?;
                crate::palw_position::service_acceptance(
                    node, &ledger.directory, intent.slot, binding, intent.selected, &tx, report, self.remember, unchanged,
                ).await
            }
            Kind::Possession => Err(error("possession is local only; use the funded carrier operation")),
            Kind::Call => {
                let registry = review.view.state.kernel_route().ok_or_else(|| error("missing receipt registry"))?;
                let network = Hash64::from_bytes(registry.header.policy.network_domain);
                let sender = internal_address(network, intent.owner);
                if !raw.starts_with(MAGIC) || misaka_pq_auth::evm::claimed_binding(&raw) != Some((intent.owner, sender)) {
                    return Err(error("saved call owner changed"));
                }
                // Check the retained signed request at its original boundary.
                // A subsequent freeze or rotation must not prevent a receipt read.
                let call = misaka_pq_auth::evm::verify_at(
                    &raw, intent.genesis, EVM_CHAIN_ID, intent.daa, call_limit(), review.launch.falcon,
                ).ok_or_else(|| error("invalid saved Falcon call"))?;
                let to = call.destination.ok_or_else(|| error("saved call has no destination"))?;
                if digest(&("account-client-v1", intent.genesis, intent.owner, ("evm-call", call.nonce)))? != intent.slot {
                    return Err(error("saved call nonce does not match this operation"));
                }
                report["signedCall"] = json!({
                    "nonce":call.nonce.to_string(), "destination":faster_hex::hex_string(&to),
                    "valueWeiHex":faster_hex::hex_string(&call.value), "calldataBytes":call.data.len()
                });
                let guard = File::open(&ledger.directory).map_err(error)?;
                guard.try_lock().map_err(|_| error("account observation busy"))?;
                let id = evm_id(&raw);
                let scope = digest(&(binding, destination))?;
                let path = ledger.directory.join(format!("acceptance-{scope}.json"));
                let previous = if self.remember { read::<Observation>(&path, 4096)? } else { None };
                if previous.as_ref().is_some_and(|prior| prior.scope != scope) {
                    return Err(error("EVM receipt checkpoint differs from this call"));
                }
                let (inclusion, receipt) = tokio::try_join!(
                    node.client.get_evm_tx_inclusion_status(id.clone()),
                    node.client.get_evm_transaction_receipt(id.clone()),
                ).map_err(error)?;
                let accepted = checked_acceptance(&inclusion, &receipt)?;
                report["positionMigrationReceipts"] = Value::Null;
                if let Some(row) = accepted {
                    if !membership(node, row.block).await?.1 {
                        return Err(error("EVM receipt is not selected"));
                    }
                    if row.succeeded && review.daa >= review.launch.activation_daa {
                        let subject = account::selected(node, review.pinned, review.daa, network, intent.owner, &review.launch).await?;
                        if let Some(detail) = review.detail(&subject, row.block).await? {
                            report["positionMigrationReceipts"] = migration_receipts(&detail, &receipt, &id, &call)?;
                            report["migrationStateRoot"] = json!(detail.state_root);
                        }
                    }
                }
                let change = match previous {
                    None => "noPriorObservation",
                    Some(prior) if prior.accepted == accepted => "unchanged",
                    Some(Observation { accepted:None, .. }) => "newlySelected",
                    Some(Observation { accepted:Some(old), .. }) => {
                        if membership(node, old.block).await?.1 {
                            return Err(error("previously accepted EVM receipt changed on a selected block"));
                        }
                        if accepted.is_some() { "reaccepted" } else { "removed" }
                    }
                };
                let (latest_status, latest) = tokio::try_join!(
                    node.client.get_evm_tx_inclusion_status(id.clone()),
                    node.client.get_evm_transaction_receipt(id.clone()),
                ).map_err(error)?;
                if checked_acceptance(&latest_status, &latest)? != accepted
                    || serde_json::to_value(&latest_status).map_err(error)? != serde_json::to_value(&inclusion).map_err(error)?
                    || serde_json::to_value(&latest).map_err(error)? != serde_json::to_value(&receipt).map_err(error)? {
                    return Err(error("EVM receipt changed during read"));
                }
                review.stable().await?;
                unchanged()?;
                report["transactionId"] = json!(id);
                report["observed"] = json!({"tip":review.pinned, "stateRoot":review.view.state_root});
                report["pending"] = json!(inclusion.pending);
                report["includedIn"] = json!(inclusion.included_in);
                report["selectedAcceptance"] = json!(accepted);
                report["acceptanceComparison"] = json!({"previous":previous.and_then(|p| p.accepted),"status":change});
                publish(&report)?;
                if self.remember {
                    let mut next = tempfile::NamedTempFile::new_in(&ledger.directory).map_err(error)?;
                    serde_json::to_writer(next.as_file_mut(), &Observation { scope, accepted }).map_err(error)?;
                    next.as_file().sync_all().map_err(error)?;
                    next.persist(path).map_err(error)?;
                    guard.sync_all().map_err(error)?;
                }
                Ok(())
            }
        }
    }
}

fn migration_receipts(
    detail: &kaspa_rpc_core::pq_account::Detail, receipt: &GetEvmTransactionReceiptResponse, id: &str, call: &EvmRequest<'_>,
) -> Result<Value, CliError> {
    use kaspa_consensus_core::evm::model_market::{
        MISAKA_MODEL_WRITER, PALW_EVM_ACTION_CLAIM_LEGACY_POSITION, send_action_claim_legacy_position_calldata,
    };
    use kaspa_consensus_core::pq_accounts::wallet::action_queued_topic;
    let wrong = || error("legacy POSITION transfer does not match the selected EVM receipt");
    if !receipt.found || !receipt.succeeded || receipt.accepting_block != detail.block.to_string() {
        return Err(wrong());
    }
    let topic = action_queued_topic().to_string();
    let source = format!("{:024}{}", 0, detail.address);
    let action = format!("{PALW_EVM_ACTION_CLAIM_LEGACY_POSITION:064x}");
    let mut logs = receipt.logs.iter().filter(|l| l.address == MISAKA_MODEL_WRITER.to_string()
        && l.topics.first() == Some(&topic) && l.topics.get(1) == Some(&source) && l.data.starts_with(&action));
    let mut effects = vec![];
    for row in &detail.migrations {
        let matches_id = format!("0x{}", row.transaction) == id;
        if matches_id != (row.transaction_index == receipt.receipt_index) {
            return Err(wrong());
        }
        if matches_id {
            if call.destination != Some(MISAKA_MODEL_WRITER.as_bytes()) || call.value != [0; 32]
                || call.data != send_action_claim_legacy_position_calldata(&row.model, &row.recipient).as_slice()
                || !row.matches_log(detail.address, logs.next().ok_or_else(wrong)?)
            {
                return Err(wrong());
            }
            effects.push(row.display());
        }
    }
    // A successful direct claim emits exactly one writer record. Do not
    // display an empty list if both RPC projections omit that same record.
    let prefix = send_action_claim_legacy_position_calldata(&Hash64::default(), &Hash64::default());
    let direct = call.destination == Some(MISAKA_MODEL_WRITER.as_bytes()) && call.data.starts_with(&prefix[..72]);
    if logs.next().is_some() || effects.len() != usize::from(direct) { return Err(wrong()); }
    Ok(json!(effects))
}

fn publish(report: &Value) -> CliResult {
    let mut out = std::io::stdout().lock();
    writeln!(out, "{report}").and_then(|_| out.flush()).map_err(error)
}

async fn membership(node: &wallet::NodeView, id: Hash64) -> Result<(Hash64, bool), CliError> {
    let block = node.client.get_block(id, false).await.map_err(error)?;
    let header = kaspa_consensus_core::header::Header::try_from(&block.header).map_err(error)?;
    let details = block.verbose_data.ok_or_else(|| error("missing account receipt block membership"))?;
    if id == Hash64::default() || block.header.hash != id || details.hash != id
        || kaspa_consensus_core::hashing::header::hash(&header) != id
    {
        return Err(error("account receipt block differs from the requested header"));
    }
    Ok((block.header.palw_state_root, details.is_chain_block))
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Observation {
    scope: Hash64,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    accepted: Option<Acceptance>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Acceptance {
    block: Hash64,
    index: u32,
    succeeded: bool,
    gas_used: u64,
}

fn checked_acceptance(
    status: &GetEvmTxInclusionStatusResponse, receipt: &GetEvmTransactionReceiptResponse,
) -> Result<Option<Acceptance>, CliError> {
    if !receipt.found && receipt.accepting_block.is_empty() && status.accepted_in.is_empty() {
        return Ok(None);
    }
    let block = receipt.accepting_block.parse::<Hash64>().map_err(error)?;
    if !receipt.found || block == Hash64::default() || status.accepted_in != receipt.accepting_block
        || status.receipt_index != receipt.receipt_index || receipt.gas_used > receipt.cumulative_gas_used
    {
        return Err(error("EVM receipt and canonical inclusion disagree"));
    }
    Ok(Some(Acceptance { block, index:receipt.receipt_index, succeeded:receipt.succeeded, gas_used:receipt.gas_used }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn falcon_migration_requires_the_original_transaction_index_and_recipient() {
        use kaspa_consensus_core::{
            evm::{EvmAddress, model_market::{MISAKA_MODEL_WRITER, send_action_claim_legacy_position_calldata}},
            pq_accounts::wallet::action_queued_topic,
        };
        use kaspa_rpc_core::pq_account::{Detail, Migration, Outcome, VIEW};
        let h = Hash64::from_u64_word;
        let address = EvmAddress::from_bytes([7; 20]);
        let mut row = Detail {
            view:VIEW.into(), genesis:h(1), selected:h(2), owner:h(3), address, block:h(4), daa:42, state_root:h(5),
            header_palw_root:h(6), header_evm_root:h(7), normal_active:true, freeze:None, positions:vec![],
            migrations:vec![Migration {
                transaction:[8; 32].into(), transaction_index:2, log_index:3, sequence:1,
                model:h(9), recipient:h(10), outcome:Outcome::Credited(11),
            }],
        };
        let mut event = vec![0; 64];
        event[31] = 4;
        event[63] = 64;
        event.extend_from_slice(&send_action_claim_legacy_position_calldata(&h(9), &h(10))[36..]);
        let mut receipt = GetEvmTransactionReceiptResponse {
            found:true, succeeded:true, accepting_block:row.block.to_string(), receipt_index:2,
            logs:vec![kaspa_rpc_core::RpcEvmLog {
                address:MISAKA_MODEL_WRITER.to_string(), topics:vec![action_queued_topic().to_string(),format!("{:024}{}",0,address)],
                data:faster_hex::hex_string(&event),
            }], ..Default::default()
        };
        let id = format!("0x{}", row.migrations[0].transaction);
        let payload = send_action_claim_legacy_position_calldata(&h(9), &h(10));
        let mut call = EvmRequest {
            nonce:0, destination:Some(MISAKA_MODEL_WRITER.as_bytes()), value:[0; 32],
            gas_limit:0, max_fee:0, priority_fee:0, data:&payload,
        };
        let effects = migration_receipts(&row, &receipt, &id, &call).unwrap();
        assert_eq!(effects[0]["creditedAtoms"], "1100000000");
        assert!(migration_receipts(&row, &receipt, &format!("0x{}", "09".repeat(32)), &call).is_err());
        receipt.receipt_index += 1;
        assert!(migration_receipts(&row, &receipt, &id, &call).is_err());
        receipt.receipt_index -= 1;
        row.migrations[0].recipient = h(11);
        assert!(migration_receipts(&row, &receipt, &id, &call).is_err());
        row.migrations.clear();
        assert!(migration_receipts(&row, &receipt, &id, &call).is_err());
        receipt.logs.clear();
        assert!(migration_receipts(&row, &receipt, &id, &call).is_err());
        call.data = &[];
        assert_eq!(migration_receipts(&row, &receipt, &id, &call).unwrap(), json!([]));
    }

    #[test]
    fn pending_included_accepted_and_reverted_remain_distinct() {
        let h = Hash64::from_u64_word(7);
        let mut inclusion = GetEvmTxInclusionStatusResponse { pending:true, included_in:vec![h.to_string()], ..Default::default() };
        let mut receipt = GetEvmTransactionReceiptResponse::default();
        assert_eq!(checked_acceptance(&inclusion, &receipt).unwrap(), None);
        inclusion.accepted_in = h.to_string();
        assert!(checked_acceptance(&inclusion, &receipt).is_err());
        receipt.accepting_block = h.to_string();
        receipt.found = true;
        assert!(!checked_acceptance(&inclusion, &receipt).unwrap().unwrap().succeeded);
        inclusion.receipt_index = 1;
        assert!(checked_acceptance(&inclusion, &receipt).is_err());
        receipt.receipt_index = 1;
        receipt.succeeded = true;
        assert!(checked_acceptance(&inclusion, &receipt).unwrap().unwrap().succeeded);
    }
}
