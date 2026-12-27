//! Dispatch is independent of signing. The only process that may create
//! ready.json is the original writer after retaining and verifying the packet.
//! Absence of dispatch.json by itself never permits another attempt.
use super::*;
use kaspa_addresses::{Address, Version};
use kaspa_wrpc_client::client::ReadSession;

pub(super) fn endpoint(node: &NodeView) -> Result<Hash64, CliError> {
    let url = node.client.url().filter(|s| !s.is_empty()).ok_or_else(|| error("missing POSITION destination"))?;
    digest(&("position-wrpc-v1", url))
}

pub(super) async fn verify_session(
    node: &NodeView, review: &Review, session: &ReadSession, epoch: Option<u64>,
) -> CliResult {
    let (status, server) = tokio::try_join!(
        node.client.get_palw_node_status(),
        node.client.get_server_info(),
    ).map_err(rpc_failure)?;
    crate::wallet::node_import_verdict(&node.params, &status)?;
    if !server.is_synced || server.network_id != node.params.net || server.virtual_daa_score != node.virtual_daa
        || status.genesis_hash != review.genesis.to_string()
        || status.consensus_params_id != review.rules || status.consensus_schedule_id != review.schedule
        || status.import_session_available.then_some(status.import_session_epoch) != epoch
        || Some(endpoint(node)?) != review.endpoint
        || !node.client.same_read_session(session)
    {
        return Err(error("POSITION destination, session or import generation changed. Review the original operation."));
    }
    Ok(())
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Attempt {
    operation: Hash64,
    packet: Hash64,
    endpoint: Hash64,
    parent: Hash64,
    root: Option<Hash64>,
    daa: u64,
    attempt: u8,
    remaining: u8,
}

impl Attempt {
    fn new(stamp: &Stamp, endpoint: Hash64, parent: Hash64, root: Option<Hash64>, daa: u64) -> Result<Self, CliError> {
        Ok(Self { operation: stamp.operation, packet: digest(stamp)?, endpoint, parent, root, daa, attempt: 1, remaining: 0 })
    }
}

pub(super) fn attempt(dir: &Path, review: &Review, stamp: &Stamp) -> Result<Option<Attempt>, CliError> {
    let value = read::<Attempt>(&dir.join("attempt.json"), 4096)?;
    if let Some(a) = &value {
        if review.endpoint != Some(a.endpoint)
            || a.parent == Hash64::default()
            || a.root == Some(Hash64::default())
            || a.daa < review.daa
            || a.root.is_some() != review.root.is_some()
            || (a.parent == review.parent && a.root != review.root)
            || *a != Attempt::new(stamp, a.endpoint, a.parent, a.root, a.daa)?
        {
            return Err(error("POSITION transport record differs from its packet or destination"));
        }
    }
    Ok(value)
}

fn consume(directory: &Path, stamp: &Stamp, record: &Attempt) -> CliResult {
    let guard = File::open(directory).map_err(error)?;
    guard.try_lock().map_err(|_| error("POSITION dispatch is busy"))?;
    if submission_stage(directory, stamp)? != "signed-not-dispatched" {
        return Err(error("no unused POSITION dispatch grant; inspect the original receipt"));
    }
    // persist_noclobber + file and directory sync. A crash from this point
    // until acknowledgment leaves an uncertain attempt, never a new grant.
    write_new_json(&directory.join("dispatch.json"), stamp)?;
    write_new_json(&directory.join("attempt.json"), record)?;
    std::fs::remove_file(directory.join("ready.json")).map_err(error)?;
    guard.sync_all().map_err(error)
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn first(
    node: &NodeView, review: &Review, order: Order, stamp: &Stamp, tx: &Transaction, session: &ReadSession,
    epoch: Option<u64>, parent: Hash64, root: Option<Hash64>,
) -> CliResult {
    let base = base(review.genesis, false)?;
    let directory = base.join(stamp.operation.to_string());
    if *stamp != Stamp::new(operation(review.payer, order)?, review, tx)?
        || node.virtual_daa < review.daa || (parent == review.parent && review.root != root)
        || root.is_some() != review.root.is_some() || parent == Hash64::default() || root == Some(Hash64::default())
    {
        return Err(error("POSITION dispatch review moved backwards or differs at the same parent"));
    }
    // Re-read the same mature, unreserved inputs after signing, including
    // pending change and competing spends. Never fund a retained packet anew.
    let address = Address::new(node.params.prefix(), Version::PubKeyHashMlDsa87, &review.payer.as_bytes());
    let coins = crate::wallet::page_all(node, &address).await?;
    let pending = node.client.get_mempool_entries_by_addresses(vec![address], true, false).await.map_err(rpc_failure)?;
    for (point, old) in &review.inputs {
        // The CLI wallet labels our own durable reservation as reserved.
        // Require its exact binding below, and independently exclude node
        // reservations and all competing mempool spends, including orphans.
        let expected = kaspa_rpc_core::RpcTransactionOutpoint::from(*point);
        if pending.iter().flat_map(|group| group.sending.iter().chain(&group.receiving))
            .any(|entry| entry.transaction.inputs.iter().any(|i| i.previous_outpoint == expected))
        {
            return Err(error("original POSITION input already spending"));
        }
        match coins.iter().find(|c| c.outpoint == *point) {
            Some(c) if c.reserved && !c.bonded && c.mature && c.entry.amount == old.amount
                && c.entry.is_coinbase == old.is_coinbase && c.entry.script_public_key == old.script_public_key
                && (old.block_daa_score == 0 || old.block_daa_score == c.entry.block_daa_score) => (),
            None if old.block_daa_score == 0 && !old.is_coinbase => (),
            _ => return Err(error("original POSITION funding unavailable or immature")),
        }
    }
    observation::check_before_send(node, review, order, parent).await?;
    verify_session(node, review, session, epoch).await?;
    check_inputs(&base, review)?;
    crate::paid_submission::grant_inventory::client_grant(review.genesis, &directory, STAGE, stamp.operation, stamp.review,
        review.inputs.iter().map(|i|i.0), true)?;
    let record = Attempt::new(stamp, endpoint(node)?, parent, root, node.virtual_daa)?;
    consume(&directory, stamp, &record)?;
    if !node.client.same_read_session(session) {
        return Err(error("POSITION session lost after dispatch reservation; inspect the original receipt"));
    }
    crate::palw_model::send_move(node, tx).await?;
    if !node.client.same_read_session(session) {
        return Err(error("POSITION acknowledgment session changed; inspect the original receipt"));
    }
    write_new_json(&directory.join("ack.json"), stamp)
}

pub(in crate::palw_position) async fn resume(node: &NodeView, id: Hash64) -> CliResult {
    let session = node.client.read_session();
    let base = base(node.params.genesis.hash, false)?;
    let directory = base.join(id.to_string());
    let (review, order, tx, stamp) = load(&base, &directory, &node.params, id)?;
    if review.endpoint != Some(endpoint(node)?) || submission_stage(&directory, &stamp)? != "signed-not-dispatched"
        || attempt(&directory, &review, &stamp)?.is_some()
        || matches!(order.side, Side::ClaimLegacy | Side::Buy { .. } | Side::Sell { .. })
        || active_book(&node.params, review.daa)? != active_book(&node.params, node.virtual_daa)?
        || node.params.palw_tx_profile_at(review.daa).map(|p| p.id())
            != node.params.palw_tx_profile_at(node.virtual_daa).map(|p| p.id())
    {
        return Err(error("POSITION destination, contract or dispatch evidence does not permit resumption"));
    }
    let epoch = publication_epoch(node).await?;
    let tip = observation::unsubmitted(node, &review, &stamp, &session, epoch).await?;
    refreshed_daa(node, tip, order.deadline, Some(node.virtual_daa)).await?;
    let (what, parent, quote) = review_nonce_order(node, review.payer, order).await?;
    if tip != parent || quote.root().is_none() {
        return Err(error("POSITION review changed before first dispatch"));
    }
    first(node, &review, order, &stamp, &tx, &session, epoch, parent, quote.root()).await?;
    println!("{}", json!({"operation":id,"txid":stamp.txid,"signedHash":stamp.signed_hash,
        "submitted":true,"reusedOriginal":true,"move":what,"reviewParent":review.parent,
        "dispatchParent":parent,"dispatchRoot":quote.root(),"remainingAttempts":0}));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> (Stamp, Attempt) {
        let h = Hash64::from_u64_word;
        let stamp = Stamp { operation: h(1), review: h(2), txid: h(3), signed_hash: h(4) };
        let record = Attempt::new(&stamp, h(5), h(6), Some(h(7)), 10).unwrap();
        (stamp, record)
    }

    #[test]
    fn no_dispatch_record_does_not_issue_or_restore_a_grant() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let (stamp, record) = sample();
        assert!(consume(path, &stamp, &record).is_err());
        write_new_json(&path.join("ready.json"), &stamp).unwrap();
        let (mut other, _) = sample();
        other.signed_hash = Hash64::from_u64_word(8);
        assert!(consume(path, &other, &record).is_err());
        consume(path, &stamp, &record).unwrap();
        assert_eq!(submission_stage(path, &stamp).unwrap(), "dispatch-outcome-unknown");
        assert!(consume(path, &stamp, &record).is_err());
        std::fs::remove_file(path.join("dispatch.json")).unwrap();
        assert!(consume(path, &stamp, &record).is_err());
    }

    #[test]
    fn two_resumers_cannot_consume_the_same_first_dispatch() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let (stamp, record) = sample();
        write_new_json(&path.join("ready.json"), &stamp).unwrap();
        std::thread::scope(|scope| {
            let a = scope.spawn(|| consume(path, &stamp, &record).is_ok());
            let b = scope.spawn(|| consume(path, &stamp, &record).is_ok());
            assert_ne!(a.join().unwrap(), b.join().unwrap());
        });
    }
}
