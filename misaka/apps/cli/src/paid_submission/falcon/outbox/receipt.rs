//! Lookup stays available after a rotation, account freeze or spent fee.
//! Neither nonce advancement nor the presence of an account proves execution.
mod credentials;
mod estimate;
mod history;
mod payload;
use super::*;
use kaspa_consensus_core::tx::Transaction;
use kaspa_rpc_core::{GetEvmTransactionReceiptResponse, GetEvmTxInclusionStatusResponse};
use serde_json::Value;
use std::io::Write;

const MAX_OBSERVATION_BYTES: usize = 8192;

#[derive(Debug, clap::Args)]
pub struct Receipt {
    #[arg(long)]
    pub(in crate::paid_submission::falcon) owner: Hash64,
    #[arg(long)]
    operation: Hash64,
    /// Advance this endpoint's retained comparison after printing the receipt.
    #[arg(long)]
    remember: bool,
}

// An unused local grant is necessary, never sufficient. In particular,
// restoring an old journal must not hand out the same observed EVM call.
fn seen(status: &GetEvmTxInclusionStatusResponse, accepted: Option<Acceptance>) -> bool {
    accepted.is_some() || status.pending || !status.included_in.is_empty() || status.last_skip_class != 0
}

pub(super) async fn call_seen(node: &wallet::NodeView, raw: &[u8]) -> Result<bool, CliError> {
    let id = evm_id(raw);
    let (status, receipt) = tokio::try_join!(
        node.client.get_evm_tx_inclusion_status(id.clone()),
        node.client.get_evm_transaction_receipt(id),
    ).map_err(error)?;
    Ok(seen(&status, checked_acceptance(&status, &receipt)?))
}

// Called under the dispatch lock. Withdrawal never replenishes a grant.
pub(super) fn check_saved_history(directory: &Path, binding: Hash64, endpoint: Hash64) -> CliResult {
    let scope = digest(&(binding, endpoint))?;
    let path = directory.join(format!("acceptance-{scope}.json"));
    if let Some(previous) = read::<Observation>(&path, MAX_OBSERVATION_BYTES)?
        && (previous.scope != scope || previous.accepted.is_some() || previous.withdrawn.is_some()
            || previous.evidence.is_some() || previous.migration.is_some()
            || previous.position.is_some() || previous.withdrawn_position.is_some())
    {
        return Err(error("previously observed Falcon execution; no new delivery authorized"));
    }
    Ok(())
}

/// Called under the same account-directory lock as dispatch, after the
/// shared service reader has verified the exact source or mempool packet.
/// Local export is neither evidence of network delivery nor proof of absence.
pub(crate) fn observe_carrier_delivery(
    dir: &Path, operation: Hash64, binding: Hash64, tx: &Transaction, report: &mut Value,
    observed: bool, previously_accepted: bool, remember: bool,
) -> CliResult {
    let intent = read::<Intent>(&dir.join("review.json"),4096)?.ok_or_else(|| error("missing original carrier review"))?;
    if !matches!(intent.kind, Kind::Carrier(_)) || intent.slot != operation || report["kind"] != json!(intent.kind) {
        return Err(error("different account carrier on receipt publication"));
    }
    let journal = Journal::resume(dir,digest(&intent)?)?;
    let ledger = Outbox { directory:dir.to_owned(), intent, journal, resumed:true };
    let book = crate::paid_submission::grant_inventory::root()?;
    ledger.observe_carrier_at(&book,binding,tx,report,observed,previously_accepted,remember)
}

impl Outbox {
    pub(super) fn observe_carrier_at(
        &self, book: &Path, binding: Hash64, tx: &Transaction, report: &mut Value,
        observed: bool, previously_accepted: bool, remember: bool,
    ) -> CliResult {
        let (raw, _) = self.read_original()?;
        if !tx.id_is_current() || raw != borsh::to_vec(tx).map_err(error)?
            || self.binding(&faster_hex::hex_string(&raw))? != binding
        {
            return Err(error("different signed account carrier at delivery observation"));
        }
        let stage = self.delivery_at(book,binding)?;
        if report["submission"] != stage {
            return Err(error("carrier delivery changed before receipt publication"));
        }
        // Preserve the reconciled local state before overlaying network
        // observations. An old ready marker alone can outlive the shared claim.
        report["localSubmission"] = json!(stage);
        report["deliveryObserved"] = json!(observed);
        if observed || previously_accepted {
            if stage != "rpc-acknowledged" {
                report["submission"] = json!("dispatch-outcome-unknown");
            }
            // Retire delivery before printing, even if the consumer then
            // disconnects. The comparison cursor itself advances after output.
            if remember {
                self.remember_delivery_at(book,binding)?;
                report["dispatchEvidence"] = json!(self.dispatch_evidence(book,binding));
            }
        }
        Ok(())
    }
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
        if self.remember && review.window.sample.virtual_generation().is_none() {
            return Err(error("account publication generation unavailable; read without --remember"));
        }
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
        let slot_check = || intent.slot_hold.map(|_| {
            let Ok((owner,key)) = intent.hold_ids() else { return false };
            let Ok(root) = crate::paid_submission::grant_inventory::root() else { return false };
            misaka_input_reservations::verify_held(&root,owner.as_bytes(),&[key.as_bytes()]).is_ok()
        });
        let slot_verified = slot_check();
        let (raw, recovered) = ledger.read_original()?;
        let binding = ledger.binding(&faster_hex::hex_string(&raw))?;
        let book = crate::paid_submission::grant_inventory::root()?;
        let proof = ledger.dispatch_evidence(&book,binding);
        let stage = ledger.delivery(binding)?;
        let endpoint = node.client.url().ok_or_else(|| error("missing account endpoint"))?;
        let evm = intent.evm_endpoint.then_some(ctx.evm_rpc.as_str());
        let destination = digest(&(endpoint, evm))?;
        let (original, on_chain) = membership(node, intent.selected).await?;
        if original != intent.committed_root {
            return Err(error("account review header commitment changed"));
        }
        let mut report = json!({
            "kind":intent.kind,"operation":intent.slot,"owner":intent.owner,"genesis":intent.genesis,
            "originalSelected":intent.selected,"originalParent":intent.parent,"originalRoot":intent.root,
            "originalEndpointMatches":destination == intent.endpoint,"submission":stage,"resendAuthorized":false,
            "originalSelectedStillOnChain":on_chain, "recoveredFromLocalCopy":recovered,
            "operationReservationVerified":slot_verified, "dispatchEvidence":proof,
            "comparisonMode":if self.remember {"remember"} else {"read-only"},
            "confirmedPolicyChange":null
        });
        let unchanged = || {
            let (latest, from_copy) = ledger.read_original()?;
            if latest != raw || from_copy != recovered || ledger.delivery(binding)? != stage || slot_check() != slot_verified
                || ledger.dispatch_evidence(&book,binding) != proof
                || !node.client.same_read_session(&review.window.session)
            {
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
                        "virtualGeneration":review.window.sample.virtual_generation().map(|n|n.to_string()),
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
                // Old journals lack the authorized fee output. Keep that
                // check unknown instead of consulting a spent UTXO.
                report["originalCarrierReview"] = match &intent.carrier_review {
                    Some(saved) => saved.verify(review, intent, expected, &tx)?,
                    None => Value::Null,
                };
                if intent.carrier_review.is_some() {
                    report["authorizationEstimate"] = estimate::carrier(&tx.payload, tx.id())?;
                }
                // Missing local ownership disables dispatch, but must not
                // conceal a previous on-chain acceptance or withdrawal.
                let fee_point = tx.inputs[0].previous_outpoint;
                let scope = digest(intent)?;
                let fee_check = || crate::paid_submission::grant_inventory::client_held(
                    intent.genesis, &ledger.directory, "pq-account-v1", intent.slot, scope, [fee_point],
                ).is_ok();
                let fee_verified = fee_check();
                report["feeReservationVerified"] = json!(fee_verified);
                crate::palw_position::service_acceptance(
                    node, &ledger.directory, intent.slot, binding, intent.selected, &tx, report, self.remember, || {
                        if fee_check() != fee_verified {
                            return Err(error("account fee reservation changed during receipt read"));
                        }
                        unchanged()
                    },
                ).await
            }
            Kind::Possession => Err(error("possession is local only; use the funded carrier operation")),
            Kind::Call => {
                let registry = review.view.state.kernel_route().ok_or_else(|| error("missing receipt registry"))?;
                let network = Hash64::from_bytes(registry.header.policy.network_domain);
                let sender = internal_address(network, intent.owner);
                let signed_limits = limits::Limits::retained(&raw)?;
                if signed_limits.is_some() && intent.call_review.is_none() {
                    return Err(error("missing original metered call review"));
                }
                if let Some(limits) = signed_limits {
                    report["authLimitsV1"] = json!(limits);
                }
                if misaka_pq_auth::evm::claimed_binding(&raw) != Some((intent.owner, sender)) {
                    return Err(error("saved call owner changed"));
                }
                // Check the retained signed request at its original boundary.
                // A subsequent freeze or rotation must not prevent a receipt read.
                report["originalAuthorityVerified"] = Value::Null;
                report["originalLegacyPosition"] = Value::Null;
                let call = if let Some(saved) = intent.call_review {
                    let a = saved.authority;
                    let (generation, key_digest) = a.falcon.ok_or_else(|| error("missing historical Falcon binding"))?;
                    let auth = SpendContext {
                        genesis:intent.genesis, chain_id:EVM_CHAIN_ID, daa:intent.daa, sender,
                        policy:misaka_pq_auth::account::AccountPolicy {
                            owner:intent.owner, generation:a.generation, key_commitment:a.key_commitment,
                            require_both_for_spend:a.dual_required,
                        },
                        normal_active:true, falcon:review.launch.falcon, falcon_key:Some(Binding { generation,key_digest }),
                    };
                    let request = misaka_pq_auth::evm::authorize(&raw, &auth, call_limit())
                        .ok_or_else(|| error("retained call fails the original account authorization"))?;
                    if saved.terms(&request, intent.evm_endpoint, signed_limits)? != intent.terms || !migration::matches_expiry(&raw, saved.expires)
                        || saved.recipient.is_some_and(|(owner, _)| request.destination != Some(internal_address(network, owner))
                            || !request.data.is_empty() || request.value == [0; 32])
                    {
                        return Err(error("retained payment differs from the original call review"));
                    }
                    if let Some(position) = saved.position {
                        use kaspa_consensus_core::evm::{EvmAddress, model_market::evm_holder_v1};
                        let holder = evm_holder_v1(EVM_CHAIN_ID, &EvmAddress::from_bytes(sender));
                        if !position.matches(&request, holder) {
                            return Err(error("legacy POSITION review differs from the original signed call"));
                        }
                        report["originalLegacyPosition"] = position.display(intent.selected);
                    }
                    report["originalAuthorityVerified"] = json!(true);
                    report["originalAccountGeneration"] = json!(a.generation.to_string());
                    report["originalFalconGeneration"] = json!(generation.to_string());
                    report["originalRecipientOwner"] = json!(saved.recipient.map(|(owner, _)| owner));
                    report["originalRecipientGeneration"] = json!(saved.recipient.map(|(_, a)| a.generation.to_string()));
                    request
                } else {
                    misaka_pq_auth::evm::verify_at(
                        &raw, intent.genesis, EVM_CHAIN_ID, intent.daa, call_limit(), review.launch.falcon,
                    ).ok_or_else(|| error("invalid saved Falcon call"))?
                };
                let to = call.destination.ok_or_else(|| error("saved call has no destination"))?;
                if digest(&("account-client-v1", intent.genesis, intent.owner, ("evm-call", call.nonce)))? != intent.slot {
                    return Err(error("saved call nonce does not match this operation"));
                }
                report["signedCall"] = json!({
                    "nonce":call.nonce.to_string(), "destination":faster_hex::hex_string(&to),
                    "valueWeiHex":faster_hex::hex_string(&call.value), "calldataBytes":call.data.len()
                });
                let id = evm_id(&raw);
                if report["originalAuthorityVerified"] == true {
                    report["authorizationEstimate"] = estimate::call(&id);
                }
                let scope = digest(&(binding, destination))?;
                let path = ledger.directory.join(format!("acceptance-{scope}.json"));
                let previous = read::<Observation>(&path, MAX_OBSERVATION_BYTES)?;
                if previous.as_ref().is_some_and(|prior| prior.scope != scope) {
                    return Err(error("EVM receipt checkpoint differs from this call"));
                }
                if let Some(saved) = previous {
                    history::validate(saved, &id, &call)?;
                }
                let (inclusion, receipt) = tokio::try_join!(
                    node.client.get_evm_tx_inclusion_status(id.clone()),
                    node.client.get_evm_transaction_receipt(id.clone()),
                ).map_err(error)?;
                let accepted = checked_acceptance(&inclusion, &receipt)?;
                let mut position = None;
                report["positionMigrationReceipts"] = Value::Null;
                report["migrationStateCommittedBy"] = Value::Null;
                report["execution"] = Value::Null;
                report["callRegistration"] = Value::Null;
                if let Some(row) = accepted {
                    let payload = payload::verify(review, row.block, &inclusion.included_in, &raw).await?;
                    // Missing archival evidence must not suppress a withdrawal
                    // or upgrade a retained signature into a selected registration.
                    if on_chain && intent.call_review.is_some() && review.window.sample.virtual_generation().is_some()
                        && review.window.epoch.is_some() {
                        report["callRegistration"] = credentials::read(review, intent, row.block, &raw).await.unwrap_or(Value::Null);
                    }
                    report["execution"] = json!({
                        "acceptingBlock":row.block, "receiptIndex":row.index, "matchingPayload":payload,
                        "evmNumber":receipt.evm_number.to_string(), "gasUsed":row.gas_used.to_string(),
                        "outcome":if row.succeeded {"succeeded"} else {"reverted"},
                    });
                    if row.succeeded && review.daa >= review.launch.activation_daa {
                        let subject = account::selected(node, review.pinned, review.daa, network, intent.owner, &review.launch).await?;
                        if let Some(detail) = review.detail(&subject, row.block).await? {
                            let effect = migration_receipt(&detail, &receipt, &id, &call)?;
                            if let Some(claim) = effect {
                                report["migrationStateCommittedBy"] = json!(review.check_position_history(&detail).await?);
                                position = Some(history::PositionReceipt::new(scope, row, detail.state_root, claim)?);
                            }
                            report["positionMigrationReceipts"] = json!(effect.iter().map(|m| m.display()).collect::<Vec<_>>());
                            report["migrationStateRoot"] = json!(detail.state_root);
                        }
                    }
                }
                let old = previous.and_then(|row| row.accepted.or(row.withdrawn));
                let old_selected = match old.filter(|old| Some(*old) != accepted) {
                    Some(row) => Some(membership(node, row.block).await?.1),
                    None => None,
                };
                let evidence = accepted.map(|_| digest(&receipt)).transpose()?;
                let migration = report["positionMigrationReceipts"].as_array()
                    .filter(|rows| !rows.is_empty()).map(digest).transpose()?;
                let (mut next, change) = advance(scope, previous, accepted, old_selected, evidence, migration)?;
                report["positionMigrationHistory"] = history::attach(&mut next, previous, position, &id, &call)?;
                next.observed = Some(Observed {
                    tip:review.pinned, parent:review.view.parent, state_root:review.view.state_root,
                    import_epoch:review.window.epoch, virtual_generation:review.window.sample.virtual_generation(),
                });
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
                // Do not retain the journal writer lock across network
                // reads. Recheck both the signed stage and comparison under
                // the same lock used by dispatch and acknowledgement.
                let guard = File::open(&ledger.directory).map_err(error)?;
                misaka_input_reservations::shared::lock_payment_writer(&guard).map_err(|_| error("account observation busy"))?;
                check_previous(&path, previous)?;
                unchanged()?;
                report["transactionId"] = json!(id);
                report["observed"] = json!(next.observed.map(Observed::display));
                report["previousObservation"] = json!(previous.and_then(|row|row.observed).map(Observed::display));
                let observed = seen(&inclusion, accepted);
                report["pending"] = json!(inclusion.pending);
                report["includedIn"] = json!(inclusion.included_in);
                report["selectedAcceptance"] = json!(accepted);
                report["acceptanceComparison"] = json!({"previous":previous.and_then(|p| p.accepted),
                    "lastWithdrawn":next.withdrawn,"status":change});
                report["deliveryObserved"] = json!(observed);
                if intent.evm_endpoint && (observed || old.is_some()) {
                    if stage == "signed-not-dispatched" {
                        report["submission"] = json!("dispatch-outcome-unknown");
                    }
                    // A broken pipe must preserve the withdrawal notification
                    // but cannot authorize dispatch of an observed call.
                    if self.remember {
                        ledger.remember_delivery(binding)?;
                        report["dispatchEvidence"] = json!(ledger.dispatch_evidence(&book,binding));
                    }
                }
                deliver_observation(&guard, &path, self.remember.then_some(&next), || publish(&report))
            }
        }
    }
}

// Called under the same directory lock as the read. A failed consumer
// must not consume the only notification of a withdrawal.
fn deliver_observation(guard: &File, path: &Path, next: Option<&Observation>, deliver: impl FnOnce() -> CliResult) -> CliResult {
    let Some(next) = next else { return deliver() };
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().ok_or_else(|| error("missing receipt directory"))?).map_err(error)?;
    serde_json::to_writer(tmp.as_file_mut(), next).map_err(error)?;
    if tmp.as_file().metadata().map_err(error)?.len() > MAX_OBSERVATION_BYTES as u64 {
        return Err(error("Falcon receipt exceeds the retained comparison limit"));
    }
    tmp.as_file().sync_all().map_err(error)?;
    deliver()?;
    tmp.persist(path).map_err(error)?;
    guard.sync_all().map_err(error)
}

fn migration_receipt(
    detail: &kaspa_rpc_core::pq_account::Detail, receipt: &GetEvmTransactionReceiptResponse, id: &str, call: &EvmRequest<'_>,
) -> Result<Option<kaspa_rpc_core::pq_account::Migration>, CliError> {
    use kaspa_consensus_core::evm::model_market::{MISAKA_MODEL_WRITER, send_action_claim_legacy_position_calldata};
    let effects = detail.migration_receipts(id, receipt).map_err(error)?;
    // A successful direct claim emits exactly one writer record. Do not
    // display an empty list if both RPC projections omit that same record.
    let prefix = send_action_claim_legacy_position_calldata(&Hash64::default(), &Hash64::default());
    let direct = call.destination == Some(MISAKA_MODEL_WRITER.as_bytes()) && call.data.starts_with(&prefix[..72]);
    if effects.len() != usize::from(direct) || effects.first().is_some_and(|row| !history::matches_call(row, id, call)) {
        return Err(error("legacy POSITION transfer differs from the signed call"));
    }
    Ok(effects.first().copied())
}

fn publish(report: &Value) -> CliResult {
    let mut out = std::io::stdout().lock();
    writeln!(out, "{report}").and_then(|_| out.flush()).map_err(error)
}

fn check_previous(path: &Path, previous: Option<Observation>) -> CliResult {
    if read::<Observation>(path, MAX_OBSERVATION_BYTES)? != previous {
        return Err(error("account receipt checkpoint changed during read; reload the original operation"));
    }
    Ok(())
}

async fn checked_block(node: &wallet::NodeView, id: Hash64) -> Result<kaspa_rpc_core::RpcBlock, CliError> {
    let block = node.client.get_block(id, false).await.map_err(error)?;
    let header = kaspa_consensus_core::header::Header::try_from(&block.header).map_err(error)?;
    let details = block.verbose_data.as_ref().ok_or_else(|| error("missing account receipt block membership"))?;
    if id == Hash64::default() || block.header.hash != id || details.hash != id
        || kaspa_consensus_core::hashing::header::hash(&header) != id
    {
        return Err(error("account receipt block differs from the requested header"));
    }
    Ok(block)
}

async fn membership(node: &wallet::NodeView, id: Hash64) -> Result<(Hash64, bool), CliError> {
    let block = checked_block(node, id).await?;
    let details = block.verbose_data.ok_or_else(|| error("missing account receipt block membership"))?;
    Ok((block.header.palw_state_root, details.is_chain_block))
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Observation {
    scope: Hash64,
    #[serde(default)]
    observed: Option<Observed>,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    accepted: Option<Acceptance>,
    #[serde(default)]
    withdrawn: Option<Acceptance>,
    #[serde(default)]
    evidence: Option<Hash64>,
    #[serde(default)]
    migration: Option<Hash64>,
    // A direct A -> B reorg must not lose the evidence for A if the
    // same branch later wins again. Old journals have only the live pair.
    #[serde(default)]
    withdrawn_evidence: Option<Hash64>,
    #[serde(default)]
    withdrawn_migration: Option<Hash64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    position: Option<history::PositionReceipt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    withdrawn_position: Option<history::PositionReceipt>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Observed {
    tip: Hash64,
    parent: Hash64,
    state_root: Hash64,
    import_epoch: Option<u64>,
    virtual_generation: Option<u64>,
}

impl Observed {
    fn display(self) -> Value {
        json!({"tip":self.tip,"parent":self.parent,"stateRoot":self.state_root,
            "importEpoch":self.import_epoch.map(|n|n.to_string()),
            "virtualGeneration":self.virtual_generation.map(|n|n.to_string())})
    }
}

// A negative read may withdraw an earlier acceptance only after independent
// confirmation of the block's removal. Preserve its evidence across repeated
// negative reads, so acceptance following an absence remains a reacceptance.
fn advance(
    scope: Hash64, prior: Option<Observation>, accepted: Option<Acceptance>, old_selected: Option<bool>,
    evidence: Option<Hash64>, migration: Option<Hash64>,
) -> Result<(Observation, &'static str), CliError> {
    let mut next = Observation {
        scope, observed:None, accepted, withdrawn:None, evidence, migration, withdrawn_evidence:None, withdrawn_migration:None,
        position:None, withdrawn_position:None,
    };
    let Some(previous) = prior else { return Ok((next, "noPriorObservation")) };
    if previous.scope != scope {
        return Err(error("different Falcon receipt checkpoint"));
    }
    let old = previous.accepted.or(previous.withdrawn);
    next.withdrawn = previous.withdrawn;
    next.withdrawn_evidence = previous.withdrawn_evidence;
    next.withdrawn_migration = previous.withdrawn_migration;
    next.withdrawn_position = previous.withdrawn_position;
    if let (Some(prior), Some(current)) = (previous.withdrawn, accepted)
        && prior.block == current.block
        && (prior != current
            || previous.withdrawn_evidence.is_some() && previous.withdrawn_evidence != evidence
            || previous.withdrawn_migration.is_some() && previous.withdrawn_migration != migration)
    {
        return Err(error("reselected Falcon block differs from its withdrawn receipt"));
    }
    if let Some(row) = old {
        if accepted == Some(row) {
            if previous.evidence.is_some() && previous.evidence != evidence
                || previous.migration.is_some() && previous.migration != migration
            {
                return Err(error("selected Falcon receipt or credited POSITION changed; retain the prior observation"));
            }
        } else {
            if old_selected != Some(false) || accepted.is_some_and(|a| a.block == row.block) {
                return Err(error("previously accepted EVM receipt changed without a verified withdrawal"));
            }
            next.withdrawn = Some(row);
            next.withdrawn_evidence = previous.evidence;
            next.withdrawn_migration = previous.migration;
            if previous.accepted.is_some() {
                next.withdrawn_position = previous.position;
            }
            if accepted.is_none() {
                next.evidence = previous.evidence;
                next.migration = previous.migration;
            }
        }
    }
    let change = match (previous.accepted, accepted) {
        (before, after) if before == after => "unchanged",
        (Some(_), None) => "removed",
        (None, Some(_)) if old.is_none() => "newlySelected",
        _ => "reaccepted",
    };
    Ok((next, change))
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
        if receipt.succeeded || !receipt.logs.is_empty() || receipt.gas_used != 0 || receipt.cumulative_gas_used != 0
            || receipt.receipt_index != 0 || receipt.evm_number != 0 || status.receipt_index != 0
        {
            return Err(error("absent EVM receipt still carries execution data"));
        }
        return Ok(None);
    }
    let block = receipt.accepting_block.parse::<Hash64>().map_err(error)?;
    if !receipt.found || block == Hash64::default() || block.to_string() != receipt.accepting_block
        || status.accepted_in != receipt.accepting_block || status.last_skip_class != 0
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
            import_epoch:4, virtual_generation:9_007_199_254_740_993,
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
        let effects = migration_receipt(&row, &receipt, &id, &call).unwrap();
        assert_eq!(effects.unwrap().display()["creditedAtoms"], "1100000000");
        assert!(migration_receipt(&row, &receipt, &format!("0x{}", "09".repeat(32)), &call).is_err());
        receipt.receipt_index += 1;
        assert!(migration_receipt(&row, &receipt, &id, &call).is_err());
        receipt.receipt_index -= 1;
        row.migrations[0].recipient = h(11);
        assert!(migration_receipt(&row, &receipt, &id, &call).is_err());
        row.migrations.clear();
        assert!(migration_receipt(&row, &receipt, &id, &call).is_err());
        receipt.logs.clear();
        assert!(migration_receipt(&row, &receipt, &id, &call).is_err());
        call.data = &[];
        assert_eq!(migration_receipt(&row, &receipt, &id, &call).unwrap(), None);
    }

    #[test]
    fn retained_evm_withdrawal_survives_read_only_checks_and_a_broken_pipe() {
        let h = Hash64::from_u64_word;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("acceptance.json");
        let guard = File::open(dir.path()).unwrap();
        let row = Acceptance {block:h(4),index:3,succeeded:true,gas_used:10};
        let (saved,_) = advance(h(1),None,Some(row),None,Some(h(6)),None).unwrap();
        deliver_observation(&guard,&path,Some(&saved),||Ok(())).unwrap();
        assert!(check_previous(&path,None).is_err());
        check_previous(&path,Some(saved)).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let (removed,status) = advance(h(1),read(&path,4096).unwrap(),None,Some(false),None,None).unwrap();
        assert_eq!(status,"removed");
        deliver_observation(&guard,&path,None,||Ok(())).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(),bytes);
        assert!(deliver_observation(&guard,&path,Some(&removed),||Err(error("output closed"))).is_err());
        assert_eq!(std::fs::read(&path).unwrap(),bytes);
        deliver_observation(&guard,&path,Some(&removed),||Ok(())).unwrap();
        assert!(check_previous(&path,Some(saved)).is_err());
        assert_eq!(read::<Observation>(&path,4096).unwrap().unwrap().withdrawn,Some(row));
    }

    #[test]
    fn repeated_absence_preserves_original_receipt_and_reacceptance() {
        let h = Hash64::from_u64_word;
        let scope = h(1);
        let a = Acceptance { block:h(2), index:3, succeeded:true, gas_used:7 };
        let first = advance(scope, None, Some(a), None, Some(h(3)), Some(h(4))).unwrap().0;
        assert!(advance(scope, Some(first), None, None, None, None).is_err());
        assert!(advance(scope, Some(first), None, Some(true), None, None).is_err());
        assert!(advance(scope, Some(first), Some(a), None, Some(h(5)), Some(h(4))).is_err());
        assert!(advance(scope, Some(first), Some(a), None, Some(h(3)), None).is_err());
        let (removed, change) = advance(scope, Some(first), None, Some(false), None, None).unwrap();
        assert_eq!(change, "removed");
        let (absent, change) = advance(scope, Some(removed), None, Some(false), None, None).unwrap();
        assert_eq!(change, "unchanged");
        assert_eq!(absent.withdrawn, Some(a));
        assert!(absent.accepted.is_none());
        assert_eq!(absent.migration, Some(h(4)));
        assert!(advance(scope, Some(absent), Some(a), None, Some(h(3)), Some(h(10))).is_err());
        assert_eq!(advance(scope, Some(absent), Some(a), None, Some(h(3)), Some(h(4))).unwrap().1, "reaccepted");
        let other = Acceptance { block:h(8), ..a };
        assert!(advance(scope, Some(absent), Some(other), Some(true), Some(h(9)), None).is_err());
        assert_eq!(advance(scope, Some(absent), Some(other), Some(false), Some(h(9)), None).unwrap().1, "reaccepted");
        let legacy: Observation = serde_json::from_value(json!({"scope":scope,"accepted":null})).unwrap();
        assert_eq!(advance(scope, Some(legacy), Some(a), None, Some(h(3)), None).unwrap().1, "newlySelected");
    }

    #[test]
    fn returning_to_a_withdrawn_block_rechecks_the_old_execution_and_migration_after_restart() {
        let h = Hash64::from_u64_word;
        let a = Acceptance { block:h(2), index:3, succeeded:true, gas_used:7 };
        let b = Acceptance { block:h(3), index:0, succeeded:false, gas_used:11 };
        let first = advance(h(1),None,Some(a),None,Some(h(4)),Some(h(5))).unwrap().0;
        let other = advance(h(1),Some(first),Some(b),Some(false),Some(h(6)),None).unwrap().0;
        let restored = Some(serde_json::from_slice(&serde_json::to_vec(&other).unwrap()).unwrap());
        assert!(advance(h(1),restored,Some(a),Some(false),Some(h(4)),Some(h(5))).is_ok());
        assert!(advance(h(1),restored,Some(a),Some(false),Some(h(4)),None).is_err());
        assert!(advance(h(1),restored,Some(a),Some(false),Some(h(7)),Some(h(5))).is_err());
        let changed = Acceptance { index:2, ..a };
        assert!(advance(h(1),restored,Some(changed),Some(false),Some(h(4)),Some(h(5))).is_err());
    }

    #[test]
    fn restored_call_requires_unused_grant_and_no_pending_inclusion_skip_or_withdrawal() {
        let h = Hash64::from_u64_word;
        let mut status = GetEvmTxInclusionStatusResponse::default();
        let mut receipt = GetEvmTransactionReceiptResponse::default();
        assert!(!seen(&status, checked_acceptance(&status, &receipt).unwrap()));
        status.pending = true;
        assert!(seen(&status, checked_acceptance(&status, &receipt).unwrap()));
        status.pending = false;
        status.last_skip_class = 3;
        assert!(seen(&status, checked_acceptance(&status, &receipt).unwrap()));
        status.last_skip_class = 0;
        status.included_in.push(h(7).to_string());
        assert!(seen(&status, checked_acceptance(&status, &receipt).unwrap()));
        status.included_in.clear();
        status.accepted_in = h(8).to_string();
        assert!(checked_acceptance(&status, &receipt).is_err());
        receipt.accepting_block = status.accepted_in.clone();
        receipt.found = true;
        assert!(seen(&status, checked_acceptance(&status, &receipt).unwrap()));

        let dir = tempfile::tempdir().unwrap();
        let scope = digest(&(h(1), h(2))).unwrap();
        let path = dir.path().join(format!("acceptance-{scope}.json"));
        let row = Acceptance { block:h(8), index:0, succeeded:false, gas_used:1 };
        let first = advance(scope,None,Some(row),None,Some(h(9)),None).unwrap().0;
        let removed = advance(scope,Some(first),None,Some(false),None,None).unwrap().0;
        check_saved_history(dir.path(),h(1),h(2)).unwrap();
        write_new_json(&path,&removed).unwrap();
        assert!(check_saved_history(dir.path(),h(1),h(2)).is_err());
    }

    #[test]
    fn pending_included_accepted_and_reverted_remain_distinct() {
        let h = Hash64::from_u64_word(7);
        let mut inclusion = GetEvmTxInclusionStatusResponse { pending:true, included_in:vec![h.to_string()], ..Default::default() };
        let mut receipt = GetEvmTransactionReceiptResponse::default();
        assert_eq!(checked_acceptance(&inclusion, &receipt).unwrap(), None);
        receipt.succeeded = true;
        assert!(checked_acceptance(&inclusion, &receipt).is_err());
        receipt.succeeded = false;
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
