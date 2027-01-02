//! The ordinary lifecycle carrier retains its first signed native bytes before
//! preview or transport. A bare durable intent is never permission to sign again.
use super::*;
use crate::{
    keys::KeySource,
    paid_submission::signing_journal::{Journal, Step, digest},
    wallet::NodeView,
};
use kaspa_consensus_core::{
    Hash64, config::params::Params, palw_state_v2::PalwConsensusObjectV2,
    tx::{ScriptPublicKey, TransactionOutpoint, UtxoEntry},
};
use kaspa_txscript::pay_to_address_script;
use serde::{Deserialize, Serialize};

const STAGE: &str = "palw-object-batch";
const LIMIT: usize = 8 << 20;

fn error(why: impl std::fmt::Display) -> CliError { CliError::generic(why.to_string()) }

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    version: u8,
    purpose: String,
    genesis: Hash64,
    consensus_params_id: String,
    consensus_schedule_id: String,
    object_digest: Hash64,
    payer_script_public_key: ScriptPublicKey,
    fee_outpoint: TransactionOutpoint,
    maximum_total_fee_sompi: u64,
    reviewed_tip: Hash64,
    allow_duplicate: bool,
}

impl Request {
    fn new(
        params: &Params, object: &PalwConsensusObjectV2, payer_script_public_key: ScriptPublicKey,
        fee_outpoint: TransactionOutpoint, maximum_total_fee_sompi: u64, reviewed_tip: Hash64, allow_duplicate: bool,
    ) -> Result<Self, CliError> {
        Ok(Self {
            version: 1, purpose: "ordinary-palw-lifecycle-carrier".into(), genesis: params.genesis.hash,
            consensus_params_id: params.consensus_params_id().to_string(),
            consensus_schedule_id: params.consensus_schedule_id().to_string(),
            object_digest: digest(&borsh::to_vec(object).map_err(error)?)?,
            payer_script_public_key, fee_outpoint, maximum_total_fee_sompi, reviewed_tip, allow_duplicate,
        })
    }

    fn require_same(&self, params: &Params, object: &PalwConsensusObjectV2) -> Result<(), CliError> {
        if self.version != 1 || self.purpose != "ordinary-palw-lifecycle-carrier" || self.genesis != params.genesis.hash
            || self.consensus_params_id != params.consensus_params_id().to_string()
            || self.consensus_schedule_id != params.consensus_schedule_id().to_string()
            || self.object_digest != digest(&borsh::to_vec(object).map_err(error)?)? {
            return Err(error("saved lifecycle request differs from the object or network"));
        }
        Ok(())
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Packet {
    native_transaction_hex: String,
    transaction_id: Hash64,
    funding_amount: u64,
    fee_sompi: u64,
    compute_mass: u64,
    virtual_daa_score: u64,
}

impl Packet {
    fn transaction(&self, request: &Request, params: &Params, object: &PalwConsensusObjectV2) -> Result<Transaction, CliError> {
        request.require_same(params, object)?;
        let encoded = self.native_transaction_hex.as_bytes();
        if encoded.len() > LIMIT || encoded.len() % 2 != 0 { return Err(error("invalid retained lifecycle transaction length")); }
        let mut bytes = vec![0; encoded.len() / 2];
        faster_hex::hex_decode(encoded, &mut bytes).map_err(error)?;
        let tx: Transaction = borsh::from_slice(&bytes).map_err(error)?;
        let [input] = tx.inputs.as_slice() else { return Err(error("retained lifecycle carrier requires exactly one input")); };
        let funding = UtxoEntry::new(self.funding_amount, request.payer_script_public_key.clone(), 0, false);
        let (mass, fee) = price_carrier_for_params_v1(params, object, request.fee_outpoint, &funding).map_err(error)?;
        check_carrier_batch_fees_v1([fee], Some(request.maximum_total_fee_sompi))?;
        let expected = misaka_palw_remote::bundle::carrier_body_v1(
            object, request.fee_outpoint, self.funding_amount, fee, &request.payer_script_public_key, input.signature_script.clone(),
        ).map_err(error)?;
        if input.signature_script.len() != misaka_palw_remote::bundle::placeholder_funding_script_v1().len()
            || self.fee_sompi != fee || self.compute_mass != mass || !tx.id_is_current() || tx.id() != self.transaction_id
            || borsh::to_vec(&tx).map_err(error)? != bytes || borsh::to_vec(&expected).map_err(error)? != bytes {
            return Err(error("retained lifecycle carrier differs from its immutable input, object, fee or signed bytes"));
        }
        Ok(tx)
    }
}

/// Only begin's successfully fsynced immutable intent permits this signer call.
fn retain_signed(
    journal: &Journal, request: &Request, params: &Params, object: &PalwConsensusObjectV2,
    funding: &UtxoEntry, virtual_daa_score: u64, signer: impl FnOnce(u64) -> Result<Transaction, CliError>,
) -> Result<Packet, CliError> {
    if let Some(saved) = journal.inspect::<Packet>(STAGE, request, LIMIT)? {
        saved.transaction(request, params, object)?;
        return Ok(saved);
    }
    request.require_same(params, object)?;
    if funding.script_public_key != request.payer_script_public_key { return Err(error("lifecycle input does not belong to the reviewed payer")); }
    let (compute_mass, fee_sompi) = price_carrier_for_params_v1(params, object, request.fee_outpoint, funding).map_err(error)?;
    check_carrier_batch_fees_v1([fee_sompi], Some(request.maximum_total_fee_sompi))?;
    let Step::Fresh(pending) = journal.begin::<Packet>(STAGE, request, LIMIT)? else {
        return Err(error("another writer completed the lifecycle carrier; reopen its original journal"));
    };
    let tx = signer(fee_sompi)?;
    let packet = Packet {
        native_transaction_hex: faster_hex::hex_string(&borsh::to_vec(&tx).map_err(error)?),
        transaction_id: tx.id(), funding_amount: funding.amount, fee_sompi, compute_mass, virtual_daa_score,
    };
    packet.transaction(request, params, object)?;
    pending.complete(&packet)?;
    let stored = journal.inspect::<Packet>(STAGE, request, LIMIT)?.ok_or_else(|| error("completed lifecycle packet disappeared before transport"))?;
    stored.transaction(request, params, object)?;
    Ok(stored)
}

async fn original_checkpoint(nv: &NodeView, expected: Hash64) -> Result<(), CliError> {
    let current = nv.client.get_sink().await.map_err(error)?.sink;
    if current == expected { return Ok(()); }
    let block = nv.client.get_block(expected, false).await.map_err(error)?;
    let header = kaspa_consensus_core::header::Header::try_from(&block.header).map_err(error)?;
    if block.header.hash != expected || kaspa_consensus_core::hashing::header::hash(&header) != expected
        || !block.verbose_data.is_some_and(|v| v.hash == expected && v.is_chain_block) {
        return Err(error("original lifecycle review checkpoint is no longer on the selected chain; preserve the signed packet"));
    }
    Ok(())
}

/// Advancing the tip cannot change the object, funding input, fee or signature.
/// Ordinary native admission still enforces the object's original deadlines.
async fn restore(nv: &NodeView, request: &Request, packet: &Packet, tx: &Transaction, payer: &kaspa_addresses::Address) -> Result<bool, CliError> {
    let session = nv.client.read_session();
    original_checkpoint(nv, request.reviewed_tip).await?;
    let server = nv.client.get_server_info().await.map_err(error)?;
    if !server.is_synced || server.virtual_daa_score < packet.virtual_daa_score {
        return Err(error("lifecycle recovery requires a synced view at or after the original review"));
    }
    use kaspa_rpc_core::mempool_observation::PoolObservation;
    let pool = PoolObservation::signed(tx, nv.client.get_mempool_entry(tx.id(), false, false).await)
        .map_err(|cause| CliError::rpc(&cause, error(&cause)))?;
    match pool {
        PoolObservation::Present if nv.client.same_read_session(&session) => return Ok(true),
        PoolObservation::Present => return Err(error("lifecycle lookup reconnected. Repeat the original read")),
        // The original input must independently survive the complete
        // address scan below, including orphans, on old and new nodes.
        PoolObservation::Missing | PoolObservation::LegacyUnknown | PoolObservation::Unsupported => (),
    }
    let candidates = candidates_v1(nv, payer, false, true).await?;
    let (_, funding) = select_first_carrier_input(candidates, Some(request.fee_outpoint))
        .ok_or_else(|| error("original lifecycle input is unavailable; retain the original signed packet without re-signing"))?;
    if funding.amount != packet.funding_amount || funding.script_public_key != request.payer_script_public_key {
        return Err(error("original lifecycle input changed; no replacement funding is authorized"));
    }
    original_checkpoint(nv, request.reviewed_tip).await?;
    if !nv.client.same_read_session(&session) {
        return Err(error("lifecycle funding read reconnected. Preserve the original signed packet"));
    }
    Ok(false)
}

async fn duplicate_gate(nv: &NodeView, object: &PalwConsensusObjectV2, allow_duplicate: bool) -> Result<(), CliError> {
    let Some((class_id, root)) = registration_identity_v1(object) else { return Ok(()); };
    let rows: Option<Vec<misaka_palw_remote::register::RegistryRowV1>> =
        nv.client.get_palw_classes().await.ok().map(|t| t.classes.into_iter().map(|c| {
            misaka_palw_remote::register::RegistryRowV1 {
                class_id: c.class_id.parse().unwrap_or_default(), artifact_root: c.artifact_root.parse().unwrap_or_default(),
                registrant_bond: None, lifecycle: c.status,
            }
        }).collect());
    if let Some(note) = duplicate_registration_gate_v1(class_id, root, rows.as_deref(), allow_duplicate)? { eprintln!("warning: {note}"); }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn submit(
    ctx: &Ctx, ks: &KeySource, path: &Path, object: &PalwConsensusObjectV2, summary: &str,
    yes: bool, allow_duplicate: bool, maximum: u64, point: TransactionOutpoint,
    expected: Option<Hash64>, reviewed_tip: Option<Hash64>, reviewed_tip_file: Option<&Path>, directory: &Path,
) -> Result<Vec<String>, CliError> {
    let nv = connect(ctx).await?;
    if nv.params.bondless_model_registration() && registration_identity_v1(object).is_some() {
        return Err(CliError::generic("model additions require hf-proposal and BFT approval"));
    }
    let key = ks.load_key()?;
    let payer = key.funding_address(nv.params.prefix());
    // Reuse the ordinary reviewed-pin reader after every expensive startup step.
    let reviewed_tip = crate::paid_submission::ReviewedBlock {
        pinned_block: reviewed_tip, pinned_block_file: reviewed_tip_file.map(Path::to_path_buf),
    }.resolve().await?;
    let request = Request::new(&nv.params, object, pay_to_address_script(&payer), point, maximum, reviewed_tip, allow_duplicate)?;
    let directory = std::path::absolute(directory).map_err(error)?;
    let journal = Journal::open(&directory, digest(&request)?)?;
    let saved = journal.inspect::<Packet>(STAGE, &request, LIMIT)?;
    let reused = saved.is_some();
    let packet = if let Some(saved) = saved {
        saved.transaction(&request, &nv.params, object)?;
        saved
    } else {
        if nv.client.get_sink().await.map_err(error)?.sink != reviewed_tip {
            return Err(error("PALW_OBJECT_PIN_STALE_BEFORE_SIGNING: reviewed tip changed; no signature was made"));
        }
        duplicate_gate(&nv, object, allow_duplicate).await?;
        let reporter_clock = super::court_reward::review(&nv, [object], Some(reviewed_tip)).await?;
        let candidates = candidates_v1(&nv, &payer, false, true).await?;
        let (_, funding) = select_first_carrier_input(candidates, Some(point))
            .ok_or_else(|| error(format!("requested fee outpoint {point} is unavailable at {payer}")))?;
        let server = nv.client.get_server_info().await.map_err(error)?;
        if !server.is_synced || server.virtual_daa_score < nv.virtual_daa
            || nv.client.get_sink().await.map_err(error)?.sink != reviewed_tip {
            return Err(error("PALW_OBJECT_PIN_STALE_BEFORE_SIGNING: reviewed lifecycle funding view changed; no signature was made"));
        }
        super::court_reward::current(&nv, reporter_clock).await?;
        crate::wallet::ordinary_locks::check(&nv, Some((reviewed_tip, server.virtual_daa_score)), [point]).await?;
        let _writer = nv.writer()?;
        retain_signed(&journal, &request, &nv.params, object, &funding, server.virtual_daa_score,
            |fee| key.build_palw_lifecycle_tx(object, point, &funding, fee).map_err(error))?
    };
    let tx = packet.transaction(&request, &nv.params, object)?;
    if expected.is_some_and(|id| id != tx.id()) { return Err(error("retained lifecycle carrier differs from the reserved transaction ID")); }
    let mut known = false;
    if yes {
        known = restore(&nv, &request, &packet, &tx, &payer).await?;
        if !known {
            super::court_reward::review(&nv, [object], Some(reviewed_tip)).await?;
            crate::wallet::ordinary_locks::signed(&nv, &tx).await?;
            let actual = nv.writer()?.submit(RpcTransaction::from(&tx)).await.map_err(|e| {
                error(format!("lifecycle carrier retained in {}: {e}; reuse only its original signed bytes", directory.display()))
            })?;
            if actual != tx.id() { return Err(error("node returned a different lifecycle transaction ID")); }
        }
    }
    match ctx.output {
        OutputFormat::Json => println!("{}", serde_json::json!({
            "ok": true, "dry_run": !yes, "submitted": yes, "signed": true, "reused_signed_bytes": reused,
            "already_in_mempool": known, "signing_journal": directory,
            "retained_packet": directory.join(format!("{STAGE}.completed.json")),
            "total_fee_sompi": packet.fee_sompi, "maximum_total_fee_sompi": maximum,
            "funding": format!("{}:{}", point.transaction_id, point.index),
            "carriers": [{"object": path, "summary": summary, "txid": tx.id().to_string(),
                "payload_bytes": tx.payload.len(), "compute_mass": packet.compute_mass, "fee_sompi": packet.fee_sompi}],
        })),
        OutputFormat::Human => {
            println!("carrier {} for {} (fee {} sompi)", tx.id(), path.display(), packet.fee_sompi);
            println!("Original signed bytes retained in {}", directory.display());
            if yes { println!("Submitted the retained carrier"); }
            else { println!("Signed preview; nothing was sent. Reuse this journal with --yes to submit these same bytes."); }
        }
    }
    let _ = nv.client.disconnect().await;
    Ok(if yes { vec![tx.id().to_string()] } else { Vec::new() })
}

#[cfg(test)]
mod tests;
