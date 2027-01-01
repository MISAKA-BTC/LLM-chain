//! The selected parent supplies both the read limits and upload cursor.
//! By default this prepares a statement or an unfunded carrier only.
mod payment;
pub(crate) mod storage;
use super::{error, mad2_intake_carriage};
use crate::{CliError, CliResult, node::Ctx, wallet};
use kaspa_consensus_core::{
    Hash64,
    mldsa87_primitives::MLDSA87_SIGNATURE_LEN,
    palw_gc2::court_v3::{
        TAG,
        accepted::{FilingInputs, Lease, Record, source},
        upload::{Approval, Start},
    },
    tx::{TransactionOutpoint, UtxoEntry},
};
use kaspa_rpc_core::api::rpc::RpcApi;
use misaka_cli::paid_hex64::read;
use misaka_palw_sdk::resident_job::provider::{self, Filing, Proposal};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

#[derive(Debug, clap::Args)]
pub(crate) struct Args {
    #[arg(long)]
    pinned_block: Hash64,
    #[arg(long)]
    claim: Hash64,
    #[arg(long)]
    reservation: Hash64,
    /// JSON operation and public inputs. Lease, Start and approvals use their original Borsh encoding.
    #[arg(long)]
    spec: PathBuf,
    /// One file per actor in actor order. Omit for a statement. Forbidden on continuation.
    #[arg(long)]
    approval: Vec<PathBuf>,
    #[command(flatten)]
    payment: payment::Options,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Coin {
    point: TransactionOutpoint,
    entry: UtxoEntry,
}

#[derive(Deserialize)]
#[serde(tag = "operation", rename_all = "camelCase", deny_unknown_fields)]
enum Request {
    Publish { lease: PathBuf, economic: bool },
    First { start: PathBuf, witness: PathBuf, deposit: Coin, ordinary: Coin, fee: u64 },
    Next { start: PathBuf, witness: PathBuf, ordinary: Coin, fee: u64 },
}

fn decode<T: borsh::BorshDeserialize>(path: &Path, limit: usize) -> Result<T, CliError> {
    borsh::from_slice(&read(path, limit).map_err(error)?).map_err(error)
}

fn approvals(paths: &[PathBuf], expected: usize) -> Result<Vec<Approval>, CliError> {
    if paths.len() != expected || expected == 0 {
        return Err(error("provide every required detached Court approval exactly once"));
    }
    paths.iter().map(|p| decode(p, 64 + 4 + MLDSA87_SIGNATURE_LEN)).collect()
}

fn statement((digest, context): (Hash64, &[u8]), deadline: u64, actors: Vec<Hash64>) -> Value {
    json!({"stage":"statement","actors":actors,"message":digest,"contextHex":faster_hex::hex_string(context),
        "inclusiveDeadlineMs":deadline.to_string()})
}

fn include_payload(report: &mut Value, raw: &[u8], stage: &str) {
    report["stage"] = json!(stage);
    report["unfundedPayloadHex"] = json!(faster_hex::hex_string(raw));
}

fn check_coins(source_id: Hash64, deposit: Option<&Coin>, ordinary: &Coin, fee: u64) -> Result<(), CliError> {
    if fee == 0
        || ordinary.entry.amount < fee
        || source(ordinary.point).map_err(error)? == source_id
        || match deposit {
            Some(d) => source(d.point).map_err(error)? != source_id,
            None => false,
        }
    {
        return Err(error("Court deposit and per-part fee require distinct original sources and sufficient fee value"));
    }
    Ok(())
}

pub(crate) async fn run(ctx: &Ctx, args: Args) -> CliResult {
    let Args { pinned_block: tip, claim, reservation, spec, approval, payment } = args;
    let request: Request = serde_json::from_slice(&read(&spec, 32 << 10).map_err(error)?).map_err(error)?;
    let node = wallet::connect(ctx).await?;
    let client = &node.client;
    let params = &node.params;
    let session = client.read_session();
    let (view, _) = mad2_intake_carriage(&node, tip).await?;
    let (context, witness_limit) = view.state.gc2_court_input_limits_v3(claim, reservation).map_err(error)?;
    let root = view.committed_root;
    drop(view);
    let mut packet = None;
    let mut filing_coins = None;
    let mut report = match request {
        Request::Publish { lease, economic } => {
            let lease: Lease = decode(&lease, context as usize)?;
            let proposal = Proposal::prepare(client, params, tip, claim, reservation, &lease, economic).await.map_err(error)?;
            let a = proposal.statement();
            let mut result = statement(proposal.message_and_context(), proposal.inclusive_deadline_ms(), a.lease.providers.clone());
            result["operation"] = json!("publish");
            result["economic"] = json!(economic);
            result["announcementBorshHex"] = json!(faster_hex::hex_string(&borsh::to_vec(a).map_err(error)?));
            if !approval.is_empty() {
                let signatures = approvals(&approval, lease.providers.len())?;
                let raw = proposal.payload(client, params, signatures).await.map_err(error)?;
                include_payload(&mut result, &raw, "detachedApprovalsVerified");
                packet = Some(raw);
            }
            result
        }
        filing => {
            let (start, witness, deposit, ordinary, fee) = match filing {
                Request::First { start, witness, deposit, ordinary, fee } => (start, witness, Some(deposit), ordinary, fee),
                Request::Next { start, witness, ordinary, fee } if approval.is_empty() => (start, witness, None, ordinary, fee),
                _ => return Err(error("continuation uses the selected Start and takes no new approvals")),
            };
            let s: Start = decode(&start, context as usize)?;
            if s.case.violation.claim != claim || s.bytes > witness_limit {
                return Err(error("Court Start differs from claim or exceeds the selected witness allowance"));
            }
            check_coins(s.source, deposit.as_ref(), &ordinary, fee)?;
            let witness = read(&witness, s.bytes as usize).map_err(error)?;
            let inputs = FilingInputs {
                deposit: deposit.as_ref().map(|d| (d.point, &d.entry)),
                ordinary: (ordinary.point, &ordinary.entry),
                fee,
            };
            let mut result = if deposit.is_some() {
                let candidate = Filing::prepare(client, params, tip, reservation, &s, &witness, inputs).await.map_err(error)?;
                let mut actors = vec![s.claimant, s.payer];
                actors.sort_unstable();
                actors.dedup();
                let count = actors.len();
                let mut result = statement(candidate.message_and_context(), candidate.inclusive_deadline_ms(), actors);
                if !approval.is_empty() {
                    let raw = candidate.payload(client, params, approvals(&approval, count)?).await.map_err(error)?;
                    include_payload(&mut result, &raw, "detachedApprovalsVerified");
                    packet = Some(raw);
                }
                result["operation"] = json!("first");
                result["deposit"] = json!(inputs.deposit.map(|(p, _)| p));
                result["lockedIfAcceptedSompi"] = json!(s.quote.total().map_err(error)?.to_string());
                result
            } else {
                let (raw, deadline) =
                    provider::continuation(client, params, tip, reservation, &s, &witness, inputs).await.map_err(error)?;
                let mut result = next(&raw, deadline)?;
                include_payload(&mut result, &raw, "selectedPrefixVerified");
                packet = Some(raw);
                result
            };
            // Local witness, before splitting. Count once per case, separately
            // from the signed carrier and the receiving peers' wire counters.
            result["witnessBytes"] = json!(witness.len());
            result["aboveEvidenceTarget"] = json!(witness.len() > 1_000_000);
            result["caseDigest"] = json!(s.case.digest);
            result["generation"] = json!(s.generation.to_string());
            result["ordinary"] = json!(ordinary.point);
            result["proposedFeeSompi"] = json!(fee.to_string());
            filing_coins = Some((deposit, ordinary, fee));
            result
        }
    };
    report["claim"] = json!(claim);
    report["reservation"] = json!(reservation);
    report["pinnedBlock"] = json!(tip);
    report["stateRoot"] = json!(root);
    report["funded"] = json!(false);
    report["submitted"] = json!(false);
    if client.get_block_dag_info().await.map_err(error)?.sink != tip || !client.same_read_session(&session) {
        return Err(error("refresh the selected Court parent after tip or connection change"));
    }
    if let Some(raw) = packet {
        let digest = payment::payload_id(&raw);
        report["payloadId"] = json!(digest);
        if payment.payment.is_some() {
            payment.execute(&node, &session, tip, root, raw, filing_coins, &mut report).await?;
        }
    } else if payment.payment.is_some() {
        return Err(error("a statement without verified approvals cannot authorize payment"));
    }
    println!("{report}");
    Ok(())
}

fn next(raw: &[u8], deadline: u64) -> Result<Value, CliError> {
    let body = raw.strip_prefix(TAG.as_slice()).ok_or_else(|| error("expected Court carrier"))?;
    let Record::Next { index, origin, .. } = borsh::from_slice(body).map_err(error)? else {
        return Err(error("expected continuation"));
    };
    Ok(json!({"operation":"next","index":index,"firstBlock":origin.block,"inclusiveDeadlineMs":deadline.to_string()}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn initial_deposit_is_never_an_ordinary_input_after_restart() {
        let coin = |index| Coin {
            point: TransactionOutpoint::new(Hash64::default(), index),
            entry: UtxoEntry { amount: 8, ..Default::default() },
        };
        let (deposit, ordinary) = (coin(1), coin(2));
        let id = source(deposit.point).unwrap();
        assert!(check_coins(id, Some(&deposit), &ordinary, 8).is_ok());
        assert!(check_coins(id, None, &ordinary, 8).is_ok());
        assert!(check_coins(id, Some(&ordinary), &deposit, 1).is_err());
        assert!(check_coins(id, Some(&deposit), &deposit, 1).is_err());
        assert!(check_coins(id, None, &deposit, 1).is_err());
        assert!(check_coins(id, None, &ordinary, 9).is_err());
    }
    #[test]
    fn a_preview_has_no_payload_and_a_retry_cannot_supply_an_index() {
        let preview = statement((Hash64::default(), TAG), u64::MAX, vec![]);
        assert!(preview.get("unfundedPayloadHex").is_none());
        assert_eq!(preview["inclusiveDeadlineMs"], u64::MAX.to_string());
        let mut input = json!({"operation":"next","witness":"raw","start":"start","fee":1,
            "ordinary":{"point":TransactionOutpoint::new(Hash64::default(),3),"entry":UtxoEntry::default()}});
        assert!(serde_json::from_value::<Request>(input.clone()).is_ok());
        for extra in ["index", "deposit", "deadline", "approval"] {
            input[extra] = input["ordinary"].clone();
            assert!(serde_json::from_value::<Request>(input.clone()).is_err());
            input.as_object_mut().unwrap().remove(extra);
        }
    }
}
