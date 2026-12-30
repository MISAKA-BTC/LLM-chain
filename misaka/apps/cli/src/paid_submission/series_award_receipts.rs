//! Verify receipts for the local paid series without signing or relying on worker logs.
use super::super::{
    PaidCheckpointPin, SignedStage, check_paid_profile, contains_signed_group, error,
    selected_carriage, worker_sink,
};
use super::{ArchiveBinding, ArchiveDelivery, JobGuard, MinerInputs, Series, follow_on, registration_resume, signing_journal};
use crate::{CliError, CliResult, node::Ctx, wallet};
use kaspa_consensus_core::{
    Hash64, block::Block, hashing::tx::hash, palw_state_v2::PalwChainStateV2,
    palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
    palw_tb1::exec_close_carrier::{EXEC_CLOSE_CARRIER_TAG, ExecCloseCarrier},
    palw_tb1::qf1_original_carrier::TAG, tx::Transaction,
};
use serde_json::{Value, json};
use kaspa_rpc_core::{RpcBlock, api::rpc::RpcApi};
use misaka_palw_sdk::state_carriage_rpc::read_with_transport_retry;
use std::{collections::HashSet, path::Path};

#[path = "series_award_receipts/attempt.rs"]
mod attempt;
#[path = "series_award_receipts/duties.rs"]
mod duties;
#[path = "series_award_receipts/original.rs"]
pub(super) mod original;
#[path = "series_award_receipts/payments.rs"]
mod payments;
#[path = "series_award_receipts/peers.rs"]
mod peers;
pub(super) use peers::inspect;
#[path = "series_award_receipts/progress.rs"]
mod progress;
#[path = "series_award_receipts/successor.rs"]
mod successor;

fn check_authority(saved: &Value, genesis: Hash64, manifest: Hash64, count: usize) -> CliResult {
    if saved["version"] != 1 || saved["genesis"] != json!(genesis) || saved["manifest"] != json!(manifest)
        || saved["cwd"] != json!(std::env::current_dir().map_err(error)?)
        || saved["jobs"].as_array().map(Vec::len) != Some(count)
    {
        return Err(error("reward inspection differs from the retained miner series authority"));
    }
    Ok(())
}

// Only the core's selected Minimal projection supplies these fields. A
// debit scheduled for the next block is distinct from a committed debit,
// and neither alone proves the recipient spent or even received a UTXO.
fn include_minimal_issuance(
    settlement: &mut Value, facts: &Value, claim: Hash64, model: Hash64, block: Hash64, deferred: bool,
) -> CliResult {
    let Some(issued) = facts.get("minimalIssuance") else { return Ok(()) };
    if deferred || issued["claim"] != json!(claim) || issued["model"] != json!(model)
        || issued["awardBlock"] != json!(block) || issued["marketTerminal"] != settlement["marketTerminalBlock"]
    {
        return Err(error("Minimal issuance differs from selected claim, model, award or market"));
    }
    settlement["maturityBlock"] = issued["awardBlock"].clone();
    settlement["maturityDaa"] = issued["issuanceDaa"].clone();
    for key in ["actualIssuedSompi", "nominalSompi", "coinbasePending", "serviceDebitPending",
        "marketReserveDebitPending", "pendingServiceDebitSompi", "pendingMarketReserveDebitSompi",
        "serviceDebitSompi", "marketReserveDebitSompi", "expiryBurnSompi", "expectedCustody"]
    {
        settlement[key] = issued[key].clone();
    }
    Ok(())
}

// This exception is confined to a read-only review. Workers still require
// the complete accepted body before taking any action.
async fn review_source(node: &wallet::NodeView, state: &PalwChainStateV2, expected: Hash64) -> Result<Option<Block>, CliError> {
    if let Some(body) = state.qf1_retained_source_body(expected).map_err(error)? {
        return Ok(Some(body));
    }
    let rpc = read_with_transport_retry(|| node.client.get_block(expected, true)).await.map_err(error)?;
    checked_source(rpc, expected)
}

fn checked_source(rpc: RpcBlock, expected: Hash64) -> Result<Option<Block>, CliError> {
    if rpc.header.hash != expected || rpc.verbose_data.as_ref().is_some_and(|v| v.hash != expected) {
        return Err(error("reward source metadata differs from the selected block"));
    }
    if rpc.verbose_data.as_ref().is_some_and(|v| v.is_header_only) {
        if !rpc.transactions.is_empty() || !rpc.evm_payload.is_empty()
            || rpc.verbose_data.as_ref().is_some_and(|v| !v.transaction_ids.is_empty())
        {
            return Err(error("header-only reward source carries body data"));
        }
        // RpcHeader conversion recomputes the hash from the wire fields.
        let header = kaspa_consensus_core::header::Header::try_from(rpc.header).map_err(error)?;
        if header.hash != expected {
            return Err(error("header-only reward source differs from the selected block"));
        }
        return Ok(None);
    }
    if rpc.transactions.is_empty() {
        return Err(error("reward source omitted the requested transactions"));
    }
    let block = Block::try_from(rpc).map_err(error)?;
    kaspa_consensus_core::palw_tb1::verify_accepted_body(&block, expected)
        .map_err(|why| error(format!("invalid QF1 source body: {why:?}")))?;
    Ok(Some(block))
}

// A descendant has a separate publication. At the very same selected
// block, a known generation must agree even if the tip advances afterwards.
fn compatible_payment_cut(tip: Hash64, generation: Option<u64>, payment: &Value) -> bool {
    payment["selectedBlock"] != json!(tip) || generation.is_none_or(|g| payment["virtualGeneration"] == g.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(id: u64) -> Hash64 { Hash64::from_u64_word(id) }

    #[test]
    fn reward_target_inspection_never_creates_or_replaces_a_series_binding() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".follow-on-series.json");
        let expected = json!({"manifestSha256":"m","genesis":h(1),"target":{"claim":h(2),
            "originalSha256":"old","untilDaa":80},"workingDirectory":"/one"});
        let unsigned = TargetRecords::read(dir.path(), &expected).unwrap();
        let pin = dir.path().join(".follow-on-target.json");
        signing_journal::retain(&pin, &json!({"claim":h(2)}), 4096).unwrap();
        assert_eq!(TargetRecords::read(dir.path(), &expected).unwrap_err(), "target-authorization-changed");
        let worker = tempfile::tempdir().unwrap();
        signing_journal::retain(&worker.path().join("miner-series-authority.json"), &json!({"version":1}), 4096).unwrap();
        assert_eq!(TargetRecords::read(worker.path(), &expected).unwrap_err(), "target-authorization-changed");
        assert!(!path.exists());
        signing_journal::retain(&path, &expected, 16 << 10).unwrap();
        for key in ["manifestSha256", "genesis", "target", "workingDirectory"] {
            let mut other = expected.clone();
            other[key] = Value::Null;
            assert!(TargetRecords::read(dir.path(), &other).is_err());
        }
        let mut replacement = expected.clone();
        replacement["target"]["originalSha256"] = json!("new");
        assert!(TargetRecords::read(dir.path(), &replacement).is_err());
        assert_ne!(TargetRecords::read(dir.path(), &expected).unwrap(), unsigned);
    }

    #[test]
    fn reward_payment_republication_only_joins_a_matching_generation_at_the_same_tip() {
        let known = Some(9_007_199_254_740_993);
        let payment = json!({"selectedBlock":h(1),"virtualGeneration":"9007199254740993"});
        assert!(compatible_payment_cut(h(1), known, &payment));
        assert!(!compatible_payment_cut(h(1), Some(9_007_199_254_740_992), &payment));
        assert!(!compatible_payment_cut(h(1), known, &json!({"selectedBlock":h(1)})));
        assert!(compatible_payment_cut(h(1), None, &payment));
        assert!(compatible_payment_cut(h(2), Some(5), &payment));
    }

    #[test]
    fn only_an_explicit_header_only_reply_for_the_exact_selected_source_can_defer() {
        let mut header = kaspa_consensus_core::header::Header::from_precomputed_hash(Hash64::default(), vec![h(1)]);
        header.finalize();
        let expected = header.hash;
        let metadata = kaspa_rpc_core::RpcBlockVerboseData {
            hash: expected, selected_parent_hash: h(1), is_chain_block: false, blue_score: 0, difficulty: 1.0,
            transaction_ids: vec![], is_header_only: true, children_hashes: vec![], merge_set_blues_hashes: vec![],
            merge_set_reds_hashes: vec![], palw_merge_view: None, block_kind: String::new(), lane_class: String::new(), exec: None,
        };
        let rpc = RpcBlock { header: header.into(), transactions: vec![], verbose_data: Some(metadata), evm_payload: vec![] };
        assert!(checked_source(rpc.clone(), expected).unwrap().is_none());
        assert!(checked_source(rpc.clone(), h(7)).is_err());
        let mut forged = rpc.clone();
        forged.header.nonce ^= 1;
        assert!(checked_source(forged, expected).is_err());
        let mut stale = rpc.clone();
        stale.verbose_data.as_mut().unwrap().hash = h(2);
        assert!(checked_source(stale, expected).is_err());
        let mut empty = rpc.clone();
        empty.verbose_data.as_mut().unwrap().is_header_only = false;
        assert!(checked_source(empty.clone(), expected).is_err());
        empty.verbose_data = None;
        assert!(checked_source(empty, expected).is_err());
        let mut mixed = rpc;
        mixed.evm_payload.push(1);
        assert!(checked_source(mixed, expected).is_err());
    }

    #[test]
    fn minimal_series_keeps_pending_source_debits_distinct_from_selected_debits() {
        let mut settlement = json!({"marketTerminalBlock":h(4),"serviceDebitSompi":null});
        let original = settlement.clone();
        include_minimal_issuance(&mut settlement,&json!({"status":"matured"}),h(1),h(2),h(3),true).unwrap();
        assert_eq!(settlement,original);
        let mut facts = json!({"minimalIssuance":{
            "claim":h(1),"model":h(2),"awardBlock":h(3),"marketTerminal":h(4),
            "issuanceDaa":"9007199254740993","nominalSompi":"9007199254740999","actualIssuedSompi":"9007199254740997",
            "serviceDebitPending":false,"serviceDebitSompi":"2","marketReserveDebitPending":true,
            "pendingMarketReserveDebitSompi":"9007199254740995","marketReserveDebitSompi":null
        }});
        let merge = |settlement: &mut Value, facts: &Value| include_minimal_issuance(settlement,facts,h(1),h(2),h(3),false);
        assert!(include_minimal_issuance(&mut settlement,&facts,h(1),h(2),h(3),true).is_err());
        assert!(include_minimal_issuance(&mut settlement,&facts,h(1),h(5),h(3),false).is_err());
        merge(&mut settlement,&facts).unwrap();
        assert_eq!(settlement["maturityBlock"],json!(h(3)));
        assert_eq!(settlement["maturityDaa"],"9007199254740993");
        assert_eq!(settlement["actualIssuedSompi"],"9007199254740997");
        assert_eq!(settlement["pendingMarketReserveDebitSompi"],"9007199254740995");
        assert!(settlement["marketReserveDebitSompi"].is_null());
        let pending = facts.clone();
        facts["minimalIssuance"]["marketReserveDebitPending"] = json!(false);
        facts["minimalIssuance"]["marketReserveDebitSompi"] = json!("9007199254740995");
        facts["minimalIssuance"]["pendingMarketReserveDebitSompi"] = Value::Null;
        merge(&mut settlement,&facts).unwrap();
        assert_eq!(settlement["marketReserveDebitSompi"],"9007199254740995");
        assert!(settlement["pendingMarketReserveDebitSompi"].is_null());
        merge(&mut settlement,&pending).unwrap();
        assert!(settlement["marketReserveDebitSompi"].is_null());
    }

    #[test]
    fn reward_authority_rejects_a_different_manifest_genesis_or_job_count() {
        let mut saved = json!({"version":1,"genesis":h(1),"manifest":h(2),
            "cwd":std::env::current_dir().unwrap(),"jobs":[{},{}]});
        assert!(check_authority(&saved, h(1), h(2), 2).is_ok());
        assert!(check_authority(&saved, h(1), h(3), 2).is_err());
        assert!(check_authority(&saved, h(3), h(2), 2).is_err());
        assert!(check_authority(&saved, h(1), h(2), 1).is_err());
        saved["cwd"] = Value::Null;
        assert!(check_authority(&saved, h(1), h(2), 2).is_err());
    }

    #[test]
    fn reward_series_distinguishes_shared_close_from_repeated_work() {
        let first = Moe2AwardReference { claim:h(1), reservation:h(2), close:h(3), slot:0, attempt:[1;32] };
        let second = Moe2AwardReference { claim:h(4), reservation:h(5), slot:1, attempt:[2;32], ..first };
        let pair = |job, assignment| {
            let mut seen = Seen::default();
            assert!(seen.record(first, h(6)).is_ok());
            seen.record(job, assignment)
        };
        assert!(pair(second, h(7)).is_ok());
        assert!(pair(first, h(7)).is_err());
        assert!(pair(Moe2AwardReference { claim:first.claim, ..second }, h(7)).is_err());
        assert!(pair(Moe2AwardReference { reservation:first.reservation, ..second }, h(7)).is_err());
        assert!(pair(Moe2AwardReference { slot:first.slot, ..second }, h(7)).is_err());
        assert!(pair(second, h(6)).is_err());
    }

    #[test]
    fn reward_inspection_never_restores_or_accepts_a_replaced_registration() {
        let root = tempfile::tempdir().unwrap();
        let journal = root.path().join("journal.json");
        let output = root.path().join("registration.json");
        let stage = json!({"genesis":h(1),"pinned_block":h(2),"source_parent":h(3),"transactions":[]});
        std::fs::write(&journal, serde_json::to_vec(&stage).unwrap()).unwrap();
        assert_eq!(read_registration(&journal, &output).unwrap().source(), "retainedJournal");
        assert!(!output.exists());
        std::fs::copy(&journal, &output).unwrap();
        assert!(read_registration(&journal, &output).is_err());
        std::fs::remove_file(&output).unwrap();
        std::fs::hard_link(&journal, &output).unwrap();
        assert_eq!(read_registration(&journal, &output).unwrap().source(), "outbox");
    }

    #[test]
    fn absent_successor_keeps_local_reference_without_selecting_or_replacing_it() {
        let root=tempfile::tempdir().unwrap();
        let state=kaspa_consensus_core::palw_state_v2::PalwChainStateV2::genesis();
        let selector=super::super::Assignment::Successor{successor_of:h(2)};
        let registration=root.path().join("registration.json");
        let name=blake2b_simd::blake2b(b"registration.json").to_hex();
        let path=root.path().join(format!(".palw-successor-{name}.json"));
        let bytes=serde_json::to_vec(&json!({"genesis":h(1),"predecessor":h(2),"assignment":h(3),"authority":h(4)})).unwrap();
        std::fs::write(&path,&bytes).unwrap();
        assert_eq!(retained_assignment(&state,h(1),selector,&registration,None).unwrap(),(h(3),false));
        let pin = |authority| serde_json::from_value::<super::super::AssignmentPin>(
            json!({"genesis":h(1),"assignment":h(3),"authority":authority})).unwrap();
        assert_eq!(retained_assignment(&state,h(1),selector,&registration,Some(&pin(h(4)))).unwrap(),(h(3),false));
        assert!(retained_assignment(&state,h(1),selector,&registration,Some(&pin(h(9)))).is_err());
        assert!(retained_assignment(&state,h(5),selector,&registration,None).is_err());
        assert_eq!(std::fs::read(path).unwrap(),bytes);
        assert!(!registration.exists());
    }

    #[test]
    fn series_cannot_attribute_one_consumption_or_outpoint_to_two_claims() {
        let mut seen=Seen::default();
        let point=kaspa_consensus_core::tx::TransactionOutpoint::new(h(1),0);
        seen.economic_source(h(2),h(3),Some(point)).unwrap();
        assert!(seen.economic_source(h(4),h(5),Some(point)).is_err());
        assert!(seen.economic_source(h(4),h(3),None).is_err());
        assert!(seen.economic_source(h(2),h(5),None).is_err());
        assert!(seen.economic_source(h(4),h(5),None).is_ok());
    }

    #[test]
    fn missing_original_is_not_a_claim_or_a_confirmed_miss() {
        assert_eq!(missing_status(false, false, false).ok(), Some("missingOriginal"));
        assert_eq!(missing_status(true, false, false).ok(), Some("missRecorded"));
        assert_eq!(missing_status(false, true, false).ok(), Some("expiryRecorded"));
        assert!(missing_status(true, true, false).is_err());
        assert!(missing_status(false, false, true).is_err());
    }
}

#[derive(Default)]
struct Seen {
    claims: HashSet<Hash64>,
    reservations: HashSet<Hash64>,
    slots: HashSet<(Hash64, u64)>,
    assignments: HashSet<Hash64>,
    awards: HashSet<Hash64>,
    work: HashSet<Hash64>,
    funding: HashSet<kaspa_consensus_core::tx::TransactionOutpoint>,
}

impl Seen {
    fn economic_source(&mut self, award: Hash64, work: Hash64, funding: Option<kaspa_consensus_core::tx::TransactionOutpoint>) -> CliResult {
        if self.awards.contains(&award) || self.work.contains(&work) || funding.is_some_and(|point| self.funding.contains(&point)) {
            return Err(error("duplicate award block, consumed Work or funding output across selected Claims"));
        }
        self.awards.insert(award);
        self.work.insert(work);
        if let Some(point) = funding { self.funding.insert(point); }
        Ok(())
    }

    fn record(&mut self, job: Moe2AwardReference, assignment: Hash64) -> CliResult {
        if !self.claims.insert(job.claim) { return Err(error("duplicate paid Claim in reward series")); }
        if !self.reservations.insert(job.reservation) { return Err(error("duplicate paid reservation in reward series")); }
        if !self.slots.insert((job.close, job.slot)) { return Err(error("duplicate paid EXEC slot in reward series")); }
        if !self.assignments.insert(assignment) { return Err(error("duplicate resolved assignment in reward series")); }
        Ok(())
    }
}

// The miner publishes registration.json as a hard link. Never call restore()
// during inspection: a missing link must remain missing.
pub(super) fn read_registration(journal: &Path, output: &Path) -> Result<registration_resume::RegistrationRecord, CliError> {
    registration_resume::inspect(journal, output)?.ok_or_else(|| error("missing retained reward registration"))
}

fn missing_status(miss: bool, expired: bool, archive_pending: bool) -> Result<&'static str, CliError> {
    if archive_pending || (miss && expired) {
        return Err(error("inconsistent local outcomes for missing paid Original"));
    }
    // File presence alone does not authenticate a loss or an expired window.
    Ok(if miss { "missRecorded" } else if expired { "expiryRecorded" } else { "missingOriginal" })
}

async fn check_reward_peer(node: &wallet::NodeView, expected: Option<&str>) -> CliResult {
    if let Some(peer) = expected {
        if peer.is_empty() || node.client.get_info().await.map_err(|e| CliError::rpc(&e, error(&e)))?.p2p_id != peer {
            return Err(error("paid reward endpoint differs from the reviewed observer"));
        }
    }
    Ok(())
}

// Local authority is immutable. A detached successor is usable only to
// locate its original journal, never as evidence of a selected registration.
pub(super) fn retained_assignment(
    state:&kaspa_consensus_core::palw_state_v2::PalwChainStateV2, genesis:Hash64,
    selector:super::Assignment, registration:&Path, pin:Option<&super::AssignmentPin>,
) -> Result<(Hash64,bool),CliError> {
    match selector {
        super::Assignment::Exact(id) => {
            let Some(pin) = pin else { return Ok((id, true)) };
            if pin.assignment != id { return Err(error("retained reward selector differs from local job binding")); }
            let current = state.tb1_cohort_authority(id).map_err(error)?;
            Ok((id, current == Some(pin.authority)))
        }
        super::Assignment::Successor { .. } | super::Assignment::Eligible { .. } => {
            let saved = selector.retained_successor(state, genesis, registration)?
                .ok_or_else(|| error("missing retained successor for reward journal"))?;
            // Two local records must agree even when neither is selected.
            if let Some(pin) = pin {
                super::check_assignment_pin(pin, saved.assignment, Some(saved.authority))?;
            }
            Ok((saved.assignment, saved.selected))
        }
    }
}

// Read-only preflight is allowed before the first worker run. After the
// worker has retained either record, a missing series binding is a conflict.
#[derive(Debug, PartialEq)]
struct TargetRecords {
    authority: Option<Value>,
    pin: Option<Value>,
    series: Option<Value>,
}

impl TargetRecords {
    fn read(outbox: &Path, expected: &Value) -> Result<Self, &'static str> {
        let load = |name: &str, limit| signing_journal::read::<Value>(&outbox.join(name), limit)
            .map_err(|_| "target-authorization-unavailable");
        let authority = load("miner-series-authority.json", 1 << 20)?;
        let pin = load(".follow-on-target.json", 4096)?;
        let series = load(".follow-on-series.json", 16 << 10)?;
        if series.as_ref().map_or(authority.is_some() || pin.is_some(), |record| record != expected) {
            return Err("target-authorization-changed");
        }
        Ok(Self { authority, pin, series })
    }
}

pub(super) async fn observe_target(
    node: &wallet::NodeView, view: &kaspa_consensus_core::palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1,
    target: &follow_on::Target, base: &Path, outbox: &Path, binding: &Value,
) -> Result<Value, &'static str> {
    let prior = TargetRecords::read(outbox, binding)?;
    let observed = target.observe(node, view, None).await;
    if !target.original_unchanged(base) || prior != TargetRecords::read(outbox, binding)? {
        return Err("target-authorization-changed");
    }
    observed.map(|v| v.report).map_err(|_| "target-observation-unavailable")
}

// Missing history for an older target need not suppress unrelated series jobs.
async fn read_target(
    node: &wallet::NodeView, view: &kaspa_consensus_core::palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1,
    series: &Series, base: &Path, outbox: &Path, manifest_sha256: &str,
) -> Result<Option<(Value, Value)>, &'static str> {
    let Some(goal) = series.follow_on.as_ref() else { return Ok(None) };
    let target = follow_on::Target::load(base, outbox, series.genesis, goal).map_err(|_| "target-original-unavailable")?;
    let binding = super::target_binding(manifest_sha256, series.genesis, Some(target.as_ref()))
        .map_err(|_| "target-authorization-unavailable")?;
    let report = observe_target(node, view, &target, base, outbox, &binding).await?;
    Ok(Some((target.identity(), report)))
}

/// Re-read every local signed Original at a stable selected point. Missing
/// receipts stay pending so a previous positive observation cannot hide a reorg.
async fn inspect_one(
    ctx: &Ctx,
    series: &Series,
    manifest_path: &Path,
    manifest: Hash64,
    manifest_sha256: &str,
    outbox: &Path,
    checkpoint: PaidCheckpointPin,
    expected_peer: Option<&str>,
    service_recipient: Option<Hash64>,
    service_successor: &[String],
) -> Result<Value, CliError> {
    let base = manifest_path.parent().unwrap_or(Path::new("."));
    let mut review = payments::Review::new(service_recipient, service_successor, series.assignments.len())?;
    let authority = signing_journal::read::<Value>(&outbox.join("miner-series-authority.json"), 1 << 20)?;
    if let Some(saved) = &authority {
        check_authority(saved, series.genesis, manifest, series.assignments.len())?;
    }
    let node = wallet::connect(ctx).await?;
    let session = node.client.begin_observation(&format!("series/{manifest}")).ok_or_else(||error("reward observation limit reached"))?;
    let import = misaka_palw_sdk::resident_job::checked_import(&node.client,&node.params).await.map_err(error)?;
    check_paid_profile(&node).await?;
    check_reward_peer(&node, expected_peer).await?;
    if node.params.genesis.hash != series.genesis {
        return Err(error(
            "paid reward view differs from the authorized genesis",
        ));
    }
    let anchor = checkpoint.open(&node).await?;
    let tip = worker_sink(&node).await?;
    let publication = misaka_palw_sdk::resident_job::live_publication(&node.client, &node.params, tip).await.map_err(error)?;
    let (view, head) = selected_carriage(&node, tip).await?;
    if publication.import_epoch() != import || publication.selected_daa().is_some_and(|daa| daa != head.daa_score) {
        return Err(error("reward series publication differs from its selected header"));
    }
    let mut attempt_guards = Vec::new();
    let mut dispatch_guards = Vec::new();
    let mut results: Vec<Value> = Vec::new();
    let mut jobs = Vec::new();
    let mut prior = Vec::new();
    let mut seen = Seen::default();
    for (index, authorization) in series.assignments.iter().enumerate() {
        let directory = outbox.join(authorization.assignment.directory_name());
        let path = directory.join("original.json");
        let pin = JobGuard::recorded_assignment(&directory, series.genesis)?;
        let archive = signing_journal::read::<ArchiveBinding>(&ArchiveDelivery::intent_path(&directory), 4096)?;
        let miss = directory.join("original.json.miss.json").try_exists().map_err(error)?;
        let expired = directory.join("expired.json").try_exists().map_err(error)?;
        let present = match path.symlink_metadata() {
            Ok(metadata) if metadata.is_file() => true,
            Ok(_) => return Err(error("paid Original is not a regular file")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
            Err(e) => return Err(error(e)),
        };
        let registration = directory.join("registration.json");
        let selector = authorization.assignment.retained_selector(index, &prior, series.genesis, &registration,
            present || pin.is_some() || registration.try_exists().map_err(error)?)?;
        let local = selector.map(|id| retained_assignment(&view.state, series.genesis, id, &registration, pin.as_ref())).transpose()?;
        let reconciled = pin.as_ref().and_then(|_| local.map(|(_, selected)| selected));
        prior.push(pin);
        let unstarted = || -> Result<Value, CliError> {
            if present { return Err(error("paid Original lacks its retained miner registration")); }
            let status = missing_status(miss, expired, archive.is_some())?;
            Ok(json!({"index":index,"selector":authorization.assignment,"status":status,"assignmentReconciled":reconciled}))
        };
        let (Some(saved), Some(selector), Some((assignment, selected))) = (&authority, selector, local) else {
            jobs.push(unstarted()?);
            continue;
        };
        let miner = base.join(&authorization.mine_request);
        let signers = authorization.panel_signers.as_ref().map(|p| base.join(p));
        // Parse the public requests only. Do not inspect funding, open keys or
        // call the miner's mutating assignment resolver.
        let inputs = MinerInputs::load(&base.join(&authorization.request), &miner, signers.as_deref())?;
        if saved["jobs"][index] != super::job_binding(authorization.assignment, &miner, &inputs, authorization.panel_archive_provider)? {
            return Err(error("reward request differs from the retained job authorization"));
        }
        let journal = registration_resume::journal_path(&registration, series.genesis, assignment, &miner,
            &inputs.registration_bytes, &inputs.miner_bytes, inputs.signer_bytes.as_deref(), authorization.shared_exec)?;
        let Some(record) = registration_resume::inspect(&journal, &registration)? else {
            jobs.push(unstarted()?);
            continue;
        };
        let registration_source = record.source();
        let linked = record.linked;
        let signed = record.stage;
        let stage_digest = signing_journal::digest(&signed)?;
        let group = signed.transactions.into_iter().map(Transaction::try_from).collect::<Result<Vec<_>, _>>().map_err(error)?;
        let mut closes = group.iter().filter(|tx| tx.payload.starts_with(EXEC_CLOSE_CARRIER_TAG));
        let tx = closes.next().ok_or_else(|| error("missing reward EXEC registration"))?;
        if closes.next().is_some() || signed.genesis != series.genesis {
            return Err(error("ambiguous reward EXEC registration or wrong genesis"));
        }
        let registration_tx = hash(tx);
        let limit = node.params.max_block_mass as usize;
        let proposed = ExecCloseCarrier::decode(&tx.payload, usize::from(u16::MAX), limit)
            .map_err(|e| error(format!("invalid reward EXEC registration: {e:?}")))?;
        let slot = inputs.miner.slot();
        let slot_id = registration_resume::slot_attempt_id(&proposed, slot)?;
        let attempt = registration_resume::CertifiedAttempt::recorded(&registration, series.genesis, registration_tx, slot)?;
        let retained = if let Some(attempt) = &attempt {
            attempt.retained_outcome(&registration, slot_id)?
        } else {
            registration_resume::check_outcome_guards(&registration, series.genesis, registration_tx, slot_id, slot)?;
            None
        };
        let outcome_matched = retained.is_some().then_some(true);
        let local = original::inspect(&path, retained)?;
        let guard = attempt::Guard::capture(&journal, &registration, &path, stage_digest, linked, series.genesis,
            registration_tx, slot_id, slot, attempt.as_ref(), outcome_matched.is_some(), &local, expired,
            prior.last().and_then(Option::as_ref), archive.as_ref())?;
        let paired = guard.paired();
        attempt_guards.push((index, guard));
        let (stage, digest, source) = match local {
            original::Local::Missing { miss } => {
                let status = missing_status(miss.is_some(), expired, archive.is_some())?;
                let recovery = if status == "missingOriginal" {
                    let prepared = view.state.tb1_common_prepared_epoch(proposed.preparation)
                        .map_err(error)?.map(|epoch| epoch.assignment);
                    registration_resume::registration_wait(assignment, registration_tx, view.parent, view.parent_daa,
                        proposed.closure.round.deadline_exclusive_daa, selected, prepared)?
                } else { None };
                let mut row = json!({"index":index,"selector":authorization.assignment,"status":status,
                    "assignmentReconciled":selected,"originalSource":null,"outcomeMatched":outcome_matched,
                    "assignment":assignment,"registrationTxHash":registration_tx,"registrationSource":registration_source});
                if let Some(wait) = recovery { row["registrationRecovery"] = wait; }
                if let Some(attempt) = attempt.as_ref() {
                    let request = attempt::Request { attempt, paired, assignment, selected, parent:signed.pinned_block,
                        shared:authorization.shared_exec, group:&group, proposed:&proposed,
                        miss:miss.as_ref(), retained:outcome_matched.is_some() };
                    row["certifiedAttempt"] = request.review(&node, &view).await?;
                }
                jobs.push(row);
                continue;
            }
            original::Local::Original { stage, digest, source } => (stage, digest, source),
        };
        let attempt = attempt.ok_or_else(|| error("paid Original lacks a retained certified attempt"))?;
        if let Some(saved) = &archive {
            let provider = authorization.panel_archive_provider.ok_or_else(|| error("unexpected reward archive provider"))?;
            let expected = ArchiveBinding { version: 1, genesis: series.genesis, manifest, assignment: selector,
                provider, original_sha256: digest.clone() };
            if saved != &expected { return Err(error("reward Original differs from the retained archive binding")); }
        }
        if stage.genesis != series.genesis {
            return Err(error("saved Original belongs to another genesis"));
        }
        let packet = signing_journal::digest(&stage)?;
        let saved = (stage.pinned_block, stage.source_parent);
        let dispatch = super::super::selected_replay::Dispatch::observed(&path, packet, saved, (tip, view.parent))?;
        dispatch_guards.push((path.clone(), packet, saved, dispatch.clone()));
        let original_group = stage
            .transactions
            .into_iter()
            .map(Transaction::try_from)
            .collect::<Result<Vec<_>, _>>()
            .map_err(error)?;
        if original_group
            .iter()
            .filter(|tx| tx.payload.starts_with(TAG))
            .count()
            != 1
        {
            return Err(error(
                "expected one Original carrier in the retained paid result",
            ));
        }
        let job = Moe2AwardReference::from_transactions(&original_group)
            .map_err(|e| error(e.reason()))?;
        seen.record(job, assignment)?;
        if job.slot != inputs.miner.slot() { return Err(error("reward Original uses another authorized slot")); }
        if attempt.close != job.close { return Err(error("reward Original belongs to another certified EXEC")); }
        let slot_attempt = registration_resume::CertifiedAttempt { registration_tx: slot_id, ..attempt };
        if expected_peer.is_some() || !linked {
            attempt.require_recorded(&registration)?;
            slot_attempt.require_recorded(&registration)?;
        } else {
            // Historical single-series diagnostics predate the slot guard.
            slot_attempt.check_recorded(&registration)?;
        }
        let mut observation = json!({"index":index,"selector":authorization.assignment,"assignment":assignment,
            "assignmentReconciled":selected,"containerAttempt":faster_hex::hex_string(&job.attempt),
            "originalSha256":digest,"originalSource":source,"outcomeMatched":outcome_matched,
            "claim":job.claim,"reservation":job.reservation,"close":job.close,
            "slot":job.slot,"registrationTxHash":registration_tx,"registrationSource":registration_source,
            "certificate":attempt.certificate,"expiryRecorded":expired});
        if let Some(mut local) = dispatch {
            local["claim"] = json!(job.claim);
            local["originalSha256"] = json!(digest);
            observation["localDispatch"] = local;
        }
        let Some((original, _)) = view.state.qf1_original_receipt(job.claim).filter(|_| selected) else {
            if let Some(review) = &mut review { review.defer_source(&view.state, job.claim)?; }
            observation["status"] = json!("awaitingOriginal");
            jobs.push(observation);
            results.push(json!({"claim":job.claim,"status":"awaitingOriginal","index":index,
                "waitReason":if selected {"original-unobserved"} else {"assignment-detached"},
                "resumeCondition":if selected {"selected-original"} else {"retained-assignment-reconciliation"}}));
            continue;
        };
        let (receipt, certificate) = view.state.read_certified_exec(view.parent, job.close).map_err(error)?;
        if receipt.selected_parent() != signed.pinned_block || receipt.preparation_for(job.close) != Some(proposed.preparation)
            || view.state.tb1_common_preparation_assignment(proposed.preparation) != Some(assignment)
            || certificate.certificate() != attempt.certificate
            // Old certificates have no intake index. Still check the selected
            // receipt and identical signed Original and EXEC bodies below.
            || (view.state.qf1_panel_intake(job.close, view.parent).is_some()
                && !view.state.qf1_panel_intake_slot_matches(job.close, job.slot, job.claim, original))
        {
            return Err(error("selected paid reward differs from its assignment, slot or certified registration"));
        }
        // Verify both available halves even if the other one was pruned.
        // An unavailable body cannot mask a conflicting signed group.
        if !authorization.shared_exec && receipt.freeze_id != proposed.closure.commitment(signed.pinned_block) {
            return Err(error("selected EXEC differs from the authorized commitment"));
        }
        let close = review_source(&node, &view.state, job.close).await?;
        if let Some(block) = &close {
            let matches = if authorization.shared_exec {
                ExecCloseCarrier::from_block(block, usize::from(u16::MAX), limit)
                    .map_err(|e| error(format!("invalid selected reward EXEC: {e:?}")))?
                    .contains_signed_slot(&proposed, job.slot)
            } else {
                contains_signed_group(&block.transactions, &group)
            };
            if !matches { return Err(error("selected EXEC does not contain the authorized registration")); }
        }
        let body = review_source(&node, &view.state, original).await?;
        if let Some(block) = &body
            && (!contains_signed_group(&block.transactions, &original_group)
                || Moe2AwardReference::from_transactions(block.transactions.iter()).ok() != Some(job))
        {
            return Err(error("selected Original differs from this miner's saved group"));
        }
        let award = view.state.moe3_award_receipt(job.claim);
        if let Some(receipt) = &award {
            seen.economic_source(receipt.block, receipt.work, view.state.moe3_issued_funding(job.claim).map(|f| f.outpoint))?;
        }
        let (Some(close), Some(body)) = (&close, &body) else {
            if let Some(review) = &mut review { review.defer_source(&view.state, job.claim)?; }
            let missing = [close.is_none().then_some(job.close), body.is_none().then_some(original)]
                .into_iter().flatten().collect::<Vec<_>>();
            observation["status"] = json!("awaitingOriginal");
            observation["headerOnlySources"] = json!(missing);
            jobs.push(observation);
            results.push(json!({"index":index,"claim":job.claim,"status":"awaitingOriginal",
                "headerOnlySources":missing,"waitReason":"source-body-unavailable",
                "resumeCondition":"repeat-review-with-retained-or-archival-bodies"}));
            continue;
        };
        // Display the full-width GC2 identity only after the saved group has a
        // selected receipt and its immutable source reauthenticates the body.
        // Public work proposals and local journal labels cannot fill these fields.
        let carrier = kaspa_consensus_core::palw_tb1::qf1_original_carrier::Qf1OriginalCarrier::from_block(body)
            .map_err(|_| error("selected Original carrier is malformed"))?;
        let final_marker = view.state.qf1_final_attempt_owner_for(job).map_err(error)?;
        let finalized = final_marker.map(|id| view.state.fow1_public_final_receipt(&id.as_bytes())
            .filter(|receipt| receipt.claim == job.claim)
            .ok_or_else(|| error("selected Final differs from this paid Claim"))).transpose()?;
        let gc2_execution = if carrier.gc2.is_some() {
            use kaspa_consensus_core::palw_tb1::{qf1_original_carrier::authenticate_certified_original, exec_registration::ExecRegistrationProfile};
            let source = kaspa_consensus_core::palw_model_market_v1::moe2::award_reference::Moe2AwardSource::from_transactions(body.transactions.iter())
                .map_err(|why| error(why.reason()))?;
            let chain = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
                node.params.net.to_string().as_bytes(), Some(node.params.genesis.hash));
            let (carrier, registration, _, context) = authenticate_certified_original(&chain.as_bytes(), &view.state, source, close, body)
                .map_err(error)?;
            let terms = registration.gc2_terms.ok_or_else(|| error("GC2 selected body lacks its original registration"))?;
            let annex = carrier.gc2.as_ref().ok_or_else(|| error("GC2 selected body lacks its full-width binding"))?;
            let ExecRegistrationProfile::RegisteredPaidHex64 { descriptor, .. } = registration.profile
                else { return Err(error("GC2 selected body has no registered decoder")); };
            let g14 = view.state.gc2_selected_original_receipt(job.claim).map_err(error)?;
            // Use the approval and Final required by the accepted registration version.
            // Never accept an older G14 marker as a substitute for either.
            let minimal = if terms.version == kaspa_consensus_core::palw_gc2::registration::MINIMAL_REVIEW_VERSION {
                observation["reviewDuty"] = json!(misaka_palw_sdk::resident_job::selected_duty(
                    &view.state,job.claim,job.close,job.slot,job.reservation,
                ).map_err(error)?);
                let checked = view.state.verified_minimal_approval(job.claim).map_err(error)?;
                let approval = checked.as_ref().map(|a| a.receipt());
                let native = view.state.minimal_native_final_receipt(job.claim).map_err(error)?;
                if g14.is_some() || native.as_ref().map(|f| f.subject()) != final_marker
                    || native.as_ref().is_some_and(|f| f.claim() != job.claim || f.work() != annex.binding.work_key)
                    || approval.is_some_and(|a| a.claim != job.claim || a.original_block != original
                        || a.work_key != annex.binding.work_key || a.model != registration.class_id)
                    || finalized.as_ref().is_some_and(|r| approval.is_none_or(|a| a.accepted.block != r.approval))
                {
                    return Err(error("Minimal approval or Final differs from the registered Original"));
                }
                approval.map(|a|json!({"id":a.id(),"acceptedBlock":a.accepted.block,
                    "g14Approval":a.approval_ids[0],"gateCApproval":a.approval_ids[1],
                    "finalBlock":native.as_ref().map(|f| f.block())}))
            } else {
                if g14.is_some_and(|g| g.original_block != original || g.execution_context != annex.binding.execution_context)
                    || finalized.as_ref().is_some_and(|r| g14.is_none_or(|g| g.g14_block != r.approval)) {
                    return Err(error("G14 or Final belongs to a different selected Original"));
                }
                None
            };
            // Keep current registry facts separate from the decoder and
            // authorization carried by this historical signed Original.
            let model = registration.class_id;
            let cut = node.params.palw_current_protocol_cut();
            let registry = view.state.class(&model).map(|row| {
                let yes = view.state.effective_admission_receipt_at_cut(model, view.parent_daa, cut)
                    .filter(|(_, d)| d.yes && d.proposal.model == model && d.proposal.artifact_root == row.artifact_root)
                    .map(|(block, _)| block);
                json!({"model":model,"parent":view.parent,"root":view.state_root,"daa":view.parent_daa.to_string(),
                    "registeredDaa":row.registered_daa.to_string(),"artifactRoot":row.artifact_root,"effectiveYesBlock":yes,
                    "stopped":view.state.common_model_stopped(model),"bmr1Retired":view.state.bmr1_retirement(model).is_some(),
                    "miningAuthorized":view.state.model_mining_authorized_at_cut(model, view.parent_daa, cut)})
            });
            let mut contract = misaka_palw_sdk::registered_execution::observe_accepted(
                &node.params, &view.state, &registration, close, context,
            ).map_err(error)?;
            if let Some(row) = &mut contract {
                row["stateRoot"] = json!(view.state_root);
                row["originalBlock"] = json!(original);
                row["executionContext"] = json!(annex.binding.execution_context);
            }
            let submitted: misaka_palw_remote::tb1_exposure::exec_input::material_request::LocalOriginalBody =
                borsh::from_slice(carrier.body).map_err(error)?;
            json!({"executionContract":contract,"registryAtParent":registry,
                "originalRoots":submitted.roots, "originalCounts":submitted.counts.map(|v|v.to_string()),
                "ticket":faster_hex::hex_string(carrier.ticket()),"g14Block":g14.map(|g|g.g14_block),
                "g14Approval":g14.map(|g|g.g14_approval),"finalMarker":final_marker,"minimalApproval":minimal,
                "finalDaa":finalized.as_ref().map(|r|r.final_daa.to_string()),
                "protocolProfile":terms.protocol_profile,"modelClass":registration.class_id,"modelRoot":registration.model_root,
                "decoder":descriptor,"canonicalAttempt":annex.binding.attempt,"executionContext":annex.binding.execution_context,
                "workKey":annex.binding.work_key,"inputSeedBits":512})
        } else { Value::Null };
        let work = carrier.gc2.as_ref().map(|annex| annex.binding.work_key);
        observation["claimDuties"] = duties::selected(
            &node, &publication, &view, job, original, work, &directory, archive.as_ref(),
        ).await?;
        observation["originalBlock"]=json!(original);
        observation["finalMarker"]=json!(final_marker);
        observation["finalDaa"]=json!(finalized.as_ref().map(|r|r.final_daa.to_string()));
        if let Some((expires_at, released)) = super::super::selected_award::selected_release(&view, &job)? {
            observation["status"] = json!("unawardedReservationReleased");
            jobs.push(observation);
            results.push(json!({"claim":job.claim, "originalBlock":original, "status":"unawardedReservationReleased",
                "reservation":job.reservation, "expiresAt":expires_at.to_string(), "releasedSompi":released.to_string(),
                "gc2Execution":gc2_execution}));
            continue;
        }
        let Some(receipt) = award else {
            observation["status"] = json!("awaitingAward");
            let (reason, resume) = progress::award_wait(&observation["reviewDuty"], finalized.is_some());
            results.push(
                json!({"claim":job.claim,"originalBlock":original,"status":"awaitingAward","gc2Execution":gc2_execution,
                    "finalMarker":final_marker,"waitReason":reason,"resumeCondition":resume}),
            );
            jobs.push(observation);
            continue;
        };
        let finalized = finalized.ok_or_else(|| error("selected award lacks this Original's Final"))?;
        let permit=super::super::selected_award::verify_receipt(&view.state, &job, &finalized, &receipt)?;
        let economics=super::super::selected_award::selected_economics(&view.state,&job,&receipt,view.parent_daa)?;
        let allocation = misaka_palw_sdk::moe3_position::holdings::award_allocation(
            &view.state, job.claim, receipt.model, receipt.miner,
        ).map_err(error)?;
        let gc2_reward = view.state.moe3_gc2_award_observation(job.claim).map_err(error)?;
        if gc2_execution.is_null() == gc2_reward.is_some() {
            return Err(error("reward evidence and selected Original disagree on the contract version"));
        }
        let terminal=view.state.moe3_market_terminal_block(job.claim).map_err(error)?;
        let settlement = if let Some(facts) = gc2_reward.as_ref() {
            let custody = view.state.moe3_deferred_custody_view(job.claim).map_err(error)?;
            let recipient = view.state.moe3_award_position_destination(job.claim).map_err(error)?;
            let (owner, bond) = super::super::selected_award::position_account(recipient, finalized.payout, receipt.miner);
            let pos = match view.state.moe3_position_view(receipt.model, owner, owner, bond) {
                Ok(p) => {
                    let reserve = p.market.effective_reserve().map_err(|e| error(format!("invalid POSITION ledger: {e:?}")))?;
                    if p.root != view.state_root { return Err(error("POSITION view differs from selected Claim state root")); }
                    Some(json!({"owner":owner,"positionRecipient":recipient,"positionDestination":allocation["positionDestination"],
                        "ownerAtoms":p.balance.to_string(), "reserveSompi":p.market.real_cash.to_string(),
                        "effectiveReserveSompi":reserve.to_string(),"inventoryAtoms":p.market.inventory.to_string(),
                        "holderAtoms":p.market.holders.to_string(),"retiredAtoms":p.market.retired.to_string(),"issuedAtoms":p.market.issued.to_string()}))
                }
                Err(e) if (recipient.is_none() || receipt.gross_atoms == 0)
                    && matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::PermissionDenied) => None,
                Err(e) => return Err(error(e)),
            };
            let retention = view.state.gc2_trace_retention(job.claim, view.parent_daa).map_err(error)?;
            let mut fields = json!({"ticketConsumed":permit.is_some(), "sourceBlock":receipt.source, "marketTerminalBlock":terminal,
                "maturityBlock":custody.as_ref().and_then(|c|c.maturity).map(|m|m.block),
                "maturityDaa":custody.as_ref().and_then(|c|c.maturity).map(|m|m.daa.to_string()),
                "serviceDebitSompi":custody.as_ref().and_then(|c|c.service).map(|d|d.debit.to_string()),
                "marketReserveDebitSompi":custody.as_ref().and_then(|c|c.market_reserve).map(|d|d.debit.to_string()),
                "grossAtoms":receipt.gross_atoms.to_string(),"lpAtoms":receipt.lp_atoms.to_string(),"minerAtoms":receipt.miner_atoms.to_string(),
                "position":pos,"traceCertifiedBlock":retention.and_then(|r|r.certified_block),
                "traceCertifiedDaa":retention.and_then(|r|r.certified_daa).map(|d|d.to_string()),
                "traceUntilExclusiveDaa":retention.and_then(|r|r.until_exclusive_daa).map(|d|d.to_string())});
            include_minimal_issuance(&mut fields, facts, job.claim, receipt.model, receipt.block, custody.is_some())?;
            Some(fields)
        } else { None };
        if let Some(review) = &mut review {
            review.award(&view.state, job.claim, receipt.model, receipt.reservation, receipt.work, receipt.block)?;
        }
        observation["status"] = json!("awarded");
        jobs.push(observation);
        results.push(json!({
            "gc2Reward": gc2_reward, "gc2Settlement":settlement,"selectedEconomics":economics,
            "index":index,"finalMarker":final_marker,"finalDaa":finalized.final_daa.to_string(),
            "claim": job.claim, "originalBlock": original, "status": "awarded", "awardBlock": receipt.block,
            "payout": finalized.payout, "positionAtoms": receipt.miner_atoms.to_string(),
            "awardSompi": receipt.coinbase.to_string(), "awardSompiBasis":"nominalCoinbase", "marketTerminal":terminal,
            "positionAllocation":allocation,
            "gc2Execution":gc2_execution,
        }));
    }
    let (target, target_wait) = match read_target(&node, &view, series, base, outbox, manifest_sha256).await {
        Ok(value) => (value, None),
        Err(why) => (None, Some(why)),
    };
    anchor.check(&node).await?;
    check_reward_peer(&node, expected_peer).await?;
    // The selected sink can advance during a long series inspection. The
    // award cut remains pinned, while the service UTXO read uses one fresh
    // publication. Never merge data from a dropped parent or an old run.
    let confirm_award_cut = || async {
        anchor.check(&node).await?;
        check_reward_peer(&node, expected_peer).await?;
        // When the award tip is still current, a new virtual publication at
        // that same tip must not inherit a former service or registration read.
        // Descendants keep their own independently verified payment generation.
        if worker_sink(&node).await? == tip {
            let after = misaka_palw_sdk::resident_job::live_publication(&node.client, &node.params, tip).await.map_err(error)?;
            if after != publication {
                return Err(error("reward publication changed at the same selected block; repeat the review"));
            }
        }
        super::super::selected_carriage_header(&node, tip, view.parent, view.committed_root).await?;
        if misaka_palw_sdk::resident_job::checked_import(&node.client,&node.params).await.map_err(error)? != import
            || !node.client.same_read_session(&session)
        {
            return Err(error("reward series connection or import changed; repeat the selected review"));
        }
        Ok(())
    };
    let service = if let Some(review) = review {
        Some(review.inspect(&node, tip, head.daa_score, &view, import, publication.virtual_generation(), confirm_award_cut).await?)
    } else {
        confirm_award_cut().await?;
        None
    };
    progress::attach(&mut jobs, &results, service.as_ref())?;
    let mut report = json!({"genesis": series.genesis, "sink": tip, "stateRoot": view.committed_root, "stateParent":view.parent,
            "stateParentDaa":view.parent_daa.to_string(),"innerStateRoot":view.state_root,"claims": results,
            "seriesManifest":manifest,"seriesAuthorityPresent":authority.is_some(),"seriesJobs":jobs,
            "targetConfigured":series.follow_on.is_some(),"targetIdentity":target.as_ref().map(|v|&v.0),
            "target":target.as_ref().map(|v|&v.1),"targetWaitReason":target_wait,
            "profileChecked":true,"isolatedGc2Profile":node.params.isolated_gc2_profile().map(|profile| profile.id()),
            "activeInputProfile":if node.params.isolated_gc2_profile_at(view.parent_daa).is_some() { "gc2-byte64-v1" } else { "original-contract" }});
    if let Some(service) = service {
        report["serviceIncome"] = service;
    }
    if !node.client.same_read_session(&session) {
        return Err(error("reward series connection or import changed; repeat the selected review"));
    }
    if follow_on::sha(&misaka_cli::paid_hex64::read(manifest_path, 4 << 20).map_err(error)?) != manifest_sha256
        || signing_journal::read::<Value>(&outbox.join("miner-series-authority.json"), 1 << 20)? != authority
    {
        return Err(error("reward series manifest or worker authority changed during inspection"));
    }
    for (path, packet, saved, expected) in dispatch_guards {
        if super::super::selected_replay::Dispatch::observed(&path, packet, saved, (tip, view.parent))? != expected {
            return Err(error("local dispatch changed during reward observation; repeat the read"));
        }
    }
    for (index, guard) in attempt_guards {
        let job = &series.assignments[index];
        let miner = base.join(&job.mine_request);
        let signers = job.panel_signers.as_ref().map(|p| base.join(p));
        let inputs = MinerInputs::load(&base.join(&job.request), &miner, signers.as_deref())?;
        let observed = super::job_binding(job.assignment, &miner, &inputs, job.panel_archive_provider)?;
        if authority.as_ref().is_none_or(|saved| saved["jobs"][index] != observed) {
            return Err(error("reward job inputs changed while reading the selected history"));
        }
        guard.check()?;
    }
    if !node.client.same_read_session(&session) {
        return Err(error("reward connection changed while reopening local outcomes"));
    }
    report["importEpoch"] = json!(import.map(|n|n.to_string()));
    report["virtualGeneration"] = json!(publication.virtual_generation().map(|n|n.to_string()));
    Ok(report)
}
