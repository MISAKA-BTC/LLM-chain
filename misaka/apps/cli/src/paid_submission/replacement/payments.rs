//! A public five-input manifest is separate from each local payer seed.
//! Compute one complete quote before signing any fee. A receipt discharges
//! only its exact original. The start references all four registrations.
use super::super::{
    candidate_view::View,
    check_paid_profile, error, selected_carriage,
    signing_journal::{Journal, Step, digest},
    worker_dag,
};
use super::{ResultOf, current, input, publish};
use crate::{CliResult, node::Ctx, wallet};
use kaspa_consensus_core::{
    Hash64,
    config::Config,
    mldsa87_primitives::p2pkh_mldsa87_spk,
    palw_state_v2::{
        PalwBlockContextV2,
        t12_expired::{
            FeeInput,
            payments::{Payments, REGISTRATION_BYTES},
        },
    },
    tx::{Transaction, TransactionOutpoint, UtxoEntry},
};
use kaspa_pq_validator_core::{palw_carrier::prepare_holder_carrier_with_quote, relay_fee_for_compute_mass};
use kaspa_rpc_core::{RpcTransaction, api::rpc::RpcApi};
use libcrux_ml_dsa::ml_dsa_87;
use misaka_palw_remote::tb1_exposure::common_keys::read_operator_seed;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    fs::File,
    path::{Path, PathBuf},
};

#[derive(Debug, clap::Args)]
pub(crate) struct Options {
    #[arg(long)]
    pinned_block: Hash64,
    #[arg(long)]
    contract: Hash64,
    /// Public JSON with five entries in seat order, then the start.
    #[arg(long)]
    manifest: PathBuf,
    /// Original binary consent-0.packet through consent-3.packet.
    #[arg(long)]
    consents: PathBuf,
    #[command(subcommand)]
    action: Action,
}
#[derive(Debug, clap::Subcommand)]
enum Action {
    /// Print the verified quote and plan ID without accessing any payer seed.
    Review,
    /// Fund a single slot (0..3 seat, 4 start) before the first submission.
    Fund {
        #[arg(long)]
        approved_plan: Hash64,
        #[arg(long)]
        index: usize,
        #[arg(long)]
        payer_seed: PathBuf,
        #[arg(long)]
        output_dir: PathBuf,
    },
    /// Verify five payment originals, then send one from its original payer journal.
    Submit {
        #[arg(long)]
        approved_plan: Hash64,
        #[arg(long)]
        index: usize,
        /// Directory containing this payer's original journal. No key is read.
        #[arg(long)]
        payer_dir: PathBuf,
        /// payment-0.borsh through payment-4.borsh.
        #[arg(long)]
        signed_dir: PathBuf,
    },
}

#[derive(Deserialize, Serialize, Clone, Copy)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Source {
    point: TransactionOutpoint,
    payer: Hash64,
    amount: u64,
    accepting_daa: u64,
    is_coinbase: bool,
    fee_cap: u64,
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Manifest {
    inputs: [Source; 5],
    total_cap: u64,
}
impl Source {
    fn funding(self) -> FeeInput {
        FeeInput { point: self.point, payer: self.payer, cap: self.fee_cap }
    }
    fn entry(self) -> UtxoEntry {
        UtxoEntry::new(self.amount, p2pkh_mldsa87_spk(self.payer.as_byte_slice()), self.accepting_daa, self.is_coinbase)
    }
}

fn bounded(path: &Path, limit: u64) -> ResultOf<Vec<u8>> {
    let n = path.symlink_metadata().map_err(error)?.len();
    if n == 0 || n > limit {
        return Err(error("T12 payment input outside size limit"));
    }
    input(path, n as usize)
}

async fn eligible(node: &wallet::NodeView, plan: &Manifest, done: [bool; 4]) -> CliResult {
    let mut seen = Vec::new();
    for (i, s) in plan.inputs.iter().enumerate() {
        if done.get(i) == Some(&true) || seen.contains(&s.payer) {
            continue;
        }
        seen.push(s.payer);
        let addr =
            kaspa_txscript::extract_script_pub_key_address(&s.entry().script_public_key, node.params.prefix()).map_err(error)?;
        let available = wallet::page_all(node, &addr).await?;
        let pending = node.client.get_mempool_entries_by_addresses(vec![addr], true, false).await.map_err(error)?;
        for (j, f) in plan.inputs.iter().enumerate() {
            if f.payer != s.payer || done.get(j) == Some(&true) {
                continue;
            }
            if !available.iter().any(|u| u.outpoint == f.point && u.entry == f.entry() && u.selectable()) {
                return Err(error(format!("T12 fee input {j} unavailable, reserved, immature or changed")));
            }
            let out = kaspa_rpc_core::RpcTransactionOutpoint::from(f.point);
            if pending
                .iter()
                .flat_map(|g| g.sending.iter().chain(&g.receiving))
                .any(|e| e.transaction.inputs.iter().any(|v| v.previous_outpoint == out))
            {
                return Err(error(format!("T12 fee input {j} has a pending spend. Reconcile the saved original")));
            }
        }
    }
    Ok(())
}

fn slot(index: usize) -> String {
    format!("payment-{index}.borsh")
}
const LIMIT: usize = 128 * 1024;
fn original(value: &str) -> ResultOf<Vec<u8>> {
    if value.is_empty() || value.len() > LIMIT || !value.len().is_multiple_of(2) {
        return Err(error("invalid T12 payment record"));
    }
    let mut bytes = vec![0; value.len() / 2];
    faster_hex::hex_decode(value.as_bytes(), &mut bytes).map_err(error)?;
    Ok(bytes)
}
fn decode(bytes: &[u8]) -> ResultOf<Transaction> {
    let tx: Transaction = borsh::from_slice(bytes).map_err(error)?;
    if !tx.id_is_current() || borsh::to_vec(&tx).map_err(error)? != bytes {
        return Err(error("noncanonical T12 transaction"));
    }
    Ok(tx)
}
fn lease(dir: &Path) -> ResultOf<File> {
    let lock = File::open(dir).map_err(error)?;
    misaka_palw_remote::monetary_material::try_exclusive_lease(&lock).map_err(error)?;
    Ok(lock)
}
fn journal_dir(root: &Path, index: usize) -> PathBuf {
    root.join(format!("t12-36536-payment-{index}"))
}

fn retain_fee(journal: &Journal, request: &serde_json::Value, sign: impl FnOnce() -> ResultOf<Transaction>) -> ResultOf<Vec<u8>> {
    let value: String = match journal.begin("fee", request, LIMIT)? {
        Step::Saved(value) => value,
        Step::Fresh(intent) => {
            let tx = sign()?;
            let bytes = borsh::to_vec(&tx).map_err(error)?;
            intent.complete(&faster_hex::hex_string(&bytes))?;
            journal.inspect("fee", request, LIMIT)?.ok_or_else(|| error("T12 payment lost after signing"))?
        }
    };
    original(&value)
}

async fn fresh(node: &wallet::NodeView, header: &kaspa_rpc_core::RpcHeader, cut: &View, end: u64) -> CliResult {
    current(node, header.hash, header.daa_score).await?;
    let dag = worker_dag(node).await?;
    if dag.virtual_daa_score < header.daa_score
        || dag.virtual_daa_score >= end
        || !dag.virtual_parent_hashes.contains(&header.hash)
        || *cut != View::new(dag.sink, dag.virtual_daa_score, dag.virtual_parent_hashes)
    {
        return Err(error("T12 selected or virtual state changed, or enrollment expired. Recheck saved originals"));
    }
    Ok(())
}

fn verify_group(review: &Payments<'_>, dir: &Path, index: usize) -> ResultOf<Transaction> {
    let mut target = None;
    for i in 0..5 {
        let bytes = bounded(&dir.join(slot(i)), 65536)?;
        let tx = decode(&bytes)?;
        review.verify(i, &tx).map_err(error)?;
        if i == index {
            target = Some(tx)
        }
    }
    target.ok_or_else(|| error("unknown payment slot"))
}

pub(crate) async fn run(ctx: &Ctx, opts: Options) -> CliResult {
    let Options { pinned_block: tip, contract, manifest, consents, action } = opts;
    if ctx.network != "testnet-12"
        || ctx.paid_devnet.is_some()
        || ctx.palw_drill_genesis_salt.is_some()
        || !ctx.rpc.as_deref().is_some_and(crate::node::paid_devnet_rpc_is_loopback)
    {
        return Err(error("T12 payments require explicit numeric loopback RPC on testnet-12"));
    }
    let plan: Manifest = serde_json::from_slice(&bounded(&manifest, 32 << 10)?).map_err(error)?;
    let mut packets = Vec::new();
    for i in 0..4 {
        packets.push(input(&consents.join(format!("consent-{i}.packet")), REGISTRATION_BYTES)?)
    }
    let node = wallet::connect(ctx).await?;
    if node.params.palw_t12_enrollment.as_ref().is_none_or(|r| r.id() != contract) {
        return Err(error("T12 replacement contract is not installed"));
    }
    check_paid_profile(&node).await?;
    let dag = worker_dag(&node).await?;
    if dag.sink != tip {
        return Err(error("stale T12 payment pin"));
    }
    let cut = View::new(tip, dag.virtual_daa_score, dag.virtual_parent_hashes);
    let (view, head) = selected_carriage(&node, tip).await?;
    let at = PalwBlockContextV2 { block: tip, daa_score: head.daa_score, blue_score: head.blue_score, subsidy: 0 };
    let review = Payments::review(
        &node.params,
        &view.state,
        &at,
        contract,
        std::array::from_fn(|i| packets[i].as_slice()),
        plan.inputs.map(Source::funding),
        plan.inputs.map(Source::entry),
        plan.total_cap,
        |mass| Some(relay_fee_for_compute_mass(mass)),
    )
    .map_err(error)?;
    let end = review.deadline_exclusive();
    let done = review.selected();
    let quote = review.quote();
    let ids = review.ids();
    let fees = quote.costs.map(|c| c.fee);
    let plan_id = digest(&(
        "T12-36536-payments-v1",
        node.params.consensus_params_id().to_string(),
        contract,
        &plan,
        ids,
        quote.reference,
        fees,
    ))?;
    let index = match &action {
        Action::Review => None,
        Action::Fund { approved_plan, index, .. } | Action::Submit { approved_plan, index, .. } => {
            if *approved_plan != plan_id || *index >= 5 {
                return Err(error("unreviewed plan or invalid T12 payment slot"));
            }
            Some(*index)
        }
    };
    let report = json!({"contract":contract,"planId":plan_id,"tip":tip,"selected":done,"ids":ids,"feeSompi":fees,
        "totalSompi":quote.total_fee,"deadlineExclusive":end});
    eligible(&node, &plan, done).await?;
    fresh(&node, &head, &cut, end).await?;
    let Some(i) = index else {
        println!("{report}");
        return Ok(());
    };
    let request = json!({"planId":plan_id,"index":i,"tx":ids[i]});
    match action {
        Action::Review => unreachable!(),
        Action::Fund { payer_seed, output_dir, .. } => {
            if done != [false; 4] {
                return Err(error("T12 enrollment in progress. Use only the five pre-signed originals"));
            }
            let path = payer_seed.canonicalize().map_err(error)?;
            let root = path.parent().ok_or_else(|| error("missing payer directory"))?;
            let _lease = lease(root)?;
            let pair = ml_dsa_87::generate_key_pair(read_operator_seed(&payer_seed).map_err(error)?);
            let f = plan.inputs[i];
            let (prepared, cost) = prepare_holder_carrier_with_quote(
                &Config::new(node.params.clone()),
                &pair.verification_key,
                f.point,
                &f.entry(),
                review.payload(i).map_err(error)?.to_vec(),
                f.fee_cap,
            )
            .map_err(error)?;
            let expected = quote.costs[i];
            if (cost.fee_sompi, cost.compute_mass, cost.transient_mass, cost.storage_mass)
                != (expected.fee, expected.compute, expected.transient, expected.storage)
                || prepared.unsigned_transaction().id() != ids[i]
            {
                return Err(error("payer quote differs from native T12 plan"));
            }
            // Bind all local slots together before opening a per-slot intent.
            Journal::open(&root.join("t12-36536-payer-plan"), plan_id)?;
            let journal = Journal::open(&journal_dir(root, i), plan_id)?;
            let bytes = retain_fee(&journal, &request, || prepared.sign(&pair).map_err(error))?;
            let tx = decode(&bytes)?;
            prepared.verify_signed(&tx).map_err(error)?;
            review.verify(i, &tx).map_err(error)?;
            fresh(&node, &head, &cut, end).await?;
            publish(&output_dir.join(slot(i)), &bytes)?;
            println!("{}", json!({"planId":plan_id,"index":i,"signedOriginal":ids[i],"submitted":false}));
        }
        Action::Submit { payer_dir, signed_dir, .. } => {
            if done.get(i) == Some(&true) || (i == 4 && done != [true; 4]) {
                return Err(error("T12 registration already selected or closing before all four receipts"));
            }
            let tx = verify_group(&review, &signed_dir, i)?;
            let saved = borsh::to_vec(&tx).map_err(error)?;
            let root = payer_dir.canonicalize().map_err(error)?;
            let _lease = lease(&root)?;
            Journal::resume(&root.join("t12-36536-payer-plan"), plan_id)?;
            let journal = Journal::resume(&journal_dir(&root, i), plan_id)?;
            let value: String = journal.inspect("fee", &request, LIMIT)?.ok_or_else(|| error("payer journal lacks original"))?;
            if original(&value)? != saved {
                return Err(error("T12 payment differs from local payer journal"));
            }
            let wire = RpcTransaction::from(&tx);
            if Transaction::try_from(wire.clone()).map_err(error)? != tx {
                return Err(error("T12 RPC roundtrip differs"));
            }
            fresh(&node, &head, &cut, end).await?;
            let send = json!({"payment":request,"full":kaspa_consensus_core::hashing::tx::hash(&tx)});
            let pending = match journal.begin::<Hash64>("submit", &send, 4096)? {
                Step::Fresh(intent) => intent,
                Step::Saved(_) => return Err(error("already submitted. Reconcile the saved transaction on the selected chain")),
            };
            let id = node.client.submit_transaction(wire, false).await.map_err(|e| {
                error(format!("T12 submit outcome requires reconciliation for {}. No automatic resubmission: {e}", ids[i]))
            })?;
            if id != ids[i] {
                return Err(error("T12 node returned a different transaction ID"));
            }
            pending.complete(&id)?;
            println!("{}", json!({"planId":plan_id,"index":i,"rpcAccepted":id,"selectedConfirmed":false}));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payment_original_survives_reopen_and_lost_submit_ack() {
        use kaspa_consensus_core::config::params::palw_t12_shipped_params;
        let config = Config::new(palw_t12_shipped_params());
        let signer = ml_dsa_87::generate_key_pair([19; 32]);
        let payer = kaspa_hashes::blake2b_512_address_payload(signer.verification_key.as_slice());
        let dir = tempfile::tempdir().unwrap();
        for (index, size, tag, fee) in [(0, 33964, b"T12XKP01", 652062), (4, 2180, b"T12XKC01", 254762)] {
            let src = Source {
                point: TransactionOutpoint::new(Hash64::from_u64_word(19 + index as u64), 0),
                payer,
                amount: 6081608351,
                accepting_daa: 21213,
                is_coinbase: true,
                fee_cap: fee,
            };
            let mut payload = vec![0; size];
            payload[..8].copy_from_slice(tag);
            let quote = |cap| {
                prepare_holder_carrier_with_quote(&config, &signer.verification_key, src.point, &src.entry(), payload.clone(), cap)
            };
            assert!(quote(fee - 1).is_err());
            let (prepared, cost) = quote(fee).unwrap();
            assert_eq!(cost.fee_sompi, fee);
            let id = prepared.unsigned_transaction().id();
            let root = journal_dir(dir.path(), index);
            let journal = Journal::open(&root, id).unwrap();
            let request = json!({"test":id,"slot":index});
            let raw = retain_fee(&journal, &request, || prepared.sign(&signer).map_err(error)).unwrap();
            let tx = decode(&raw).unwrap();
            assert_eq!(tx.id(), id);
            prepared.verify_signed(&tx).unwrap();
            let wire = RpcTransaction::from(&tx);
            assert_eq!(Transaction::try_from(wire).unwrap(), tx);
            assert!(decode(&raw[1..]).is_err());
            let reloaded = Journal::resume(&root, id).unwrap();
            assert_eq!(retain_fee(&reloaded, &request, || panic!("re-signed")).unwrap(), raw);
            assert!(retain_fee(&reloaded, &json!({"different":true}), || panic!("changed request")).is_err());
            assert!(matches!(reloaded.begin::<Hash64>("submit", &request, 4096), Ok(Step::Fresh(_))));
            assert!(Journal::resume(&root, id).unwrap().begin::<Hash64>("submit", &request, 4096).is_err());
        }
    }

    #[test]
    fn payment_actions_require_separate_explicit_inputs() {
        use clap::Parser;
        let h = Hash64::from_u64_word(12).to_string();
        let mut args = vec![
            "misaka",
            "--network",
            "testnet-12",
            "mining",
            "t12-payments",
            "--contract",
            &h,
            "--pinned-block",
            &h,
            "--manifest",
            "plan.json",
            "--consents",
            ".",
        ];
        args.push("review");
        crate::Cli::try_parse_from(args.clone()).unwrap();
        args.pop();
        args.extend(["fund", "--index", "0", "--payer-seed", "key", "--output-dir", "."]);
        assert!(crate::Cli::try_parse_from(args.clone()).is_err());
        args.extend(["--approved-plan", &h]);
        crate::Cli::try_parse_from(args).unwrap();
    }
}
