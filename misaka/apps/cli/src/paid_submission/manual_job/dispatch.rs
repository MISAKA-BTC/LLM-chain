//! First handoff of a retained signed Job or operator enrollment. A socket
//! response never proves selected acceptance. No timeout replenishes a grant.
use super::super::{signing_journal::read, write_new_json};
use super::{CliError, Hash64, MAX_BYTES, STEP, Transaction, digest, error};
use crate::{CliResult, wallet::NodeView};
use kaspa_rpc_core::api::rpc::RpcApi;
use kaspa_wrpc_client::client::ReadSession;
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    path::{Path, PathBuf},
};

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Destination {
    version: u8,
    purpose: String,
    subject: Hash64,
    genesis: Hash64,
    parameters: String,
    schedule: String,
    endpoint: Hash64,
    parent: Hash64,
    header_commitment: Hash64,
    native_post_state: Option<Hash64>,
    import_epoch: Option<u64>,
}

impl Destination {
    pub(crate) fn endpoint_digest(&self) -> Hash64 {
        self.endpoint
    }

    pub(crate) fn require_wallet(&self, scope: Hash64, genesis: Hash64, parent: Hash64) -> CliResult {
        if self.version != 1 || self.purpose != "ordinary-wallet-send-v1" || self.subject != scope
            || self.genesis != genesis || self.parent != parent || self.native_post_state.is_some() {
            return Err(error("saved wallet destination differs from the original request"));
        }
        Ok(())
    }

    pub(crate) async fn capture(
        node: &NodeView,
        session: &ReadSession,
        purpose: &str,
        subject: Hash64,
        parent: Hash64,
        post: Option<Hash64>,
    ) -> Result<Self, CliError> {
        let client = &node.client;
        let status = client.get_palw_node_status().await.map_err(error)?;
        crate::wallet::node_import_verdict(&node.params, &status)?;
        let block = client.get_block(parent, false).await.map_err(error)?;
        let header = kaspa_consensus_core::header::Header::try_from(&block.header).map_err(error)?;
        let info = client.get_server_info().await.map_err(error)?;
        let url = client.url().filter(|s| !s.is_empty()).ok_or_else(|| error("missing service destination"))?;
        if !info.is_synced
            || info.network_id != node.params.net
            || info.virtual_daa_score != node.virtual_daa
            || status.genesis_hash != node.params.genesis.hash.to_string()
            || status.consensus_params_id != node.params.consensus_params_id().to_string()
            || status.consensus_schedule_id != node.params.consensus_schedule_id().to_string()
            || block.header.hash != parent
            || kaspa_consensus_core::hashing::header::hash(&header) != parent
            || !block.verbose_data.is_some_and(|v| v.is_chain_block && v.hash == parent)
            || post == Some(Hash64::default())
            || client.get_sink().await.map_err(error)?.sink != parent
            || !client.same_read_session(session)
        {
            return Err(error("service contract, selected parent or connection changed; retain the original packet"));
        }
        Ok(Self {
            version: 1,
            purpose: purpose.into(),
            subject,
            genesis: node.params.genesis.hash,
            parameters: status.consensus_params_id,
            schedule: status.consensus_schedule_id,
            endpoint: digest(&("service-wrpc-v1", url))?,
            parent,
            header_commitment: block.header.palw_state_root,
            native_post_state: post,
            import_epoch: status.import_session_available.then_some(status.import_session_epoch),
        })
    }

    pub(crate) fn require_epoch(&self, epoch: &serde_json::Value) -> CliResult {
        if self.import_epoch.is_none() || *epoch != serde_json::json!(self.import_epoch.map(|n| n.to_string())) {
            return Err(error("missing or inconsistent resident Job import generation"));
        }
        Ok(())
    }

    pub(crate) async fn check(&self, node: &NodeView, session: &ReadSession) -> CliResult {
        if Self::capture(node, session, &self.purpose, self.subject, self.parent, self.native_post_state).await? != *self {
            return Err(error("service destination or import changed; repeat the selected review"));
        }
        Ok(())
    }
}

#[derive(PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Record {
    destination: Destination,
    binding: Hash64,
    signed_packet: Hash64,
    attempt: u8,
    remaining: u8,
}

pub(super) fn directory(output: &Path) -> PathBuf {
    let mut name = output.as_os_str().to_owned();
    name.push(".job-signatures");
    name.into()
}

pub(crate) struct Handoff {
    path: PathBuf,
    record: Record,
}

impl Handoff {
    pub(super) fn new(output: &Path, destination: Destination, binding: Hash64, bytes: &[u8]) -> Result<Self, CliError> {
        Ok(Self {
            path: directory(output),
            record: Record { destination, binding, signed_packet: digest(&(STEP, bytes))?, attempt: 1, remaining: 0 },
        })
    }

    pub(crate) fn wallet(path: &Path, destination: Destination, binding: Hash64, tx: &Transaction) -> Result<Self, CliError> {
        let signed_packet = digest(&("ordinary-wallet-send-v1", borsh::to_vec(tx).map_err(error)?))?;
        Ok(Self { path: path.to_owned(), record: Record { destination, binding, signed_packet, attempt: 1, remaining: 0 } })
    }

    pub(crate) fn state(&self) -> Result<&'static str, CliError> {
        let (status, current) = stage(&self.path)?;
        if current != self.record {
            return Err(error("saved dispatch does not identify this signed payment"));
        }
        Ok(status)
    }

    pub(crate) async fn wallet_send(
        &self, node: &NodeView, session: &ReadSession, tx: &Transaction,
        publication: &kaspa_rpc_core::market_position::PositionPublication, claim_payment: impl FnOnce() -> CliResult,
    ) -> CliResult {
        let d = &self.record.destination;
        if d.purpose != "ordinary-wallet-send-v1"
            || Self::wallet(&self.path, d.clone(), self.record.binding, tx)?.record != self.record
        {
            return Err(error("saved wallet dispatch differs from original signed packet"));
        }
        d.check(node, session).await?;
        if &crate::wallet::send_publication(node, d.parent).await? != publication || !node.client.same_read_session(session) {
            return Err(error("wallet publication or connection changed during input review; retain the original packet"));
        }
        // Never spend a first-dispatch right on failed destination checks.
        // The external claim cannot be rolled back by restoring this folder.
        claim_payment()?;
        self.submit_once(node, session, tx).await
    }

    // Only the original writer calls this, after completing its signing journal.
    pub(crate) fn ready(&self) -> CliResult {
        write_new_json(&self.path.join("ready.json"), &self.record)
    }

    fn consume(&self) -> CliResult {
        let dir = File::open(&self.path).map_err(error)?;
        dir.try_lock().map_err(|_| error("service dispatch busy"))?;
        let ready = self.path.join("ready.json");
        if read::<Record>(&ready, 8192)?.as_ref() != Some(&self.record)
            || read::<Destination>(&self.path.join("destination.json"), 8192)?.as_ref() != Some(&self.record.destination)
            || read::<Record>(&self.path.join("ack.json"), 8192)?.is_some()
            || read::<serde_json::Value>(&self.path.join("service-dispatch.json"), 8192)?.is_some()
        {
            return Err(error("no matching unused service dispatch grant; reconcile the original operation"));
        }
        write_new_json(&self.path.join("dispatch.json"), &self.record)?;
        std::fs::remove_file(ready).map_err(error)?;
        dir.sync_all().map_err(error)
    }

    pub(crate) async fn send(self, node: &NodeView, session: &ReadSession, output: &Path, tx: &Transaction) -> CliResult {
        self.send_checked(node,session,output,tx,|| Ok(())).await
    }

    pub(crate) async fn send_checked<G: Send>(
        self, node: &NodeView, session: &ReadSession, output: &Path, tx: &Transaction,
        before_dispatch: impl FnOnce() -> Result<G,CliError>,
    ) -> CliResult {
        crate::wallet::ordinary_locks::lifecycle_signed(node, tx).await?;
        self.record.destination.check(node, session).await?;
        let bytes = crate::natural_target::read_bounded(output, MAX_BYTES)?;
        if directory(output) != self.path
            || bytes != borsh::to_vec(tx).map_err(error)?
            || digest(&(STEP, &bytes))? != self.record.signed_packet
        {
            return Err(error("service packet changed before handoff"));
        }
        self.consume_checked(|| {
            let guard = before_dispatch()?;
            if !node.client.same_read_session(session) {
                return Err(error("connection changed during the final site review"));
            }
            Ok(guard)
        })?;
        self.submit_reserved(node, session, tx).await
    }

    fn consume_checked<G>(&self, check: impl FnOnce() -> Result<G, CliError>) -> CliResult {
        let _guard = check()?;
        self.consume()
    }

    async fn submit_once(&self, node: &NodeView, session: &ReadSession, tx: &Transaction) -> CliResult {
        self.consume()?;
        self.submit_reserved(node, session, tx).await
    }

    async fn submit_reserved(&self, node: &NodeView, session: &ReadSession, tx: &Transaction) -> CliResult {
        if !node.client.same_read_session(session) {
            return Err(error("connection changed after dispatch reservation; reconcile the original packet"));
        }
        let id = node.client.submit_transaction(tx.into(), false).await.map_err(|e| {
            CliError::connection(format!(
                "submission outcome unknown for {}: {e}. Reconcile the saved packet; do not sign or send again",
                tx.id()
            ))
        })?;
        if id != tx.id() || !node.client.same_read_session(session) {
            return Err(error("acknowledgment does not match the original session or transaction"));
        }
        let guard = File::open(&self.path).map_err(error)?;
        guard.try_lock().map_err(|_| error("receipt busy after RPC response; preserve dispatch"))?;
        write_new_json(&self.path.join("ack.json"), &self.record)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delivery_review_reopens_only_the_exact_completed_packet_without_replenishing_dispatch() {
        use super::super::{delivery_inputs, retain_delivery_inputs};
        use crate::paid_submission::signing_journal::{Journal, Step};
        use kaspa_consensus_core::{subnets::SUBNETWORK_ID_PALW_LIFECYCLE, tx::{TransactionInput, TransactionOutpoint}};
        let dir = tempfile::tempdir().unwrap();
        let packet = dir.path().join("job");
        let path = directory(&packet);
        let h = Hash64::from_u64_word;
        let dest = Destination {
            version: 1, purpose: "review-job-v2".into(), subject: h(1), genesis: h(2),
            parameters: "p".into(), schedule: "s".into(), endpoint: h(3), parent: h(4),
            header_commitment: h(5), native_post_state: None, import_epoch: Some(7),
        };
        let binding = h(8);
        let journal = Journal::open(&path, binding).unwrap();
        let exact = || reviewed_packet(&packet, h(2), h(1), h(4), binding);
        assert!(delivery_inputs::<u64>(&packet).is_err());
        retain_delivery_inputs(&packet, &12u64).unwrap();
        assert!(retain_delivery_inputs(&packet, &13u64).is_err());
        assert_eq!(delivery_inputs::<u64>(&packet).unwrap(), 12);
        write_new_json(&path.join("destination.json"), &dest).unwrap();
        let Step::Fresh(pending) = journal.begin::<Vec<u8>>(STEP, &binding, MAX_BYTES * 5).unwrap() else { panic!() };
        let input = TransactionInput::new(TransactionOutpoint::new(h(6), 1), vec![1], 0, 0);
        let tx = Transaction::new(0, vec![input], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, vec![1]);
        let bytes = borsh::to_vec(&tx).unwrap();
        std::fs::write(&packet, &bytes).unwrap();
        assert!(exact().is_err());
        pending.complete(&bytes).unwrap();
        assert_eq!(exact().unwrap().id(),tx.id());
        assert!(reviewed_packet(&packet, h(2), h(1), h(4), h(9)).is_err());
        assert!(reviewed_packet(&packet, h(2), h(1), h(7), binding).is_err());
        let handoff = Handoff::new(&packet, dest, binding, &bytes).unwrap();
        handoff.ready().unwrap();
        handoff.consume().unwrap();
        assert_eq!(exact().unwrap().id(), tx.id());
        assert!(handoff.consume().is_err());
        std::fs::write(&packet, [0]).unwrap();
        assert!(exact().is_err());
    }

    #[test]
    fn dispatch_evidence_is_monotonic_even_if_ready_survives() {
        let tmp = tempfile::tempdir().unwrap();
        let h = Hash64::from_u64_word;
        let dest = Destination {
            version: 1,
            purpose: "ordinary-wallet-send-v1".into(),
            subject: h(1),
            genesis: h(2),
            parameters: "p".into(),
            schedule: "s".into(),
            endpoint: h(3),
            parent: h(4),
            header_commitment: h(5),
            native_post_state: None,
            import_epoch: Some(7),
        };
        let handoff = Handoff::new(&tmp.path().join("payment"), dest, h(8), &[1, 2]).unwrap();
        std::fs::create_dir(&handoff.path).unwrap();
        assert!(handoff.state().is_err());
        handoff.ready().unwrap();
        assert_eq!(handoff.state().unwrap(), "signed-not-dispatched");
        write_new_json(&handoff.path.join("dispatch.json"), &handoff.record).unwrap();
        assert_eq!(handoff.state().unwrap(), "dispatch-outcome-unknown");
        std::fs::remove_file(handoff.path.join("ready.json")).unwrap();
        write_new_json(&handoff.path.join("ack.json"), &handoff.record).unwrap();
        assert_eq!(handoff.state().unwrap(), "rpc-acknowledged");
    }

    #[test]
    fn service_handoff_requires_positive_evidence_and_consumes_once_even_without_ack() {
        let tmp = tempfile::tempdir().unwrap();
        let h = Hash64::from_u64_word;
        let dest = Destination {
            version: 1,
            purpose: "offer".into(),
            subject: h(1),
            genesis: h(2),
            parameters: "p".into(),
            schedule: "s".into(),
            endpoint: h(3),
            parent: h(4),
            header_commitment: h(5),
            native_post_state: Some(h(6)),
            import_epoch: Some(7),
        };
        let packet = tmp.path().join("offer");
        let reload = || Handoff::new(&packet, dest.clone(), h(8), &[1, 2]).unwrap();
        let first = reload();
        std::fs::create_dir(&first.path).unwrap();
        write_new_json(&first.path.join("destination.json"), &dest).unwrap();
        assert!(first.consume().is_err());
        first.ready().unwrap();
        let mut changed = reload();
        changed.record.destination.endpoint = h(10);
        assert!(changed.consume().is_err());
        assert!(Handoff::new(&packet, dest.clone(), h(8), &[1, 3]).unwrap().consume().is_err());
        assert!(reload().consume_checked(|| Err::<(),_>(error("meter unavailable"))).is_err());
        assert_eq!(reload().state().unwrap(), "signed-not-dispatched");
        reload().consume_checked(|| Ok(())).unwrap();
        assert!(reload().consume().is_err());
        // A crash after creating the attempt but before clearing ready
        // cannot turn the stale record into another dispatch opportunity.
        first.ready().unwrap();
        assert!(reload().consume().is_err());
    }
}

fn stage(dir: &Path) -> Result<(&'static str, Record), CliError> {
    observed_stage(dir)?.ok_or_else(|| error("missing service dispatch evidence; preserve the original grant"))
}

fn observed_stage(dir: &Path) -> Result<Option<(&'static str, Record)>, CliError> {
    let ready = read::<Record>(&dir.join("ready.json"), 8192)?;
    let attempt = read::<Record>(&dir.join("dispatch.json"), 8192)?;
    let ack = read::<Record>(&dir.join("ack.json"), 8192)?;
    match (ready, attempt, ack) {
        (None, None, None) => Ok(None),
        (Some(r), None, None) => Ok(Some(("signed-not-dispatched", r))),
        (r, Some(d), None) if r.as_ref().is_none_or(|r| r == &d) => Ok(Some(("dispatch-outcome-unknown", d))),
        (None, Some(d), Some(a)) if d == a => Ok(Some(("rpc-acknowledged", d))),
        _ => Err(error("service dispatch evidence incomplete or legacy; preserve grants and reconcile the original packet")),
    }
}

mod recovery;
pub(crate) use recovery::restore;

pub(super) fn reviewed_packet(
    output: &Path,
    genesis: Hash64,
    subject: Hash64,
    parent: Hash64,
    binding: Hash64,
) -> Result<Transaction, CliError> {
    let saved = recovery::load(output, true)?;
    let d = &saved.destination;
    if saved.binding != binding || d.purpose != "review-job-v2" || d.genesis != genesis || d.subject != subject || d.parent != parent {
        return Err(error("delivery inputs, plan or original site set differ from the completed Job journal"));
    }
    Ok(saved.tx)
}

pub(crate) async fn receipt(ctx: &crate::node::Ctx, output: &Path, remember: bool) -> CliResult {
    use serde_json::json;
    let dir = directory(output);
    let saved = recovery::load(output, true)?;
    let d = &saved.destination;
    let tx = &saved.tx;
    let node = crate::wallet::connect(ctx).await?;
    let session = node.client.read_session();
    let endpoint = node.client.url().filter(|s| !s.is_empty()).ok_or_else(|| error("missing service observer"))?;
    if d.genesis != node.params.genesis.hash
        || d.parameters != node.params.consensus_params_id().to_string()
        || d.schedule != node.params.consensus_schedule_id().to_string()
    {
        return Err(error("service packet belongs to a different network or schedule"));
    }
    let header = node.client.get_block(d.parent, false).await.map_err(error)?.header;
    let verified = kaspa_consensus_core::header::Header::try_from(&header).map_err(error)?;
    if header.hash != d.parent
        || kaspa_consensus_core::hashing::header::hash(&verified) != d.parent
        || header.palw_state_root != d.header_commitment
    {
        return Err(error("original service header commitment changed"));
    }
    let report = json!({"version":1,"kind":"service-packet-receipt","readOnly":true,
        "purpose":d.purpose,"subject":d.subject,"originalParent":d.parent,"originalHeaderCommitment":d.header_commitment,
        "originalPostState":d.native_post_state,"network":node.params.net.to_string(),"genesis":d.genesis,
        "originalEndpointMatches":digest(&("service-wrpc-v1",endpoint))? == d.endpoint,
        "submission":saved.status,"resendAuthorized":false,"purposeAccepted":null});
    crate::palw_position::service_acceptance(&node, &dir, d.subject, saved.binding, d.parent, tx, report, remember, || {
        let now = recovery::load(output, true)?;
        if now.status != saved.status || now.binding != saved.binding || now.destination != *d || now.bytes != saved.bytes
            || !node.client.same_read_session(&session) {
            return Err(error("service dispatch or observation changed during history review"));
        }
        Ok(())
    })
    .await
}

/// Only the immediate selected child commits the accepting block's own
/// post-state. A later generation is not evidence for the original operator.
pub(crate) async fn purpose(
    node: &NodeView,
    tx: &Transaction,
    parent: Hash64,
    accepting: Hash64,
    child: Option<Hash64>,
    subject: Hash64,
    report: &mut serde_json::Value,
) -> CliResult {
    use serde_json::json;
    let Some(child) = child else {
        report["purposeStatus"] = json!("awaiting-committing-child");
        return Ok(());
    };
    let Ok(view) = misaka_palw_sdk::state_carriage_rpc::fetch_state_carriage_v1(&node.client, &node.params, child).await else {
        report["purposeStatus"] = json!("committed-history-unavailable");
        return Ok(());
    };
    let block = node.client.get_block(child, false).await.map_err(error)?;
    let header = kaspa_consensus_core::header::Header::try_from(&block.header).map_err(error)?;
    if view.parent != accepting
        || block.header.hash != child
        || header.palw_state_root != view.committed_root
        || kaspa_consensus_core::hashing::header::hash(&header) != child
        || !block.verbose_data.is_some_and(|v| v.is_chain_block && v.hash == child)
    {
        return Err(error("receipt does not commit the exact selected acceptance"));
    }
    report["purposeObservation"] = json!({"committingBlock":child,"acceptedBlock":accepting,
        "stateRoot":view.state_root,"committedRoot":view.committed_root});
    report["purposeStatus"] = json!("original-unobserved");
    let detail = match report["purpose"].as_str() {
        Some("review-job-v2") => {
            let Some(row) = view.state.fast_cycle_offer(subject).map_err(error)? else { return Ok(()) };
            let body = row.offer.message().map_err(error)?;
            if row.id() != subject
                || row.offer.version != 2
                || row.offer.source_anchor != parent
                || row.accepted.block != accepting
                || !tx.payload.starts_with(&body)
                || tx.payload.len() != body.len() + 3 * kaspa_txscript::MLDSA87_SIG_LEN
            {
                return Err(error("accepted Job differs from the original signed offer"));
            }
            json!({"job":row.offer.job.id(),"lease":row.offer.lease,"offer":row.id(),
                "sequence":row.offer.cycle_sequence.to_string(),"reservation":row.reward_reservation})
        }
        Some("operator-enrollment-v2") => {
            use kaspa_consensus_core::palw_minimal_review_v1::operator;
            let body = operator::decode(&tx.payload).map_err(error)?;
            if body.id() != subject || body.source_parent != parent {
                return Err(error("operator enrollment differs from its review"));
            }
            let Some(row) = view.state.minimal_operator_head(body.bond).map_err(error)? else { return Ok(()) };
            if row.id() != subject {
                return Ok(());
            }
            if row.accepted.block != accepting
                || row.body != body
                || row.payload != tx.payload
                || operator::verify(&tx.payload, &row.bond_key).map_err(error)? != body
            {
                return Err(error("accepted operator registration differs from the retained original"));
            }
            json!({"registration":row.id(),"operator":body.operator_id,"generation":body.generation.to_string(),
                "active":body.active,"effectiveFromDaa":body.effective_from_daa.to_string()})
        }
        _ => return Err(error("unknown signed service purpose")),
    };
    report["purposeStatus"] = json!("selected-original");
    report["purposeReceipt"] = detail;
    report["purposeAccepted"] = json!(true);
    Ok(())
}
