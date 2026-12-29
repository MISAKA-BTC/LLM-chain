//! RFC-0017 §10. Read, sign and fund are separate operator actions.
//! Never sign the state carriage's parent as the next template's parent.
use super::{
    ReviewedBlock, error, mad2_intake_carriage,
    signing_journal::{Journal, Step, digest},
};
use crate::{CliError, CliResult, node::Ctx, wallet};
use kaspa_consensus_core::{
    Hash64,
    config::Config,
    palw_tb1::mad2_admission::control::{
        self,
        stop_review::{CheckedStop, Review},
    },
    tx::Transaction,
};
use kaspa_rpc_core::{RpcTransaction, api::rpc::RpcApi};
use libcrux_ml_dsa::ml_dsa_87::{MLDSA87Signature, MLDSA87VerificationKey};
use misaka_cli::paid_hex64;
use misaka_palw_remote::tb1_exposure::{
    holder_key,
    mad2_ballot::{AdmissionRoster, AdmissionSignature},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    fs::File,
    path::{Path, PathBuf},
};

#[derive(clap::Args, Debug)]
pub(crate) struct Terms {
    #[command(flatten)]
    reviewed: ReviewedBlock,
    #[arg(long)]
    model: Hash64,
    #[arg(long)]
    cause: Hash64,
    #[arg(long)]
    deadline_exclusive: u64,
    /// Public stop roster for the active generation, in seat order.
    #[arg(long)]
    stop_roster: PathBuf,
}

pub(crate) enum Operation {
    Review,
    Sign { slot: u32, directory: PathBuf, approved_message: Hash64 },
    Fund { signatures: PathBuf, funding: PathBuf, journal: PathBuf, output_packet: PathBuf, approved_message: Hash64 },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Roster {
    network: String,
    genesis: Hash64,
    epoch: u64,
    fault_budget: u32,
    stop_keys_hex: Vec<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Vote {
    slot: u32,
    message: Hash64,
    signature_hex: String,
}

fn decode<const N: usize>(raw: &str) -> Result<[u8; N], CliError> {
    if raw.len() != N * 2 {
        return Err(error("wrong MODEL_STOP key or signature length"));
    }
    let mut bytes = [0; N];
    faster_hex::hex_decode(raw.as_bytes(), &mut bytes).map_err(error)?;
    Ok(bytes)
}

fn quorum(stop: &CheckedStop, roster: &AdmissionRoster<'_>, path: &Path) -> Result<(Vec<u8>, Hash64), CliError> {
    let mut votes: Vec<Vote> = serde_json::from_slice(&paid_hex64::read(path, 2 << 20).map_err(error)?).map_err(error)?;
    votes.sort_by_key(|v| v.slot);
    if votes.len() != 2 * roster.fault_budget as usize + 1
        || votes.windows(2).any(|v| v[0].slot == v[1].slot)
        || votes.iter().any(|v| v.slot as usize >= roster.keys.len() || v.message != stop.message())
    {
        return Err(error("expected distinct MODEL_STOP seats for the reviewed message"));
    }
    let signatures = votes.iter().map(|v| decode(&v.signature_hex).map(MLDSA87Signature::new)).collect::<Result<Vec<_>, _>>()?;
    let rows = votes.iter().zip(&signatures).map(|(v, signature)| AdmissionSignature { slot: v.slot, signature }).collect::<Vec<_>>();
    roster.checked_stop_payload(stop, &rows).map_err(error)
}

async fn current(node: &wallet::NodeView, tip: Hash64) -> CliResult {
    if node.client.get_block_dag_info().await.map_err(error)?.sink != tip {
        return Err(error("MODEL_STOP parent changed; do not retarget a signed vote"));
    }
    Ok(())
}

pub(crate) async fn run(ctx: &Ctx, terms: Terms, operation: Operation) -> CliResult {
    let input: Roster = serde_json::from_slice(&paid_hex64::read(&terms.stop_roster, 1 << 20).map_err(error)?).map_err(error)?;
    let keys = input.stop_keys_hex.iter().map(|s| decode::<2592>(s)).collect::<Result<Vec<_>, _>>()?;
    let assignment = control::assignment(input.epoch, input.fault_budget, keys.iter().map(|k| k.as_slice()))
        .ok_or_else(|| error("invalid MODEL_STOP roster"))?;
    let public = keys.iter().copied().map(MLDSA87VerificationKey::new).collect::<Vec<_>>();
    let roster = AdmissionRoster {
        chain_id: &input.network,
        genesis: input.genesis,
        epoch: input.epoch,
        keys: &public,
        fault_budget: input.fault_budget,
    };
    let node = wallet::connect(ctx).await?;
    if input.network != node.params.net.to_string() || input.genesis != node.params.genesis.hash {
        return Err(error("MODEL_STOP roster differs from network or genesis"));
    }
    let fee = match &operation {
        Operation::Fund { funding, .. } => Some(super::spendable_fee_input(&node, funding).await?),
        _ => None,
    };
    let point = fee.as_ref().map(|f| f.point);
    let tip = terms.reviewed.resolve_at(&node).await?;
    let (view, head) = mad2_intake_carriage(&node, tip).await?;
    let review = Review::read(&view.state, &node.params, terms.model, terms.cause, terms.deadline_exclusive, point)
        .ok_or_else(|| error("no eligible stop at the committed parent"))?;
    let mut key = format!("{tip}/{}/{}/{}", terms.model, terms.cause, terms.deadline_exclusive);
    if let Some(p) = point {
        key.push_str(&format!("/{}/{}", p.transaction_id, p.index));
    }
    let kind = "mad2-model-stop-v1";
    let response = node
        .client
        .get_palw_fence_schedule(kaspa_rpc_core::GetPalwFenceScheduleRequest { view: kind.into(), key })
        .await
        .map_err(error)?;
    if !response.available || !response.found || response.now_daa != head.daa_score || response.view_json.len() > 8192 {
        return Err(error("MODEL_STOP current native state unavailable or ineligible"));
    }
    let body: serde_json::Value = serde_json::from_str(&response.view_json).map_err(error)?;
    let stop = review
        .check_child(tip, head.daa_score, &body["review"])
        .ok_or_else(|| error("native stop terms changed between committed parent and selected tip"))?;
    if stop.assignment() != assignment
        || body
            != json!({"kind":kind,"selectedBlock":tip,"genesis":input.genesis,
        "fee":point,"review":stop.view()})
    {
        return Err(error("MODEL_STOP review differs from selected governance"));
    }
    let message = stop.message();
    current(&node, tip).await?;
    match operation {
        Operation::Review => println!("{}", stop.view()),
        Operation::Sign { approved_message, slot, directory } => {
            if approved_message != message {
                return Err(error("MODEL_STOP review changed"));
            }
            let key = holder_key::load_signing_seat(&directory, &keys, slot as usize).map_err(error)?;
            current(&node, tip).await?;
            let _writer = node.writer()?;
            let signature = roster
                .sign_checked_stop(&node.params, &stop, &directory, slot, &key, paid_hex64::randomness().map_err(error)?)
                .map_err(error)?;
            println!(
                "{}",
                serde_json::to_string(&Vote { slot, message, signature_hex: faster_hex::hex_string(signature.as_slice()) })
                    .map_err(error)?
            );
        }
        Operation::Fund { approved_message, signatures, journal, output_packet, .. } => {
            if approved_message != message {
                return Err(error("MODEL_STOP funding review changed"));
            }
            let fee = fee.ok_or_else(|| error("missing fee input"))?;
            let (payload, marker) = quorum(&stop, &roster, &signatures)?;
            let intent = json!({"genesis":input.genesis,"message":message,"marker":marker,"payload":digest(&payload)?,
                "point":fee.point,"output":fee.output,"daa":fee.accepting_daa,"cap":fee.approved_fee_cap()});
            drop(node.writer()?);
            let record = Journal::open(&journal, digest(&intent)?)?;
            let lease = File::open(&journal).map_err(error)?;
            misaka_palw_remote::monetary_material::try_exclusive_lease(&lease).map_err(error)?;
            super::check_spendable_fee_input(&node, &fee).await?;
            current(&node, tip).await?;
            let tx: RpcTransaction = match record.begin("model-stop", &intent, 1 << 20)? {
                Step::Saved(tx) => tx,
                Step::Fresh(pending) => {
                    let tx = paid_hex64::fund(&Config::new(node.params.clone()), fee, payload.clone()).map_err(error)?;
                    pending.complete(&tx)?;
                    tx
                }
            };
            let native = Transaction::try_from(tx.clone()).map_err(error)?;
            if native.inputs.len() != 1
                || Some(native.inputs[0].previous_outpoint) != point
                || native.payload != payload
                || stop.marker(&native) != Some(marker)
            {
                return Err(error("saved stop differs from reviewed terms"));
            }
            super::check_work_group_mass(&node.params, std::slice::from_ref(&native))?;
            let packet = json!({"stage":"stop","selectedParent":view.parent,"templateParent":tip,
                "marker":marker,"deadlineExclusive":terms.deadline_exclusive,"transactionId":native.id(),"transaction":tx});
            current(&node, tip).await?;
            super::write_new_json(&output_packet, &packet)?;
            println!("{}", json!({"message":message,"marker":marker,"transactionId":native.id(),"templateParent":tip}));
        }
    }
    Ok(())
}
