//! Four independent local readers of one adopted P2 policy. No
//! signing from an unsigned packet or operator-supplied settlement flag.
mod dispatch;
mod submission;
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
    #[arg(long, required_unless_present = "recover_request", conflicts_with = "recover_request")]
    request: Option<Hash64>,
    /// Recover the original ID from this local source reservation. Never contact a provider.
    #[arg(long)]
    recover_request: bool,
    /// Review a private, complete local export against this lookup. Requires the original --request.
    #[arg(long, requires = "request", conflicts_with = "recover_request", value_name = "FILE")]
    compare_record: Option<PathBuf>,
    /// Recheck an isolated P2 receiver (private absolute directory, no external provider).
    #[arg(long, requires_all = ["request", "source_output_index"], conflicts_with_all = ["recover_request", "compare_record"])]
    isolated_receiver: Option<PathBuf>,
    /// Independently known output index of the original source transaction.
    #[arg(long, requires = "isolated_receiver")]
    source_output_index: Option<u32>,
}

fn saved_delivery_record(path: &std::path::Path) -> Result<String, CliError> {
    use kaspa_rpc_core::delivery_record::MAX_BYTES;
    use std::{fs, io::Read, os::unix::fs::{MetadataExt, OpenOptionsExt}};
    let file = fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path).map_err(error)?;
    let before = file.metadata().map_err(error)?;
    if !before.is_file() || before.uid() != unsafe { libc::geteuid() } || before.mode() & 0o077 != 0 || before.len() > MAX_BYTES as u64 {
        return Err(error("expected a private, bounded local delivery-receipt export"));
    }
    let mut raw = String::new();
    file.take(MAX_BYTES as u64 + 1).read_to_string(&mut raw).map_err(error)?;
    let after = fs::symlink_metadata(path).map_err(error)?;
    let identity = |m: &fs::Metadata| (m.dev(), m.ino(), m.len(), m.ctime(), m.ctime_nsec(), m.mode(), m.uid());
    if raw.len() as u64 != before.len() || identity(&before) != identity(&after) {
        return Err(error("delivery-receipt export changed while reading"));
    }
    Ok(raw)
}

impl DeliveryReceipt {
    pub(crate) async fn inspect(&self, ctx: &Ctx) -> CliResult {
        let (params, _) = wallet::chain_params(ctx,ctx.network.parse().map_err(error)?)?;
        use misaka_palw_sdk::external_fulfillment::{compare_recorded_delivery, recorded_delivery, recorded_delivery_by_source};
        let genesis = params.genesis.hash;
        if let Some(receiver) = &self.isolated_receiver {
            if !params.is_paid_devnet() || !ctx.rpc.as_deref().is_some_and(crate::node::paid_devnet_rpc_is_loopback)
                || self.recover_request || self.compare_record.is_some() {
                return Err(error("isolated receiver requires the local paid Devnet profile and exact original request"));
            }
            let request = self.request.ok_or_else(||error("missing delivery request ID"))?;
            let index = self.source_output_index.ok_or_else(||error("missing source output index"))?;
            let scope = kaspa_rpc_core::delivery_record::DeliveryScope { genesis, policy:self.policy, source:self.source, request };
            // Use the normal local read budget for the whole operation, including
            // connection setup. A timeout reopens only the saved journal. Never
            // report an old receiver match or retry a transfer on a lost reply.
            use misaka_palw_sdk::external_fulfillment::review_isolated_receiver;
            let review = async {
                let node = wallet::connect(ctx).await.ok();
                review_isolated_receiver(
                    node.as_ref().map(|n| &n.client), &params, &self.journal, receiver, scope, index,
                ).await
            };
            let report = match tokio::time::timeout(Duration::from_secs(ctx.timeout_secs.clamp(2, 30)), review).await {
                Ok(current) => current,
                Err(_) => review_isolated_receiver(None, &params, &self.journal, receiver, scope, index).await,
            }.map_err(error)?;
            println!("{report}");
            return Ok(());
        }
        let doc = match (self.request, self.recover_request, self.compare_record.as_deref()) {
            (Some(request), false, Some(path)) => {
                let saved = saved_delivery_record(path)?;
                compare_recorded_delivery(&self.journal, genesis, self.policy, self.source, request, &saved)
            }
            (Some(request), false, None) => recorded_delivery(&self.journal, genesis, self.policy, self.source, request),
            (None, true, None) => recorded_delivery_by_source(&self.journal, genesis, self.policy, self.source),
            _ => return Err(error("supply either an original request ID or --recover-request alone")),
        }.map_err(error)?;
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
    /// Protect pre-route inputs or the escrow of an interrupted lock intent. Offline, no keys, never authorizes submission.
    ProtectInputs {
        #[arg(long)]
        policy: Hash64,
        #[arg(long)]
        journal: PathBuf,
        #[arg(long, required_unless_present = "all", conflicts_with = "all")]
        request: Option<Hash64>,
        /// Include every request in this exact policy journal, in creation order.
        #[arg(long)]
        all: bool,
    },
    /// Read the local originals and exact shared holds offline. Never sign, repair or submit.
    InspectInputs {
        #[arg(long)]
        policy: Hash64,
        #[arg(long)]
        journal: PathBuf,
        #[arg(long, required_unless_present = "all", conflicts_with = "all")]
        request: Option<Hash64>,
        /// Include every request in this exact policy journal, in creation order.
        #[arg(long)]
        all: bool,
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
        /// Read the original writer binding without provisioning a replacement.
        #[arg(long, requires = "palw_gc2_bootstrap_inputs_sha256")]
        palw_gc2_bootstrap_inputs: Option<PathBuf>,
        #[arg(long, requires = "palw_gc2_bootstrap_inputs")]
        palw_gc2_bootstrap_inputs_sha256: Option<String>,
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
    /// Independently pinned local issuer inventory on networks requiring custody.
    #[arg(long, requires = "palw_gc2_bootstrap_inputs_sha256")]
    palw_gc2_bootstrap_inputs: Option<PathBuf>,
    #[arg(long, requires = "palw_gc2_bootstrap_inputs")]
    palw_gc2_bootstrap_inputs_sha256: Option<String>,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ReaderPoint {
    tip: Hash64,
    daa: u64,
    virtual_daa: u64,
    epoch: u64,
    generation: u64,
    // Per-observer witness only. Equal tip and virtual clocks do not
    // guarantee that the approved checkpoint or protected heads survived.
    protection: Option<kaspa_rpc_core::gc2_protection::Sample>,
}

impl ReaderPoint {
    async fn sample(node: &wallet::NodeView, identity: &str) -> Result<Self, CliError> {
        use kaspa_rpc_core::market_position::PositionPublication;
        let dag = node.client.get_block_dag_info().await.map_err(error)?;
        let tip = dag.sink;
        let view = PositionPublication::read(&node.client, node.params.net, node.params.genesis.hash, tip).await.map_err(error)?;
        let (Some(daa), Some(epoch), Some(generation)) = (view.selected_daa(),view.import_epoch(),view.virtual_generation()) else {
            return Err(error("P2 observation requires the import and virtual publication generations"));
        };
        if !view.matches_params(&node.params) || dag.network != node.params.net
            || node.client.get_info().await.map_err(error)?.p2p_id != identity
        {
            return Err(error("payout observer identity or profile changed"));
        }
        view.check_again(&view, daa, dag.virtual_daa_score).map_err(error)?;
        Ok(Self { tip, daa, virtual_daa:dag.virtual_daa_score, epoch, generation, protection:view.protection() })
    }

    fn display(self) -> serde_json::Value {
        serde_json::json!({"tip":self.tip,"importEpoch":self.epoch.to_string(),
            "virtualGeneration":self.generation.to_string(),"virtualDaa":self.virtual_daa.to_string()})
    }

    fn matches(self, same_session: bool, after: Self) -> bool {
        same_session && self == after && self.tip != Hash64::default()
    }
}

// Each reader pins its own publication. Readers can agree on a protected
// prefix with different tips, epochs or generation numbers.
async fn read(node: &mut wallet::NodeView, j: &Journal, p: PayoutPolicy, identity: &str) -> Result<(ReaderPoint, Response), CliError> {
    for _ in 0..2 {
        let session = node.client.read_session();
        let before = ReaderPoint::sample(node, identity).await?;
        node.virtual_daa = before.virtual_daa;
        let answer = read_at(node, j, p, identity, before).await;
        let after = ReaderPoint::sample(node, identity).await?;
        if before.matches(node.client.same_read_session(&session), after) {
            return answer.map(|a| (before, a));
        }
    }
    Err(error("payout observer publication changed during read"))
}

// A slow fourth reader can outlive the first reader's publication. Recheck
// all contributing peers together before using either a fault or a success.
async fn refresh(
    nodes: &[wallet::NodeView], ids: &[String], sessions: &[kaspa_wrpc_client::client::ReadSession],
    points: &[Option<ReaderPoint>; 4],
) -> [bool; 4] {
    let check = |i: usize| async move {
        let Some(before) = points[i] else { return false };
        ReaderPoint::sample(&nodes[i], &ids[i]).await.is_ok_and(|after| {
            before.matches(nodes[i].client.same_read_session(&sessions[i]), after)
        })
    };
    let (a,b,c,d) = tokio::join!(check(0),check(1),check(2),check(3));
    let mut stable = [a,b,c,d];
    for (i, item) in stable.iter_mut().enumerate() {
        *item &= nodes[i].client.same_read_session(&sessions[i]);
    }
    stable
}

// Local reservations can change without moving the tip or generation.
// Recheck them after journal work and bracket the reply with the same peers.
async fn check_inputs(
    nodes: &[wallet::NodeView], ids: &[String], sessions: &[kaspa_wrpc_client::client::ReadSession],
    points: &[Option<ReaderPoint>; 4], inputs: &[TransactionOutpoint],
) -> CliResult {
    let check = |i: usize| async move {
        let point = points[i].ok_or_else(|| error("missing payout reader"))?;
        wallet::ordinary_locks::check_node(&nodes[i], Some((point.tip, point.virtual_daa)), inputs.iter().copied()).await?;
        wallet::ordinary_locks::check_local(&nodes[i], inputs)
    };
    tokio::try_join!(check(0), check(1), check(2), check(3))?;
    if !refresh(nodes, ids, sessions, points).await.into_iter().all(|fresh| fresh) {
        return Err(error("payout publication changed; reconcile the same request"));
    }
    Ok(())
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

async fn read_at(node: &wallet::NodeView, j: &Journal, p: PayoutPolicy, identity: &str, point: ReaderPoint) -> Result<Response, CliError> {
    let tip = point.tip;
    paid_submission::check_paid_profile(node).await?;
    wallet::node_import_verdict(&node.params, &node.client.get_palw_node_status().await.map_err(error)?)?;
    let daa = selected_daa(node, p, tip).await?;
    if daa != point.daa {
        return Err(error("payout publication does not match selected header clock"));
    }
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
            wallet::ordinary_locks::check_node(node, Some((tip,point.virtual_daa)), active.iter().copied()).await?;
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
    // An archived policy can only identify inputs to inspect or protect.
    // Never use the policy embedded in the book to open the active path.
    if let Command::InspectInputs { policy, journal, request, all }
        | Command::ProtectInputs { policy, journal, request, all } = &cmd
    {
        if *all != request.is_none() {
            return Err(error("choose exactly one of --all and --request"));
        }
        let scan = dispatch::original_book(journal, params.genesis.hash, *policy)?;
        let report = if matches!(&cmd, Command::InspectInputs { .. }) {
            dispatch::inspect_inputs(journal, &scan, *request)?
        } else {
            dispatch::protect_legacy(journal, &scan, *request)?
        };
        println!("{report}");
        return Ok(());
    }
    let p = configured_policy(&params).ok_or_else(|| error("no adopted P2 payout policy on this network"))?;
    let observers = match &cmd {
        Command::InspectInputs { .. } | Command::ProtectInputs { .. } => unreachable!(),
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
            if misaka_cli::writer::explicit_binding() {
                return Err(error("payout uses its dedicated --palw-gc2-bootstrap-inputs binding; ordinary writer options do not apply"));
            }
            let plan = args.plan(p)?;
            kaspa_consensus_core::pq_accounts::trust_anchor::companion::attach(
                Some(&params), &args.journal, args.palw_gc2_bootstrap_inputs.as_deref(),
                args.palw_gc2_bootstrap_inputs_sha256.as_deref(),
            ).map_err(error)?;
            let load = |name: &str| {
                require_key_file_mode(name)?;
                KeySource { key_file: Some(name.to_owned()), key_stdin: false }.load_key()
            };
            let owner = load(&args.owner_key_file)?;
            let escrow = load(&args.escrow_key_file)?;
            if [&owner, &escrow].map(|k| kaspa_hashes::blake2b_512_address_payload(k.public_key())) != [p.owner, p.escrow] {
                return Err(error("signer differs from policy"));
            }
            let journal = Journal::open_guarded(&args.journal, p, plan, started, |ids| {
                dispatch::check_request_ids(&args.journal, ids)
            }).map_err(error)?;
            if tracing && journal.created_here() {
                trace_payout(&plan, "request", None, first_ns);
            }
            (journal, Some((plan, owner, escrow)))
        }
        Command::Status { request, journal, palw_gc2_bootstrap_inputs, palw_gc2_bootstrap_inputs_sha256, .. } => {
            kaspa_consensus_core::pq_accounts::trust_anchor::companion::attach_existing(
                &params, &journal, palw_gc2_bootstrap_inputs.as_deref(), palw_gc2_bootstrap_inputs_sha256.as_deref()
            ).map_err(error)?;
            (Journal::existing(&journal, p, request).map_err(error)?, None)
        },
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
        let mut points = [None; 4];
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
                Ok((point, v)) => {
                    if !matches!(v, Response::Pending) {
                        points[idx] = Some(point);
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
        let stable = refresh(&nodes, &ids, &sessions, &points).await;
        for i in 0..4 {
            if !stable[i] {
                views[i] = Response::Pending;
                points[i] = None;
            }
            if matches!(views[i], Response::SafetyStop) {
                return journal.stop().map_err(error);
            }
        }
        let protected_readers = if points.iter().all(Option::is_some) {
            Some(submission::protected(points.map(|point| point.and_then(|p| p.protection).map(|s| s.anchor())))?)
        } else { None };
        let tips = points.map(|point| point.map(|p|p.tip));
        let publications = points.map(|point|point.map(ReaderPoint::display));
        let Some((plan, owner, escrow)) = signing.as_ref() else {
            let transport = dispatch::report(&directory,&journal,&original,&endpoints,&ids)?;
            let _lease = kaspa_consensus_core::pq_accounts::trust_anchor::companion::permit().map_err(error)?;
            let mut report = if remember {
                journal.remember_payment(&views,millis()?).map_err(error)?
            } else {journal.inspection(&views).map_err(error)?};
            report["transport"] = transport;
            report["protectedPaymentCheckpoint"]=serde_json::json!(journal.payment_checkpoint(&params,&views).map_err(error)?);
            report["observerIds"] = serde_json::json!(ids);
            report["observerTips"] = serde_json::json!(tips);
            report["observerPublications"] = serde_json::json!(publications);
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
            let mut inputs = original.funding.map(|f| f.point).to_vec();
            if let Some(row) = s.row {
                inputs = vec![TransactionOutpoint::new(row.intent_tx, 0), original.funding[2].point];
            }
            check_inputs(&nodes, &ids, &sessions, &points, &inputs).await?;
        }
        if nodes.iter().zip(&sessions).any(|(n, session)| !n.client.same_read_session(session)) {
            return Err(error("observer changed before payout; retain the original request"));
        }
        let action = journal.advance_guarded(
            &params, &views, [owner, escrow], millis()?,
            |payout, id| guard.begin_signature(payout, id).map_err(|e| std::io::Error::other(e.msg)),
            |id, original| guard.prepare_escrow(id, original).map_err(|e| std::io::Error::other(e.msg)),
        ).map_err(error)?;
        let mut report = journal.report().map_err(error)?;
        report["observerIds"] = serde_json::json!(ids);
        report["observerTips"] = serde_json::json!(tips);
        report["observerPublications"] = serde_json::json!(publications);
        if !matches!(action, Action::Held) {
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
                let inputs = tx.inputs.iter().map(|i| i.previous_outpoint).collect::<Vec<_>>();
                if let Err(reason) = check_inputs(&nodes, &ids, &sessions, &points, &inputs).await {
                    guard.withhold(shot)?;
                    return Err(error(format!("payout withheld before submission; keep the original journal: {}", reason.msg)));
                }
                if tracing {
                    let phase = if tx.payload.starts_with(LOCK_TAG) { "lock" } else { "payout" };
                    trace_payout(plan, phase, Some(tx.id().to_string()), misaka_palw_remote::host_monotonic_ns());
                }
                // A fresh publication at the same selected tip can follow
                // recovery. Keep physical witnesses local to each observer.
                let wire = RpcTransaction::from(tx);
                let permit = || {
                    let lease = kaspa_consensus_core::pq_accounts::trust_anchor::companion::permit().map_err(error)?;
                    if nodes.iter().zip(&sessions).any(|(n, s)| !n.client.same_read_session(s)) {
                        return Err(error("observer reconnected during payout"));
                    }
                    Ok(lease)
                };
                let Some(protected) = protected_readers else {
                    guard.withhold(shot)?;
                    return Err(error("missing payout observer publication"));
                };
                let submit = async {
                    let send = submission::once(protected, || {
                        guard.verify_dispatch(&journal, shot)?;
                        wallet::ordinary_locks::check_local(&nodes[0], &inputs)?;
                        permit()
                    }, async { nodes[0].client.submit_transaction(wire, false).await });
                    if protected {
                        tokio::time::timeout(Duration::from_secs(30), send).await.unwrap_or(Ok(None))
                    } else {
                        send.await
                    }
                };
                let reply = match submit.await {
                    Ok(reply) => reply,
                    Err(reason) => {
                        guard.withhold(shot)?;
                        return Err(reason);
                    }
                };
                match reply {
                    _ if !nodes[0].client.same_read_session(&sessions[0]) => "submissionUnknown",
                    Some(Ok(id)) if id != tx.id() => return journal.stop().map_err(error),
                    Some(Ok(_)) if !refresh(&nodes, &ids, &sessions, &points).await.into_iter().all(|fresh| fresh) => "submissionUnknown",
                    Some(Ok(_)) => {
                        guard.verify_dispatch(&journal, shot)?;
                        if submission::acknowledge(protected, permit, || guard.acknowledge(shot))? {
                            "submitted"
                        } else {
                            "submissionUnknown"
                        }
                    },
                    Some(Err(_)) | None => "submissionUnknown",
                }
            }
        });
        report["transport"]=dispatch::report(&directory,&journal,&original,&endpoints,&ids)?;
        if last.as_ref() != Some(&report) {
            let _lease = kaspa_consensus_core::pq_accounts::trust_anchor::companion::permit().map_err(error)?;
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
    fn delivery_receipt_recovers_one_original_without_granting_delivery() {
        let id = super::Hash64::from_u64_word(3).to_string();
        let base = ["misaka","palw","delivery-receipt","--journal","vault","--policy",&id,"--source",&id];
        let parse = |extra: &[&str]| crate::Cli::try_parse_from(base.into_iter().chain(extra.iter().copied()));
        assert!(parse(&[]).is_err());
        assert!(parse(&["--request",&id]).is_ok());
        assert!(parse(&["--recover-request"]).is_ok());
        assert!(parse(&["--request", &id, "--compare-record", "saved.json"]).is_ok());
        assert!(parse(&["--compare-record", "saved.json"]).is_err());
        assert!(parse(&["--recover-request", "--compare-record", "saved.json"]).is_err());
        assert!(parse(&["--recover-request","--request",&id]).is_err());
        let read = ["--isolated-receiver","receiver","--source-output-index","7"];
        assert!(parse(&["--request",&id,"--isolated-receiver","receiver","--source-output-index","7"]).is_ok());
        assert!(parse(&read).is_err());
        assert!(parse(&["--recover-request","--isolated-receiver","receiver","--source-output-index","7"]).is_err());
        assert!(parse(&["--request",&id,"--isolated-receiver","receiver"]).is_err());
        assert!(parse(&["--request",&id,"--compare-record","record","--isolated-receiver","receiver","--source-output-index","7"]).is_err());
        for option in ["--submit","--yes","--remember"] {
            assert!(parse(&["--recover-request",option]).is_err());
        }
    }

    #[test]
    fn delivery_review_reads_only_bounded_private_regular_exports() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("saved.json");
        let link = temp.path().join("alias");
        std::fs::write(&file, "{}").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(super::saved_delivery_record(&file).unwrap(), "{}");
        symlink(&file, &link).unwrap();
        assert!(super::saved_delivery_record(&link).is_err());
        assert!(super::saved_delivery_record(temp.path()).is_err());
        std::fs::write(&file, vec![b'a'; kaspa_rpc_core::delivery_record::MAX_BYTES + 1]).unwrap();
        assert!(super::saved_delivery_record(&file).is_err());
        std::fs::write(&file, "{}").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(super::saved_delivery_record(&file).is_err());
    }

    #[test]
    fn same_tip_payout_requires_the_original_session_and_import_generation() {
        let before = super::ReaderPoint {tip:super::Hash64::from_u64_word(3),daa:38,virtual_daa:40,epoch:6,generation:9_007_199_254_740_993,protection:None};
        assert!(before.matches(true,before));
        assert_eq!(before.display()["virtualGeneration"], "9007199254740993");
        assert!(!before.matches(false,before));
        assert!(!before.matches(true,super::ReaderPoint { epoch:7,..before }));
        assert!(!before.matches(true,super::ReaderPoint { generation:before.generation-1,..before }));
        assert!(!before.matches(true,super::ReaderPoint { virtual_daa:41,..before }));
        assert!(!before.matches(true,super::ReaderPoint { daa:39,..before }));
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
    fn payout_status_requires_paired_issuer_pins_and_never_gains_submission_permission() {
        let id = super::Hash64::from_u64_word(2).to_string();
        let args = ["misaka","palw","market-payout","status","--journal","vault","--policy",&id,"--request",&id,
            "--observers","127.0.0.1:8001","127.0.0.1:8002","127.0.0.1:8003"];
        let parse = |extra:&[&str]| crate::Cli::try_parse_from(args.into_iter().chain(extra.iter().copied()));
        assert!(parse(&[]).is_ok());
        assert!(parse(&["--palw-gc2-bootstrap-inputs","inventory"]).is_err());
        assert!(parse(&["--palw-gc2-bootstrap-inputs-sha256","digest"]).is_err());
        let mut pair=vec!["--palw-gc2-bootstrap-inputs","inventory","--palw-gc2-bootstrap-inputs-sha256","digest"];
        assert!(parse(&pair).is_ok());
        pair.push("--yes");
        assert!(parse(&pair).is_err());
    }

    #[test]
    fn payout_inventory_is_explicit_and_mutually_exclusive_with_one_request() {
        let id = super::Hash64::from_u64_word(2).to_string();
        for cmd in ["inspect-inputs", "protect-inputs"] {
            let mut args = vec!["misaka","palw","market-payout",cmd,"--journal","vault","--policy",&id];
            assert!(crate::Cli::try_parse_from(&args).is_err());
            args.push("--all");
            assert!(crate::Cli::try_parse_from(&args).is_ok());
            for option in ["--yes", "--remember"] {
                args.push(option);
                assert!(crate::Cli::try_parse_from(&args).is_err());
                args.pop();
            }
            args.extend(["--request", &id]);
            assert!(crate::Cli::try_parse_from(&args).is_err());
        }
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
