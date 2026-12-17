//! Four independent local paid Devnet readers. No public fallback and no
//! signing from an unsigned packet or operator-supplied settlement flag.
use crate::{
    CliError, CliResult, exit,
    keys::{KeySource, require_key_file_mode},
    node::Ctx,
    paid_submission, wallet,
};
use clap::{Args, Subcommand};
use kaspa_addresses::{Address, Version};
use kaspa_consensus_core::{
    Hash64,
    market_external_v2::{LOCK_TAG, PayoutPolicy, Request},
    tx::TransactionOutpoint,
};
use kaspa_rpc_core::{
    GetPalwFenceScheduleRequest, RpcTransaction,
    api::rpc::RpcApi,
    market_payout::{Funding, Response, VIEW},
};
use misaka_palw_sdk::external_fulfillment::payout::{Action, Journal, Plan};
use std::{
    collections::HashSet,
    net::SocketAddr,
    path::PathBuf,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

fn error(e: impl ToString) -> CliError {
    CliError::new(exit::GENERIC, e.to_string())
}
fn millis() -> Result<u64, CliError> {
    SystemTime::now().duration_since(UNIX_EPOCH).map_err(error)?.as_millis().try_into().map_err(error)
}

#[derive(Subcommand, Debug)]
pub(crate) enum Command {
    /// Create a fresh private namespace once, outside node snapshots and IBD.
    Initialize {
        #[arg(long)]
        policy: Hash64,
        #[arg(long)]
        journal: PathBuf,
    },
    /// Sign and submit at most once per stage. An unconfirmed dispatch stays on hold pending four-node reconciliation.
    Run(Run),
}

#[derive(Args, Debug)]
pub(crate) struct Run {
    #[arg(long)]
    policy: Hash64,
    #[arg(long)]
    journal: PathBuf,
    /// Three additional distinct local wRPC host:port pairs, besides --rpc.
    #[arg(long, num_args = 3)]
    observers: Vec<SocketAddr>,
    #[arg(long)]
    source: String,
    #[arg(long)]
    source_block: Hash64,
    #[arg(long)]
    lock_fee_input: String,
    #[arg(long)]
    lock_fee_block: Hash64,
    #[arg(long)]
    payout_fee_input: String,
    #[arg(long)]
    payout_fee_block: Hash64,
    #[arg(long)]
    amount_sompi: u64,
    #[arg(long)]
    nonce: u64,
    #[arg(long)]
    owner_key_file: String,
    #[arg(long)]
    escrow_key_file: String,
    /// Authorize both capped stages of this exact isolated policy and funding plan.
    #[arg(long)]
    yes: bool,
}

impl Run {
    fn plan(&self, p: PayoutPolicy) -> Result<Plan, CliError> {
        let fund = |name: &str, accepting_block| -> Result<Funding, CliError> {
            Ok(Funding { point: crate::bond::parse_outpoint(name)?, accepting_block })
        };
        let funding = [
            fund(&self.source, self.source_block)?,
            fund(&self.lock_fee_input, self.lock_fee_block)?,
            fund(&self.payout_fee_input, self.payout_fee_block)?,
        ];
        let request = Request {
            network: p.network,
            genesis: p.genesis,
            owner: p.owner,
            asset: p.asset,
            amount: self.amount_sompi.into(),
            nonce: self.nonce,
            destination: p.destination,
            policy: self.policy,
            source: Request::source_id(&funding[0].point),
        };
        if !p.matches(&request) {
            return Err(error("request outside pinned policy"));
        }
        Ok(Plan { request, funding })
    }
}

async fn read(node: &wallet::NodeView, j: &Journal, p: PayoutPolicy, identity: &str) -> Result<Response, CliError> {
    if node.client.get_info().await.map_err(error)?.p2p_id != identity {
        return Err(error("observer identity changed"));
    }
    paid_submission::check_paid_profile(node).await?;
    wallet::node_import_verdict(&node.params, &node.client.get_palw_node_status().await.map_err(error)?)?;
    let tip = node.client.get_sink().await.map_err(error)?.sink;
    let q = j.query(tip);
    let key = q.encode().map_err(error)?;
    let answer = node
        .client
        .get_palw_fence_schedule(GetPalwFenceScheduleRequest { view: VIEW.into(), key: key.clone() })
        .await
        .map_err(error)?;
    if !answer.available
        || !answer.found
        || answer.view_json.len() > 40_000
        || node.params.market_external_payout_policy(answer.now_daa) != Some(p)
    {
        return Err(error("isolated payout publication unavailable"));
    }
    let doc: serde_json::Value = serde_json::from_str(&answer.view_json).map_err(error)?;
    if doc["kind"] != VIEW || doc["key"] != key {
        return Err(error("payout RPC query mismatch"));
    }
    let response = Response::decode(doc["observation"].as_str().ok_or_else(|| error("missing observation"))?).map_err(error)?;
    if let Response::Observed(s) = &response {
        let mut points = q.funding.map(|f| f.point).to_vec();
        if let Some(r) = s.row {
            points.push(TransactionOutpoint::new(r.intent_tx, 0))
        }
        let owners =
            [p.owner, p.escrow].map(|a| Address::new(node.params.prefix(), Version::PubKeyHashMlDsa87, &a.as_bytes())).to_vec();
        // Include local Panel and stake reservations that are not consensus state.
        if s.available && (s.row.is_none() || (s.lock_protected && s.row.is_some_and(|r| r.paid.is_none()))) {
            for (idx, owner) in owners.iter().enumerate() {
                if idx == 0 && s.row.is_some() {
                    continue;
                }
                let coins = wallet::page_all(node, owner).await?;
                for i in if idx == 0 { 0..2 } else { 2..3 } {
                    if !coins.iter().any(|c| {
                        c.outpoint == q.funding[i].point && !c.bonded && !c.reserved && Some(&c.entry) == s.funding[i].as_ref()
                    }) {
                        return Ok(Response::Pending);
                    }
                }
            }
        }
        let pending = node.client.get_mempool_entries_by_addresses(owners, true, false).await.map_err(error)?;
        for e in pending.iter().flat_map(|r| r.sending.iter().chain(&r.receiving)) {
            let tx = &e.transaction;
            if tx.inputs.iter().any(|i| points.contains(&i.previous_outpoint.clone().into()))
                || tx
                    .payload
                    .strip_prefix(LOCK_TAG)
                    .and_then(|raw| borsh::from_slice::<Request>(raw).ok())
                    .is_some_and(|r| r.owner == p.owner && r.policy == p.id() && r.nonce == q.request.nonce)
            {
                return Ok(Response::Pending);
            }
        }
        if node.client.get_sink().await.map_err(error)?.sink != tip {
            return Ok(Response::Pending);
        }
    }
    Ok(response)
}

fn trace_payout(plan: &Plan, phase: &str, tx: Option<String>, ns: Option<u64>) {
    use std::io::Write;
    let mut log = std::io::stderr().lock();
    if let (Some(ns), Ok(id)) = (ns, plan.request.id()) {
        let event = serde_json::json!({
            "phase": phase, "request": id.to_string(), "source": plan.request.source.to_string(),
            "genesis": plan.request.genesis.to_string(), "sompi": plan.request.amount.to_string(),
            "tx": tx, "ns": ns,
        });
        let _ = writeln!(log, "TX09_PAYOUT {event}");
    } else {
        let _ = writeln!(log, "TX09_CLOCK_UNAVAILABLE phase={phase}");
    }
}

pub(crate) async fn run(ctx: &Ctx, cmd: Command) -> CliResult {
    let tracing = std::env::var("MISAKA_TX09_GENERATED").as_deref() == Ok("1");
    let first_ns = tracing.then(misaka_palw_remote::host_monotonic_ns).flatten();
    let started = millis()?;
    let params = ctx.paid_devnet.as_deref().ok_or_else(|| error("pinned paid Devnet profile required"))?;
    let p = params
        .market_external_payout_policy(u64::MAX)
        .filter(|p| p.valid() && params.is_paid_devnet())
        .ok_or_else(|| error("isolated V2 GC2 policy missing"))?;
    let args = match cmd {
        Command::Initialize { policy, journal } => {
            if policy != p.id() {
                return Err(error("payout policy mismatch"));
            }
            Journal::initialize(&journal, p).map_err(error)?;
            println!("{}", serde_json::json!({"initialized":true,"policy":policy,"signed":false}));
            return Ok(());
        }
        Command::Run(args) => args,
    };
    if !args.yes {
        return Err(error("explicit --yes required for the isolated lock and payout"));
    }
    let mut endpoints =
        vec![ctx.rpc.as_deref().ok_or_else(|| error("explicit --rpc required"))?.parse::<SocketAddr>().map_err(error)?];
    endpoints.extend(&args.observers);
    if endpoints.len() != 4
        || endpoints.iter().collect::<HashSet<_>>().len() != 4
        || endpoints.iter().any(|a| !a.ip().is_loopback() || a.port() == 0)
    {
        return Err(error("four distinct numeric loopback endpoints required"));
    }
    let plan = args.plan(p)?;
    let load = |name: &str| {
        require_key_file_mode(name)?;
        KeySource { key_file: Some(name.to_owned()), key_stdin: false }.load_key()
    };
    let owner = load(&args.owner_key_file)?;
    let escrow = load(&args.escrow_key_file)?;
    if [&owner, &escrow].map(|k| kaspa_hashes::blake2b_512_address_payload(k.public_key())) != [p.owner, p.escrow] {
        return Err(error("signer differs from policy"));
    }
    let mut journal = Journal::open(&args.journal, p, plan, started).map_err(error)?;
    if tracing && journal.created_here() {
        trace_payout(&plan, "request", None, first_ns);
    }
    let mut nodes = Vec::new();
    let mut ids = Vec::new();
    for endpoint in endpoints {
        let local = Ctx { rpc: Some(endpoint.to_string()), ..ctx.clone() };
        let node = wallet::connect(&local).await?;
        let identity = node.client.get_info().await.map_err(error)?.p2p_id;
        if identity.is_empty() || ids.contains(&identity) {
            return Err(error("four distinct node identities required"));
        }
        ids.push(identity);
        nodes.push(node);
    }
    let mut last = None;
    loop {
        let mut views = std::array::from_fn(|_| Response::Pending);
        let check = |i: usize| read(&nodes[i], &journal, p, &ids[i]);
        let (a, b, c, d) = tokio::join!(check(0), check(1), check(2), check(3));
        for (idx, answer) in [a, b, c, d].into_iter().enumerate() {
            match answer {
                Ok(Response::SafetyStop) => return journal.stop().map_err(error),
                Ok(v) => views[idx] = v,
                Err(e) => {
                    if !ctx.quiet {
                        eprintln!("reader {idx} held: {}", e.msg)
                    }
                }
            }
        }
        let action = journal.advance(params, &views, [&owner, &escrow], millis()?).map_err(error)?;
        let mut report = journal.report().map_err(error)?;
        report["observerIds"] = serde_json::json!(ids);
        report["status"] = serde_json::json!(match action {
            Action::Held => "held",
            Action::Received => "recipientObserved",
            Action::Settled => "payoutProtected",
            Action::Submit(ref tx) => {
                if tracing {
                    let phase = if tx.payload.starts_with(LOCK_TAG) { "lock" } else { "payout" };
                    trace_payout(&plan, phase, Some(tx.id().to_string()), misaka_palw_remote::host_monotonic_ns());
                }
                match nodes[0].client.submit_transaction(RpcTransaction::from(tx), false).await {
                    Ok(id) if id != tx.id() => return journal.stop().map_err(error),
                    Ok(_) => "submitted",
                    Err(_) => "submissionUnknown",
                }
            }
        });
        if last.as_ref() != Some(&report) {
            println!("{report}");
            last = Some(report)
        }
        if matches!(action, Action::Settled) {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

#[cfg(test)]
mod tests {
    use clap::Parser;
    #[test]
    fn cli_requires_explicit_namespace_and_all_three_observers() {
        let policy = kaspa_consensus_core::Hash64::from_u64_word(1).to_string();
        let mut args = vec!["misaka", "palw", "market-payout", "initialize", "--policy", &policy];
        assert!(crate::Cli::try_parse_from(&args).is_err());
        args.extend(["--journal", "vault"]);
        assert!(crate::Cli::try_parse_from(&args).is_ok());
        args[3] = "run";
        args.extend([
            "--observers",
            "127.0.0.1:1",
            "127.0.0.1:2",
            "--source",
            "src:0",
            "--source-block",
            &policy,
            "--lock-fee-input",
            "fee:0",
            "--lock-fee-block",
            &policy,
            "--payout-fee-input",
            "fee:1",
            "--payout-fee-block",
            &policy,
            "--amount-sompi",
            "2",
            "--nonce",
            "1",
            "--owner-key-file",
            "owner",
            "--escrow-key-file",
            "escrow",
            "--yes",
        ]);
        assert!(crate::Cli::try_parse_from(&args).is_err());
        args.insert(11, "127.0.0.1:3");
        assert!(crate::Cli::try_parse_from(&args).is_ok());
    }
}
