//! Four independent local readers of one adopted P2 policy. No
//! signing from an unsigned packet or operator-supplied settlement flag.
mod dispatch;
pub(crate) use dispatch::enrollment_holds;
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
    tx::{TransactionOutpoint, UtxoEntry},
};
use kaspa_rpc_core::{
    GetPalwFenceScheduleRequest, RpcTransaction,
    api::rpc::RpcApi,
    market_payout::{Funding, Query, Response, VIEW},
};
use misaka_palw_sdk::external_fulfillment::payout::{Action, Journal, Plan, configured_policy};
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

#[derive(Args, Debug)]
pub(crate) struct DeliveryReceipt {
    #[arg(long)]
    journal: PathBuf,
    #[arg(long)]
    source: Hash64,
    #[arg(long)]
    policy: Hash64,
    #[arg(long)]
    request: Hash64,
}

impl DeliveryReceipt {
    pub(crate) fn inspect(&self, ctx: &Ctx) -> CliResult {
        let (params, _) = wallet::chain_params(ctx,ctx.network.parse().map_err(error)?)?;
        let doc = misaka_palw_sdk::external_fulfillment::recorded_delivery(
            &self.journal,params.genesis.hash,self.policy,self.source,self.request,
        ).map_err(error)?;
        println!("{doc}");
        Ok(())
    }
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
    /// Permanently hold the inputs of a pre-route journal. Offline, no keys, never authorizes submission.
    ProtectInputs {
        #[arg(long)]
        policy: Hash64,
        #[arg(long)]
        journal: PathBuf,
        #[arg(long)]
        request: Hash64,
    },
    /// Read the local originals and exact shared holds offline. Never sign, repair or submit.
    InspectInputs {
        #[arg(long)]
        policy: Hash64,
        #[arg(long)]
        journal: PathBuf,
        #[arg(long)]
        request: Hash64,
    },
    /// Reconcile an existing request on four readers without keys or submissions.
    /// As in Run, contradictions persist a safety stop in this journal.
    Status {
        #[arg(long)]
        policy: Hash64,
        #[arg(long)]
        journal: PathBuf,
        #[arg(long)]
        request: Hash64,
        /// Save the exact protected payment row without opening signing keys.
        #[arg(long)]
        remember: bool,
        #[arg(long, num_args = 3)]
        observers: Vec<SocketAddr>,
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
    /// Authorize both capped stages of this exact adopted policy and funding plan.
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

// The escrow output is also a live input at dispatch. A separate fee
// outpoint alone does not exclude an intervening panel or stake reservation.
fn unreserved(coins: &[wallet::Funding], point: TransactionOutpoint, expected: Option<&UtxoEntry>) -> bool {
    coins.iter().any(|c| c.outpoint == point && c.selectable() && c.amount == c.entry.amount && Some(&c.entry) == expected)
}

fn decode_observation(key: &str, raw: &str) -> Result<Response, CliError> {
    kaspa_rpc_core::market_payout::decode_observation(key,raw).map_err(error)
}

async fn observe(node: &wallet::NodeView, p: PayoutPolicy, q: Query, selected_daa: u64) -> Result<Response, CliError> {
    let key = q.encode().map_err(error)?;
    let answer = node
        .client
        .get_palw_fence_schedule(GetPalwFenceScheduleRequest { view: VIEW.into(), key: key.clone() })
        .await
        .map_err(error)?;
    if !answer.available
        || !answer.found
        || answer.view_json.len() > 40_000
        || answer.now_daa != selected_daa
        || node.params.market_external_payout_policy(answer.now_daa) != Some(p)
    {
        return Err(error("payout publication unavailable at the selected DAA"));
    }
    decode_observation(&key, &answer.view_json)
}

fn stable_reader(
    same_session: bool, before: Option<u64>, after: Option<u64>,
    start: (Hash64, u64), end: (Hash64, u64),
) -> bool {
    same_session && before.is_some() && before == after && start == end && start.0 != Hash64::default()
}

// Each reader pins its own tip. A protected prefix can agree while EXEC
// advances on different readers. Retry a racing tip once, not indefinitely.
async fn read(node: &mut wallet::NodeView, j: &Journal, p: PayoutPolicy, identity: &str) -> Result<(Hash64, Response), CliError> {
    for attempt in 0..2 {
        let session = node.client.read_session();
        let before = crate::palw_position::publication_epoch(node).await?;
        if before.is_none() {
            return Err(error("P2 observation requires a published import generation"));
        }
        let dag = node.client.get_block_dag_info().await.map_err(error)?;
        node.virtual_daa = dag.virtual_daa_score;
        let tip = dag.sink;
        let answer = read_at(node, j, p, identity, tip).await;
        // Apply the same session, import, and selected-tip checks to faults
        // as to successful reads. A late fault must not stop another history.
        let after = node.client.get_block_dag_info().await.map_err(error)?;
        let generation = crate::palw_position::publication_epoch(node).await?;
        let same_peer=node.client.get_info().await.map_err(error)?.p2p_id==identity;
        if stable_reader(same_peer && node.client.same_read_session(&session), before, generation,
            (tip, dag.virtual_daa_score), (after.sink, after.virtual_daa_score)) {
            return answer.map(|a| (tip, a));
        }
        if attempt == 1 {
            return Ok((tip, Response::Pending));
        }
    }
    unreachable!()
}

fn recipient_matches(coins: &[wallet::Funding], point: TransactionOutpoint, expected: Option<&UtxoEntry>) -> bool {
    let mut matches = coins.iter().filter(|c| c.outpoint == point);
    match (matches.next(), expected) {
        (None, None) => true,
        (Some(c), Some(e)) => matches.next().is_none() && c.amount == e.amount && &c.entry == e,
        _ => false,
    }
}

async fn selected_daa(node: &wallet::NodeView, p: PayoutPolicy, block: Hash64) -> Result<u64, CliError> {
    let selected = node.client.get_block(block, false).await.map_err(error)?;
    let header = kaspa_consensus_core::header::Header::try_from(&selected.header).map_err(error)?;
    if selected.header.hash != block
        || kaspa_consensus_core::hashing::header::hash(&header) != block
        || !selected.verbose_data.is_some_and(|b| b.hash == block && b.is_chain_block)
        || node.params.market_external_payout_policy(header.daa_score) != Some(p)
        || header.daa_score > node.virtual_daa
    {
        return Err(error("invalid or detached market payout header"));
    }
    Ok(header.daa_score)
}

fn payment_order(lock: u64, prefix: u64, paid: u64, tip: u64) -> bool {
    lock < prefix && prefix <= paid && paid <= tip
}

async fn read_at(node: &wallet::NodeView, j: &Journal, p: PayoutPolicy, identity: &str, tip: Hash64) -> Result<Response, CliError> {
    if node.client.get_info().await.map_err(error)?.p2p_id != identity {
        return Err(error("observer identity changed"));
    }
    paid_submission::check_paid_profile(node).await?;
    wallet::node_import_verdict(&node.params, &node.client.get_palw_node_status().await.map_err(error)?)?;
    let daa = selected_daa(node, p, tip).await?;
    let q = j.query(tip);
    let response = observe(node, p, q, daa).await?;
    for prior in [j.settlement_check(tip), j.receipt_check(tip).map_err(error)?].into_iter().flatten() {
        if matches!(response, Response::SafetyStop) { break; }
        let prior_response = observe(node, p, prior, daa).await?;
        if matches!(prior_response, Response::SafetyStop) {
            return Ok(Response::SafetyStop);
        }
        if prior_response != response {
            return Ok(Response::Pending);
        }
    }
    if let Response::Observed(s) = &response {
        let mut points = q.funding.map(|f| f.point).to_vec();
        if let Some(r) = s.row {
            if r.daa > daa || selected_daa(node, p, r.block).await? != r.daa {
                return Ok(Response::SafetyStop);
            }
            if let Some(payment) = r.paid {
                let prefix_daa = selected_daa(node, p, payment.prefix.block).await?;
                if !payment_order(r.daa, prefix_daa, payment.daa, daa)
                    || selected_daa(node, p, payment.block).await? != payment.daa
                    || (s.payment_protected && selected_daa(node, p, s.prefix.block).await? < payment.daa)
                    || [r.block, payment.block].contains(&payment.prefix.block)
                {
                    return Ok(Response::SafetyStop);
                }
            } else if s.lock_protected && s.available && selected_daa(node, p, s.prefix.block).await? <= r.daa {
                return Ok(Response::Pending);
            }
            points.push(TransactionOutpoint::new(r.intent_tx, 0))
        }
        let owners =
            [p.owner, p.escrow].map(|a| Address::new(node.params.prefix(), Version::PubKeyHashMlDsa87, &a.as_bytes())).to_vec();
        let spending = s.available && (s.row.is_none() || (s.lock_protected && s.row.is_some_and(|r| r.paid.is_none())));
        // Include local Panel and stake reservations that are not consensus state.
        if spending {
            for (idx, owner) in owners.iter().enumerate() {
                if idx == 0 && s.row.is_some() {
                    continue;
                }
                let coins = wallet::page_all(node, owner).await?;
                for i in if idx == 0 { 0..2 } else { 2..3 } {
                    if !unreserved(&coins, q.funding[i].point, s.funding[i].as_ref()) {
                        return Ok(Response::Pending);
                    }
                }
                if let Some(row) = s.row
                    && !unreserved(&coins, TransactionOutpoint::new(row.intent_tx, 0), s.escrow.as_ref())
                {
                    return Ok(Response::Pending);
                }
            }
        }
        // Reconcile the exact destination output, including absence after a
        // subsequent spend. A paid row alone is not a live recipient UTXO.
        if let Some(payment) = s.row.and_then(|row| row.paid) {
            let destination = Address::new(node.params.prefix(), Version::PubKeyHashMlDsa87, &p.destination.as_bytes());
            let coins = wallet::page_all(node, &destination).await?;
            if !recipient_matches(&coins, TransactionOutpoint::new(payment.tx, 0), s.recipient.as_ref()) {
                return Ok(Response::Pending);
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
        wallet::node_import_verdict(&node.params, &node.client.get_palw_node_status().await.map_err(error)?)?;
        let fresh = observe(node, p, q, daa).await?;
        if matches!(fresh, Response::SafetyStop) {
            return Ok(fresh);
        }
        if fresh != response || node.client.get_info().await.map_err(error)?.p2p_id != identity {
            return Ok(Response::Pending);
        }
        // advance() signs and persists a one-shot dispatch marker. Refresh each
        // observer's local locks before that boundary, including the escrow fee.
        if spending {
            let active = if s.row.is_none() { &points[..] } else { &points[2..] };
            // The shared input grants are verified by dispatch::Guard before
            // signing. Ordinary check() would also reject this operation's own grant.
            wallet::ordinary_locks::check_node(node, None, active.iter().copied()).await?;
            wallet::ordinary_locks::check_local(node, active)?;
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
    if !ctx.paid_network_selected() {
        return Err(error("payout requires a supported paid network and its original genesis"));
    }
    let (params, _) = wallet::chain_params(ctx, ctx.network.parse().map_err(error)?)?;
    let p = configured_policy(&params).ok_or_else(|| error("no adopted P2 payout policy on this network"))?;
    let observers = match &cmd {
        Command::InspectInputs { policy, journal, request } => {
            if *policy != p.id() {
                return Err(error("payout policy mismatch"));
            }
            println!("{}", dispatch::inspect_inputs(journal, p.genesis, *policy, *request)?);
            return Ok(());
        }
        Command::ProtectInputs { policy, journal, request } => {
            if *policy != p.id() {
                return Err(error("payout policy mismatch"));
            }
            let book = Journal::existing(journal, p, *request).map_err(error)?;
            println!("{}", dispatch::protect_legacy(journal, &book, p.genesis)?);
            return Ok(());
        }
        Command::Initialize { policy, journal } => {
            if *policy != p.id() {
                return Err(error("payout policy mismatch"));
            }
            Journal::initialize(journal, p).map_err(error)?;
            println!("{}", serde_json::json!({"initialized":true,"policy":policy,"signed":false}));
            return Ok(());
        }
        Command::Run(args) if args.yes => &args.observers,
        Command::Run(_) => return Err(error("explicit --yes required for the lock and payout")),
        Command::Status { policy, observers, .. } if *policy == p.id() => observers,
        Command::Status { .. } => return Err(error("payout policy mismatch")),
    };
    let mut endpoints =
        vec![ctx.rpc.as_deref().ok_or_else(|| error("explicit --rpc required"))?.parse::<SocketAddr>().map_err(error)?];
    endpoints.extend(observers);
    if endpoints.len() != 4
        || endpoints.iter().collect::<HashSet<_>>().len() != 4
        || endpoints.iter().any(|a| !a.ip().is_loopback() || a.port() == 0)
    {
        return Err(error("four distinct numeric loopback endpoints required"));
    }
    let remember = matches!(&cmd, Command::Status { remember:true, .. });
    let directory = match &cmd {
        Command::Run(a) => a.journal.clone(),
        Command::Status {journal,..} => journal.clone(),
        Command::Initialize {..} | Command::ProtectInputs {..} | Command::InspectInputs {..} => unreachable!(),
    };
    let (mut journal, signing) = match cmd {
        Command::Run(args) => {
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
            let journal = Journal::open(&args.journal, p, plan, started).map_err(error)?;
            if tracing && journal.created_here() {
                trace_payout(&plan, "request", None, first_ns);
            }
            (journal, Some((plan, owner, escrow)))
        }
        Command::Status { request, journal, .. } => (Journal::existing(&journal, p, request).map_err(error)?, None),
        Command::Initialize { .. } | Command::ProtectInputs { .. } | Command::InspectInputs { .. } => unreachable!(),
    };
    let mut nodes = Vec::new();
    let mut ids = Vec::new();
    for endpoint in &endpoints {
        let local = Ctx { rpc: Some(endpoint.to_string()), ..ctx.clone() };
        let node = wallet::connect(&local).await?;
        if node.params.consensus_params_id() != params.consensus_params_id()
            || node.params.consensus_schedule_id() != params.consensus_schedule_id()
            || configured_policy(&node.params) != Some(p)
        {
            return Err(error("observer configuration differs from the payout journal"));
        }
        let identity = node.client.get_info().await.map_err(error)?.p2p_id;
        if identity.is_empty() || ids.contains(&identity) {
            return Err(error("four distinct node identities required"));
        }
        ids.push(identity);
        nodes.push(node);
    }
    let query=journal.query(p.genesis);
    let original=Plan {request:query.request,funding:query.funding};
    let guard=dispatch::Guard::new(&directory,original,&endpoints,&ids)?;
    let mut last = None;
    loop {
        let sessions: Vec<_> = nodes.iter().map(|n| n.client.read_session()).collect();
        let mut views = std::array::from_fn(|_| Response::Pending);
        let mut tips = [None; 4];
        let [a, b, c, d] = nodes.as_mut_slice() else { return Err(error("missing observer")) };
        let (a, b, c, d) = tokio::join!(
            read(a, &journal, p, &ids[0]),
            read(b, &journal, p, &ids[1]),
            read(c, &journal, p, &ids[2]),
            read(d, &journal, p, &ids[3])
        );
        for (idx, answer) in [a, b, c, d].into_iter().enumerate() {
            if !nodes[idx].client.same_read_session(&sessions[idx]) {
                continue;
            }
            match answer {
                Ok((_, Response::SafetyStop)) => return journal.stop().map_err(error),
                Ok((tip, v)) => {
                    if matches!(v, Response::Observed(_)) {
                        tips[idx] = Some(tip);
                    }
                    views[idx] = v;
                }
                Err(e) => {
                    if !ctx.quiet {
                        eprintln!("reader {idx} held: {}", e.msg)
                    }
                }
            }
        }
        let Some((plan, owner, escrow)) = signing.as_ref() else {
            let transport = dispatch::report(&directory,&journal,&original,&endpoints,&ids)?;
            let mut report = if remember {
                journal.remember_payment(&views,millis()?).map_err(error)?
            } else {journal.inspection(&views).map_err(error)?};
            report["transport"] = transport;
            report["protectedPaymentCheckpoint"]=serde_json::json!(journal.payment_checkpoint(&params,&views).map_err(error)?);
            report["observerIds"] = serde_json::json!(ids);
            report["observerTips"] = serde_json::json!(tips);
            report["journal"] = journal.report().map_err(error)?;
            println!("{report}");
            return Ok(());
        };
        let review=journal.inspection(&views).map_err(error)?;
        let agreed=if let Response::Observed(s)=&views[0] {
            if views.iter().all(|v|v==&views[0]) {Some(s)} else {None}
        } else {None};
        if let Some(s)=agreed && s.available && s.row.is_none_or(|row|s.lock_protected && row.paid.is_none()) {
            // Do not attempt either signature if a surviving dispatch or
            // acknowledgment contradicts the current book after restoration.
            dispatch::report(&directory, &journal, &original, &endpoints, &ids)?;
            guard.before(&journal,s.row.map(|row|row.intent_tx))?;
        }
        if nodes.iter().zip(&sessions).any(|(n, session)| !n.client.same_read_session(session)) {
            return Err(error("observer changed before payout; retain the original request"));
        }
        let action = journal.advance_with_escrow(&params, &views, [owner, escrow], millis()?, |id, original| {
            guard.prepare_escrow(id, original).map_err(|e| std::io::Error::other(e.msg))
        }).map_err(error)?;
        let mut report = journal.report().map_err(error)?;
        report["observerIds"] = serde_json::json!(ids);
        if !matches!(action, Action::Held) {
            report["observerTips"] = serde_json::json!(tips);
            if let Response::Observed(s) = &views[0] {
                report["recipientLiveAtObservation"] = serde_json::json!(s.recipient.is_some());
                report["payoutAcceptingBlock"] = serde_json::json!(s.row.and_then(|r| r.paid).map(|v| v.block));
            }
        }
        report["protectedPaymentReceipt"]=review["protectedPaymentReceipt"].clone();
        report["protectedPaymentCheckpoint"]=if matches!(action,Action::Settled) {
            serde_json::json!(journal.payment_checkpoint(&params,&views).map_err(error)?)
        } else {serde_json::Value::Null};
        report["externalProviderReceipt"]=serde_json::Value::Null;
        report["status"] = serde_json::json!(match action {
            Action::Held => "held",
            Action::Received => "recipientObserved",
            Action::Settled => "payoutProtected",
            Action::Submit(ref tx) => {
                let cut=agreed.ok_or_else(||error("payout dispatch lacks a matching protected cut"))?;
                let shot=guard.reserve(&journal,tx,tips.map(|tip|tip.unwrap_or_default()),cut.prefix)?;
                if nodes.iter().zip(&sessions).any(|(n, session)| !n.client.same_read_session(session)) {
                    return Err(error("payout observer disconnected after dispatch reservation; reconcile the same request"));
                }
                if tracing {
                    let phase = if tx.payload.starts_with(LOCK_TAG) { "lock" } else { "payout" };
                    trace_payout(plan, phase, Some(tx.id().to_string()), misaka_palw_remote::host_monotonic_ns());
                }
                match nodes[0].client.submit_transaction(RpcTransaction::from(tx), false).await {
                    _ if !nodes[0].client.same_read_session(&sessions[0]) => "submissionUnknown",
                    Ok(id) if id != tx.id() => return journal.stop().map_err(error),
                    Ok(_) => {guard.acknowledge(shot)?; "submitted"},
                    Err(_) => "submissionUnknown",
                }
            }
        });
        report["transport"]=dispatch::report(&directory,&journal,&original,&endpoints,&ids)?;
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
    fn same_tip_payout_requires_the_original_session_and_import_generation() {
        let tip = (super::Hash64::from_u64_word(3), 40);
        assert!(super::stable_reader(true, Some(6), Some(6), tip, tip));
        assert!(!super::stable_reader(false, Some(6), Some(6), tip, tip));
        assert!(!super::stable_reader(true, Some(6), Some(7), tip, tip));
        assert!(!super::stable_reader(true, Some(6), None, tip, tip));
        assert!(!super::stable_reader(true, None, None, tip, tip));
        assert!(!super::stable_reader(true, Some(6), Some(6), tip, (tip.0, 41)));
    }

    #[test]
    fn payout_protection_uses_distinct_lock_and_opening_heights() {
        assert!(!super::payment_order(30, 30, 31, 31));
        assert!(super::payment_order(30, 31, 31, 31));
        assert!(super::payment_order(30, 31, 32, 35));
        assert!(!super::payment_order(30, 32, 31, 35));
        assert!(!super::payment_order(30, 31, 32, 31));
    }

    #[test]
    fn protect_payout_is_offline_and_never_takes_keys_or_dispatch_permission() {
        let policy = super::Hash64::from_u64_word(1).to_string();
        let request = super::Hash64::from_u64_word(2).to_string();
        let mut args = vec!["misaka","palw","market-payout","protect-inputs","--journal","vault",
            "--policy",&policy,"--request",&request];
        assert!(crate::Cli::try_parse_from(&args).is_ok());
        args.push("--yes");
        assert!(crate::Cli::try_parse_from(&args).is_err());
        args.pop();
        args.extend(["--owner-key-file", "secret"]);
        assert!(crate::Cli::try_parse_from(&args).is_err());
        args[3] = "inspect-inputs";
        assert!(crate::Cli::try_parse_from(&args).is_err());
        args.truncate(10);
        assert!(crate::Cli::try_parse_from(&args).is_ok());
        args.push("--remember");
        assert!(crate::Cli::try_parse_from(&args).is_err());
    }

    #[test]
    fn status_only_reconciles_an_existing_request_and_takes_no_signer_flags() {
        let policy = super::Hash64::from_u64_word(1).to_string();
        let request = super::Hash64::from_u64_word(2).to_string();
        let mut args = vec![
            "misaka",
            "palw",
            "market-payout",
            "status",
            "--journal",
            "vault",
            "--policy",
            &policy,
            "--observers",
            "127.0.0.1:1",
            "127.0.0.1:2",
            "127.0.0.1:3",
        ];
        assert!(crate::Cli::try_parse_from(&args).is_err());
        args.extend(["--request", &request]);
        assert!(crate::Cli::try_parse_from(&args).is_ok());
        args.push("--remember");
        assert!(crate::Cli::try_parse_from(&args).is_ok());
        args.push("--yes");
        assert!(crate::Cli::try_parse_from(&args).is_err());
    }

    #[test]
    fn payout_query_echo_and_response_are_unambiguous() {
        use super::{Response, VIEW, decode_observation};
        let raw = serde_json::json!({"kind":VIEW,"key":"abc","observation":Response::Pending.encode().unwrap()}).to_string();
        assert_eq!(decode_observation("abc", &raw).unwrap(), Response::Pending);
        assert!(decode_observation("moved", &raw).is_err());
        let duplicate = raw.replacen('{', "{\"key\":\"abc\",", 1);
        assert!(decode_observation("abc", &duplicate).is_err());
        let other = raw.replacen(VIEW, "resident-service-income-v2", 1);
        assert!(decode_observation("abc", &other).is_err());
    }

    #[test]
    fn recipient_must_match_the_exact_wallet_output_but_need_not_be_spendable() {
        use super::{Hash64, TransactionOutpoint, UtxoEntry, recipient_matches, wallet};
        use kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk;
        let point = TransactionOutpoint::new(Hash64::from_u64_word(1), 0);
        let entry = UtxoEntry::new(99, p2pkh_mldsa87_spk(&[8; 64]), 12, false);
        let mut coins =
            [wallet::Funding { outpoint: point, entry: entry.clone(), amount: 99, mature: false, bonded: false, reserved: true }];
        assert!(recipient_matches(&coins, point, Some(&entry)));
        assert!(recipient_matches(&[], point, None));
        assert!(!recipient_matches(&[], point, Some(&entry)));
        assert!(!recipient_matches(&coins, point, None));
        coins[0].entry.script_public_key = p2pkh_mldsa87_spk(&[9; 64]);
        assert!(!recipient_matches(&coins, point, Some(&entry)));
        coins[0].entry = entry.clone();
        coins[0].outpoint.index = 1;
        assert!(!recipient_matches(&coins, point, Some(&entry)));
    }

    #[test]
    fn protected_escrow_must_still_be_unreserved_at_submission() {
        use super::{Hash64, TransactionOutpoint, UtxoEntry, unreserved, wallet};
        use kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk;
        let point = TransactionOutpoint::new(Hash64::from_u64_word(1), 0);
        let entry = UtxoEntry::new(20, p2pkh_mldsa87_spk(&[7; 64]), 5, false);
        let mut coins =
            [wallet::Funding { outpoint: point, entry: entry.clone(), mature: true, amount: 20, bonded: false, reserved: false }];
        assert!(unreserved(&coins, point, Some(&entry)));
        assert!(!unreserved(&coins, point, None));
        coins[0].reserved = true;
        assert!(!unreserved(&coins, point, Some(&entry)));
        coins[0].reserved = false;
        coins[0].bonded = true;
        assert!(!unreserved(&coins, point, Some(&entry)));
        coins[0].bonded = false;
        coins[0].mature = false;
        assert!(!unreserved(&coins, point, Some(&entry)));
        coins[0].mature = true;
        coins[0].entry.block_daa_score += 1;
        assert!(!unreserved(&coins, point, Some(&entry)));
    }

    #[test]
    fn payout_cannot_use_a_network_name_or_a_missing_profile_as_authorization() {
        use kaspa_consensus_core::config::params::{DEVNET_PARAMS, MAINNET_PARAMS, TESTNET_PARAMS};
        for p in [MAINNET_PARAMS, TESTNET_PARAMS, DEVNET_PARAMS] {
            assert!(super::configured_policy(&p).is_none());
        }
    }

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
