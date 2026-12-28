//! A POSITION operation and its funding survive a process restart. An RPC
//! acknowledgement is not ledger acceptance and never unlocks an input.
use super::*;
use crate::paid_submission::{
    signing_journal::{Journal, Step, digest, private_directory, read},
    write_new_json,
};
use funding::{Input, Plan};
use kaspa_rpc_core::market_order::CreditHistory;
use kaspa_consensus_core::{config::params::Params, hashing::tx::hash};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    fs::File,
    path::{Path, PathBuf},
};

mod observation;
pub(crate) use observation::service_acceptance;
mod comparison;
mod dispatch;
pub(super) use dispatch::resume;
pub(super) use comparison::forget;
#[cfg(test)]
mod tests;

const STAGE: &str = "position-sign";
const LIMIT: usize = 512 << 10;
const MAX_REQUEST: usize = 64 << 10;

fn error(e: impl std::fmt::Display) -> CliError {
    CliError::generic(e.to_string())
}

// A nonce is consumed by the model and payer, not separately for each
// order kind, tick, deadline, bond, branch, route or funding selection.
fn operation(payer: Hash64, order: Order) -> Result<Hash64, CliError> {
    let slot = match order.side {
        Side::Limit { nonce, .. }
        | Side::Cancel { nonce, .. }
        | Side::Replace { nonce, .. }
        | Side::Transfer { nonce, .. }
        | Side::Approve { nonce, .. }
        | Side::TransferFrom { nonce, .. } => json!({"nonce":nonce}),
        Side::ClaimLegacy => json!("legacy-claim"),
        Side::Buy { .. } | Side::Sell { .. } => json!({"direct":faster_hex::hex_string(&order.payload())}),
    };
    digest(&("position-operation-v1", order.genesis, payer, order.model, slot))
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Review {
    version: u8,
    // Omit the extension on old reviews so their immutable journal digests
    // are preserved. Absence never authorizes a first dispatch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    endpoint: Option<Hash64>,
    network: String,
    genesis: Hash64,
    rules: String,
    schedule: String,
    payer: Hash64,
    parent: Hash64,
    root: Option<Hash64>,
    daa: u64,
    order_hex: String,
    inputs: Vec<Input>,
    fee: u64,
    txid: Hash64,
}
impl Review {
    fn new(params: &Params, payer: Hash64, order: Order, plan: &Plan, parent: Hash64, root: Option<Hash64>, daa: u64) -> Self {
        Self {
            version: 1,
            endpoint: None,
            network: params.net.to_string(),
            genesis: params.genesis.hash,
            rules: params.consensus_params_id().to_string(),
            schedule: params.consensus_schedule_id().to_string(),
            payer,
            parent,
            root,
            daa,
            order_hex: faster_hex::hex_string(&order.payload()),
            inputs: plan.inputs.clone(),
            fee: plan.fee,
            txid: plan.template.id(),
        }
    }
    fn restore(&self, params: &Params, id: Hash64) -> Result<(Order, Plan), CliError> {
        let bytes = decode(&self.order_hex, 2048)?;
        let order: Order = borsh::from_slice(bytes.get(8..).ok_or_else(|| error("truncated POSITION order"))?).map_err(error)?;
        if !matches!((self.version, self.endpoint), (1, None) | (2, Some(_)))
            || self.endpoint == Some(Hash64::default())
            || self.network != params.net.to_string()
            || self.genesis != params.genesis.hash
            || self.rules != params.consensus_params_id().to_string()
            || self.schedule != params.consensus_schedule_id().to_string()
            || self.parent == Hash64::default()
            || self.root == Some(Hash64::default())
            || order.payload() != bytes
            || operation(self.payer, order)? != id
            || self.inputs.len() > crate::palw_model::PALW_CARRIER_MAX_INPUTS
            || palw_model_sell_window_v1(self.daa, order.deadline) != PalwModelSellWindowV1::Live
        {
            return Err(error("POSITION review differs from its network, operation or acceptance window"));
        }
        let plan = funding::plan(params, self.payer, order, self.inputs.clone())?;
        if plan.inputs != self.inputs || plan.fee != self.fee || plan.template.id() != self.txid {
            return Err(error("POSITION inputs, fee or unsigned transaction changed"));
        }
        Ok((order, plan))
    }
}

fn decode(text: &str, limit: usize) -> Result<Vec<u8>, CliError> {
    if text.is_empty() || text.len() > limit || text.len() % 2 != 0 {
        return Err(error("invalid POSITION packet length"));
    }
    let mut out = vec![0; text.len() / 2];
    faster_hex::hex_decode(text.as_bytes(), &mut out).map_err(error)?;
    Ok(out)
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Packet {
    signed_hash: Hash64,
    transaction_hex: String,
}
impl Packet {
    fn new(tx: &Transaction) -> Result<Self, CliError> {
        Ok(Self { signed_hash: hash(tx), transaction_hex: faster_hex::hex_string(&borsh::to_vec(tx).map_err(error)?) })
    }
    fn transaction(&self, plan: &Plan) -> Result<Transaction, CliError> {
        let bytes = decode(&self.transaction_hex, LIMIT)?;
        if bytes.len() != borsh::to_vec(&plan.template).map_err(error)?.len() {
            return Err(error("POSITION envelope size changed"));
        }
        let tx: Transaction = borsh::from_slice(&bytes).map_err(error)?;
        plan.matches(&tx)?;
        if borsh::to_vec(&tx).map_err(error)? != bytes || hash(&tx) != self.signed_hash {
            return Err(error("stored POSITION signature or encoding changed"));
        }
        let mut unsigned = plan.template.clone();
        for input in &mut unsigned.inputs {
            input.signature_script.clear();
        }
        unsigned.finalize();
        kaspa_pq_validator_core::palw_carrier::verify_retained_funded_transaction(
            unsigned,
            plan.inputs.iter().map(|(_, entry)| entry.clone()).collect(),
            &tx,
        )
        .map_err(error)?;
        Ok(tx)
    }
}

fn base(genesis: Hash64, create: bool) -> Result<PathBuf, CliError> {
    let home = dirs::home_dir().filter(|p| p.is_absolute()).ok_or_else(|| error("missing POSITION journal home"))?;
    let root = home.join(".misaka-position-v1");
    let dir = root.join(genesis.to_string());
    for path in [&root, &dir] {
        if create {
            private_directory(path)?;
        } else {
            use std::os::unix::fs::PermissionsExt;
            let meta = path.symlink_metadata().map_err(error)?;
            if !meta.is_dir() || meta.permissions().mode() & 0o077 != 0 {
                return Err(error("unprotected POSITION journal"));
            }
        }
    }
    Ok(dir)
}
fn reservation(base: &Path, point: TransactionOutpoint) -> PathBuf {
    base.join(format!("input-{}-{}.json", point.transaction_id, point.index))
}
fn local_reservations(base: &Path, points: impl IntoIterator<Item = TransactionOutpoint>) -> Result<std::collections::HashSet<TransactionOutpoint>, CliError> {
    let mut held = std::collections::HashSet::new();
    for point in points {
        match reservation(base, point).symlink_metadata() {
            Ok(_) => { held.insert(point); }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(error(e)),
        }
    }
    Ok(held)
}

/// Local reservations are never classified as reusable Panel float.
/// A malformed marker is still a hold, including after restart or reorg.
pub(crate) fn reserved_inputs(
    genesis: Hash64, points: impl IntoIterator<Item = TransactionOutpoint>,
) -> Result<std::collections::HashSet<TransactionOutpoint>, CliError> {
    let root = dirs::home_dir().filter(|p| p.is_absolute()).ok_or_else(|| error("missing POSITION journal home"))?
        .join(".misaka-position-v1");
    for path in [root.clone(), root.join(genesis.to_string())] {
        match path.symlink_metadata() {
            Ok(meta) if meta.is_dir() => (),
            Ok(_) => return Err(error("invalid POSITION journal directory")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Default::default()),
            Err(e) => return Err(error(e)),
        }
    }
    local_reservations(&base(genesis, false)?, points)
}

pub(super) fn preview_inputs(genesis: Hash64, inputs: Vec<Input>) -> Result<Vec<Input>, CliError> {
    let inputs = unheld(genesis,inputs)?;
    let root = dirs::home_dir().ok_or_else(|| error("missing POSITION journal home"))?.join(".misaka-position-v1");
    if !root.try_exists().map_err(error)? || !root.join(genesis.to_string()).try_exists().map_err(error)? {
        return Ok(inputs);
    }
    available(&base(genesis, false)?, inputs)
}

fn unheld(genesis: Hash64, inputs: Vec<Input>) -> Result<Vec<Input>, CliError> {
    let mut available = Vec::new();
    for input in inputs {
        if !crate::paid_submission::grant_inventory::held(genesis,input.0)? {
            available.push(input);
        }
    }
    Ok(available)
}

fn available(base: &Path, inputs: Vec<Input>) -> Result<Vec<Input>, CliError> {
    let mut free = Vec::new();
    for input in inputs {
        if free.len() == crate::palw_model::PALW_CARRIER_MAX_INPUTS {
            break;
        }
        match reservation(base, input.0).symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => free.push(input),
            Err(e) => return Err(error(e)),
            Ok(_) => continue,
        }
    }
    Ok(free)
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Stamp {
    operation: Hash64,
    review: Hash64,
    txid: Hash64,
    signed_hash: Hash64,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Acceptance {
    accepting: Hash64,
    source: Hash64,
    source_index: u32,
}

impl Stamp {
    fn new(operation: Hash64, review: &Review, tx: &Transaction) -> Result<Self, CliError> {
        Ok(Self { operation, review: digest(review)?, txid: tx.id(), signed_hash: hash(tx) })
    }
}
fn check_inputs(dir: &Path, review: &Review) -> CliResult {
    let binding = digest(review)?;
    for (point, _) in &review.inputs {
        if read::<Hash64>(&reservation(dir, *point), 4096)? != Some(binding) {
            return Err(error("POSITION input reservation missing or changed"));
        }
    }
    Ok(())
}

fn retain(base: &Path, id: Hash64, review: &Review, params: &Params, key: &ValidatorKey) -> Result<Transaction, CliError> {
    let (order, plan) = review.restore(params, id)?;
    let directory = base.join(id.to_string());
    let binding = digest(review)?;
    let journal = Journal::open(&directory, binding)?;
    // One writer per logical operation. Never recover a missing stage by
    // invoking the signer again, even after a lost acknowledgement.
    write_new_json(&directory.join("review.json"), review)?;
    for (point, _) in &review.inputs {
        write_new_json(&reservation(base, *point), &binding)?;
    }
    check_inputs(base, review)?;
    let Step::Fresh(pending) = journal.begin::<Packet>(STAGE, review, LIMIT)? else {
        return Err(error("POSITION operation already signed"));
    };
    if review.version == 2 {
        crate::paid_submission::grant_inventory::client_grant(review.genesis, &directory, STAGE, id, binding,
            review.inputs.iter().map(|i|i.0), false)?;
    }
    let tx = plan.sign(params, key, order)?;
    pending.complete(&Packet::new(&tx)?)?;
    let stored = journal.inspect::<Packet>(STAGE, review, LIMIT)?.ok_or_else(|| error("signed POSITION packet missing"))?;
    let reopened = stored.transaction(&plan)?;
    if hash(&tx) != hash(&reopened) {
        return Err(error("POSITION packet changed after signing"));
    }
    Ok(reopened)
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn submit(
    ctx: &Ctx,
    node: &NodeView,
    key: &ValidatorKey,
    order: Order,
    inputs: Vec<Input>,
    parent: Hash64,
    root: Option<Hash64>,
    what: &str,
    session: &kaspa_wrpc_client::client::ReadSession,
    epoch: Option<u64>,
) -> CliResult {
    let payer = Hash64::from_bytes(key.reward_spk_payload());
    let id = operation(payer, order)?;
    let base = base(order.genesis, true)?;
    let directory = base.join(id.to_string());
    let outcome = async {
        // Serialize reservations locally, and rely on durable no-clobber writes
        // for ownership after a crash. Never hold a directory lock over RPC.
        let plan = funding::plan(&node.params, payer, order, available(&base, unheld(order.genesis, inputs)?)?)?;
        let mut review = Review::new(&node.params, payer, order, &plan, parent, root, node.virtual_daa);
        review.version = 2;
        review.endpoint = Some(dispatch::endpoint(node)?);
        observation::check_before_send(node, &review, order, parent).await?;
        dispatch::verify_session(node, &review, session, epoch).await?;
        let tx = {
            let guard = File::open(&base).map_err(error)?;
            guard.try_lock().map_err(|_| error("POSITION journal is busy"))?;
            if directory.symlink_metadata().is_ok() {
                return Err(error("POSITION reservation exists; do not re-sign"));
            }
            let tx = retain(&base, id, &review, &node.params, key)?;
            let stamp = Stamp::new(id, &review, &tx)?;
            write_new_json(&directory.join("ready.json"), &stamp)?;
            tx
        };
        let stamp = Stamp::new(id, &review, &tx)?;
        dispatch::first(node, &review, order, &stamp, &tx, session, epoch, parent, root).await?;
        match ctx.output {
            crate::OutputFormat::Json => println!(
                "{}",
                json!({"ok":true,"submitted":true,"txid":tx.id(),
                "fee_sompi":review.fee,"move":what,"operation":id,"signedHash":stamp.signed_hash})
            ),
            _ => println!("submitted {} — {what} (fee {} sompi). POSITION receipt {id}", tx.id(), review.fee),
        }
        Ok(())
    }
    .await;
    outcome.map_err(|mut e: CliError| {
        e.msg = format!("{} (POSITION operation {id}, check with palw position-receipt --operation {id})", e.msg);
        e
    })
}

// A writer can crash before printing its operation ID. Discovery needs
// neither network access nor the signing key. Directory names identify
// reservations only; no signature or delivery status is inferred from them.
fn page(base: &Path, after: Option<Hash64>) -> Result<(Vec<Hash64>, Option<Hash64>), CliError> {
    const SIZE: usize = 64;
    let mut ids = std::collections::BTreeSet::new();
    for row in std::fs::read_dir(base).map_err(error)? {
        let row = row.map_err(error)?;
        let name = row.file_name();
        let Some(text) = name.to_str().filter(|s| s.len() == 128) else { continue };
        let Ok(id) = text.parse::<Hash64>() else { continue };
        if id.to_string() != text || after.is_some_and(|prev| id <= prev) || !row.file_type().map_err(error)?.is_dir() {
            continue;
        }
        ids.insert(id);
        if ids.len() > SIZE + 1 {
            ids.pop_last();
        }
    }
    let more = ids.len() > SIZE;
    if more {
        ids.pop_last();
    }
    let next = ids.last().copied().filter(|_| more);
    Ok((ids.into_iter().collect(), next))
}

pub(super) fn list(ctx: &Ctx, after: Option<Hash64>) -> CliResult {
    let net = ctx.network.parse().map_err(error)?;
    let params = crate::wallet::chain_params(ctx, net)?.0;
    let genesis = params.genesis.hash;
    let root = dirs::home_dir().ok_or_else(|| error("missing POSITION journal home"))?.join(".misaka-position-v1");
    let (operations, next) = if root.join(genesis.to_string()).try_exists().map_err(error)? {
        page(&base(genesis, false)?, after)?
    } else {
        (Vec::new(), None)
    };
    println!(
        "{}",
        json!({"network":params.net.to_string(),"genesis":genesis,"localOnly":true,
        "reservations":operations,"nextAfter":next})
    );
    Ok(())
}

pub(super) async fn receipt(ctx: &Ctx, id: Hash64, remember: bool) -> CliResult {
    for attempt in 0..2 {
        let node = crate::wallet::connect(ctx).await?;
        let session = node.client.read_session();
        let result = read_receipt(&node, id, remember).await;
        let current = node.client.same_read_session(&session);
        let _ = node.client.disconnect().await;
        if !current {
            // Re-open the configured endpoint (including genesis and import
            // checks) and the retained journal before re-reading any page.
            if attempt == 0 { continue; }
            return Err(error("POSITION receipt disconnected. Reconnect and repeat the review without re-signing."));
        }
        let (cursor, result, next, selected, credits) = result?;
        return deliver_receipt(cursor, result, next, selected, credits);
    }
    unreachable!()
}

type Receipt = (Option<comparison::Comparison>, Value,
    Option<comparison::Update>, Option<Acceptance>, Option<CreditHistory>);

fn submission_stage(directory: &Path, stamp: &Stamp) -> Result<&'static str, CliError> {
    let dispatch = read::<Stamp>(&directory.join("dispatch.json"), 4096)?;
    let ack = read::<Stamp>(&directory.join("ack.json"), 4096)?;
    let ready = read::<Stamp>(&directory.join("ready.json"), 4096)?;
    if ready.as_ref().is_some_and(|s| s != stamp) {
        return Err(error("inconsistent POSITION first dispatch record"));
    }
    match (dispatch.as_ref(), ack.as_ref()) {
        (Some(d), Some(a)) if d == stamp && a == stamp => Ok("rpc-acknowledged"),
        (Some(d), None) if d == stamp => Ok("dispatch-outcome-unknown"),
        (None, None) if ready.is_some() => Ok("signed-not-dispatched"),
        (None, None) => Ok("signed-no-dispatch-evidence"),
        _ => Err(error("inconsistent POSITION submission evidence")),
    }
}

fn load(base: &Path, directory: &Path, params: &Params, id: Hash64) -> Result<(Review, Order, Transaction, Stamp), CliError> {
    if !directory.symlink_metadata().map_err(error)?.is_dir() {
        return Err(error("invalid POSITION receipt directory"));
    }
    let review: Review = read(&directory.join("review.json"), MAX_REQUEST)?.ok_or_else(|| error("missing POSITION review"))?;
    let (order, plan) = review.restore(params, id)?;
    let journal = Journal::resume(directory, digest(&review)?)?;
    check_inputs(base, &review)?;
    let packet: Packet =
        journal.inspect(STAGE, &review, LIMIT)?.ok_or_else(|| error("POSITION packet unavailable; preserve the reservation"))?;
    let tx = packet.transaction(&plan)?;
    let stamp = Stamp::new(id, &review, &tx)?;
    Ok((review, order, tx, stamp))
}

async fn read_receipt(node: &NodeView, id: Hash64, remember: bool) -> Result<Receipt, CliError> {
    let base = base(node.params.genesis.hash, false)?;
    let directory = base.join(id.to_string());
    let (review, order, tx, stamp) = load(&base, &directory, &node.params, id)?;
    let stage = submission_stage(&directory, &stamp)?;
    let attempt = dispatch::attempt(&directory, &review, &stamp)?;
    if (stage == "signed-not-dispatched" && review.version != 2)
        || (attempt.is_some() && !matches!(stage, "dispatch-outcome-unknown" | "rpc-acknowledged"))
        || (review.version == 2 && stage == "rpc-acknowledged" && attempt.is_none())
    {
        return Err(error("POSITION packet lost its dispatch evidence. Preserve the packet and reservations."));
    }
    if remember && matches!(order.side, Side::Buy { .. } | Side::Sell { .. } | Side::ClaimLegacy) {
        return Err(error("settlement comparisons require a nonce-bearing POSITION action"));
    }
    let verify = || (review.version == 2).then(|| {
        crate::paid_submission::grant_inventory::client_held(review.genesis, &directory, STAGE, id, stamp.review,
            review.inputs.iter().map(|i| i.0)).ok().map(|_| true)
    }).flatten();
    let held = verify();
    let comparable = !matches!(order.side, Side::Buy { .. } | Side::Sell { .. } | Side::ClaimLegacy);
    let cursor = comparable.then(|| comparison::Comparison::open(&directory, node, &stamp)).transpose()?;
    let original = review.root.map(|root| (review.parent, root));
    let previous = cursor.as_ref().map_or(original, |record| record.previous(original));
    let saved = cursor.as_ref().and_then(comparison::Comparison::checkpoint);
    let prior = cursor.as_ref().and_then(comparison::Comparison::previous_acceptance);
    let (mut result, next, selected) = observation::observe(node, &review, order, &stamp, stage, &tx, previous, saved.as_ref(), prior).await?;
    // A long history walk can span the original submitter's dispatch or
    // acknowledgement. Never pair newer ledger data with a stale stage.
    let (_, _, _, reopened) = load(&base, &directory, &node.params, id)?;
    if reopened != stamp || verify() != held || submission_stage(&directory, &stamp)? != stage || dispatch::attempt(&directory, &review, &stamp)? != attempt {
        return Err(error("POSITION submission changed during review. Repeat the read without sending."));
    }
    result["inputReservationVerified"] = json!(held);
    result["transportAttempt"] = json!(attempt);
    result["originalEndpointMatches"] = json!(review.endpoint.map(|e| dispatch::endpoint(node).map(|now| e == now)).transpose()?);
    let mut credits = None;
    if let Some(saved_cursor) = cursor.as_ref() {
        if !result["settlement"].is_null() {
            credits = saved_cursor.compare_credits(&mut result, next.is_some())?;
        }
        let verified = result["acceptanceComparison"]["status"] != "historyUnavailable";
        result["acceptanceComparison"]["lastWithdrawn"] = json!(saved_cursor.last_withdrawn(selected,verified));
        result["comparisonMode"] = json!(if remember { "remember" } else { "read-only" });
    }
    if remember {
        result["comparisonCheckpoint"] = json!({
            "previous":previous, "next":next.map(|p| p.anchor()), "retainedPrevious":next.is_none(),
            "previousSnapshotSaved":saved.is_some(), "previousSnapshotMatched":saved.is_some() && next.is_some(),
        });
    }
    Ok((cursor, result, if remember { next } else { None }, selected, credits))
}

fn deliver_receipt(
    cursor: Option<comparison::Comparison>, result: Value,
    next: Option<comparison::Update>, selected: Option<Acceptance>, credits: Option<CreditHistory>,
) -> CliResult {
    if let Some(cursor) = cursor {
        // Do not advance past a removed fill if the consumer never receives
        // its comparison. A failed publication can be read again.
        use std::io::Write;
        cursor.commit_with_credits(next, selected, credits, || {
            let mut out = std::io::stdout().lock();
            writeln!(out, "{result}").and_then(|_| out.flush()).map_err(error)
        })?;
    } else {
        println!("{result}");
    }
    Ok(())
}
