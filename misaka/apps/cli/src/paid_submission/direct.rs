//! Genesis-only TB1 admission. Inspect one seat without writing, then bind
//! its exact two-payment grant to the existing custody before signing.
//! No packet is sent here. The normal submit path rechecks the selected cut.
use super::{
    error,
    signing_journal::{self, Journal, Step},
    worker_sink,
};
use crate::{
    CliError, CliResult,
    node::Ctx,
    wallet::{self, NodeView},
};
use kaspa_consensus_core::{
    Hash64,
    config::{Config, params::Params},
    mldsa87_primitives::p2pkh_mldsa87_spk,
    palw_attempt_v2::palw_network_domain_v2_for,
    palw_state_v2::{PalwChainStateV2, palw_operator_id_v2},
    palw_tb1::{
        common_keys::channel_commitment,
        common_role::{
            CommonRoleSeat, funded_common_candidates,
            intent::{
                binding_keys,
                succession::{self, Application, Fee, Mandate},
            },
        },
        direct,
        stage_capacity::Allocation,
    },
    palw_tb1::carriage_block::budget::initial,
    tx::{Transaction, TransactionOutpoint, UtxoEntry},
};
use kaspa_rpc_core::{RpcTransaction, api::rpc::RpcApi};
use libcrux_ml_dsa::ml_dsa_87::{self, MLDSA87KeyPair};
use misaka_cli::paid_hex64::{self, Funding};
use misaka_palw_remote::tb1_exposure::common_keys::{intent::existing_worker_pairs, read_operator_seed};
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

mod status;

#[derive(clap::Args, Debug)]
pub(crate) struct Args {
    #[arg(long)]
    pinned_block: Hash64,
    /// One seat's existing custody, owner, operator and fee mandates.
    #[arg(long, required_if_eq_any = [("action","register"),("action","start")])]
    setup: Option<PathBuf>,
    #[arg(long, value_enum)]
    action: Action,
    /// Omit both options for a read-only inspection. Seat 0 also binds the start input.
    #[arg(long, requires = "output_packet")]
    approved: Option<Hash64>,
    #[arg(long, requires = "approved")]
    output_packet: Option<PathBuf>,
}

#[derive(Clone, Copy, Debug, clap::ValueEnum, PartialEq, Eq)]
enum Action {
    Register,
    Start,
    Status,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Setup {
    version: u16,
    genesis: Hash64,
    configuration: Hash64,
    seat: u8,
    custody: PathBuf,
    owner_seed: PathBuf,
    operator_seed: PathBuf,
    payer_seed: PathBuf,
    join_funding: PathBuf,
    start_funding: PathBuf,
}

fn load<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, CliError> {
    signing_journal::read(path, 64 << 10)?.ok_or_else(|| error("missing direct TB1 setup or funding"))
}

struct Scope<'a> {
    config: &'a direct::Config,
    network: Hash64,
    assignment: Hash64,
    seats: [CommonRoleSeat; 4],
}

impl<'a> Scope<'a> {
    fn new(params: &'a Params) -> Result<Self, CliError> {
        let config = direct::Config::selected(params).map_err(error)?;
        let seats = config.resolve(params).map_err(error)?;
        let network = palw_network_domain_v2_for(params.net.to_string().as_bytes(), Some(params.genesis.hash));
        let assignment = config.selected_assignment(params, network, &seats).map_err(error)?;
        Ok(Self { config, network, assignment, seats })
    }

    fn application(&self, seat: u8, join: &Funding, start: &Funding) -> Result<Application, CliError> {
        let i = usize::from(seat);
        let spec = self.config.seats.get(i).ok_or_else(|| error("direct seat must be 0..3"))?;
        let fee = |f: &Funding| Fee { input: f.point, cap: f.approved_fee_cap() };
        let total_cap =
            join.approved_fee_cap().checked_add(start.approved_fee_cap()).ok_or_else(|| error("direct fee cap overflow"))?;
        let app = Application {
            scope: self.config.scope(self.assignment, seat),
            participant: self.seats[i],
            keys: spec.keys,
            mandate: Mandate {
                payer: spec.payer,
                join: fee(join),
                registration: fee(start),
                total_cap,
                until_exclusive_daa: self.config.start_until_exclusive,
            },
        };
        direct::check_app(self.config, &self.seats, self.assignment, i, &app).map_err(error)?;
        Ok(app)
    }

    fn check_row(&self, state: &PalwChainStateV2, i: usize, row: &direct::Registration) -> CliResult {
        let point = state.last_point().ok_or_else(|| error("missing direct parent"))?;
        let seat = self.seats.get(i).ok_or_else(|| error("wrong direct seat"))?;
        let b = &row.binding;
        if b.network != self.network
            || b.assignment != self.assignment
            || usize::from(b.seat) != i
            || b.operator != seat.operator
            || b.bond != seat.bond
            || binding_keys(b) != row.application.keys
            || row.paid == 0
            || row.paid > row.application.mandate.join.cap
            || row.transaction == Hash64::default()
            || row.block == Hash64::default()
            || row.daa < self.config.open_daa
            || row.daa >= self.config.start_until_exclusive
            || row.daa > point.daa_score
            || row.blue > point.blue_score
        {
            return Err(error("selected direct registration differs from the Genesis duty"));
        }
        direct::check_app(self.config, &self.seats, self.assignment, i, &row.application).map_err(error)
    }

    fn validate_window(&self, params: &Params, state: &PalwChainStateV2, clock: (u64, u64), starting: bool) -> CliResult {
        let c = self.config;
        let (blue, daa) = clock;
        if !(c.open_daa..c.start_until_exclusive).contains(&daa)
            || !params.palw_tb1_common_roles_active_at(daa)
            || !params.resident_service_v3_active_at(daa)
            || params.palw_fast_final600_at(daa).is_none_or(|p| p.network != self.network)
            || params.palw_tb1_generation.is_none_or(|rules| daa < rules.activation_daa)
            || state.last_point().is_none_or(|p| p.blue_score >= blue || p.daa_score > daa)
            || state.tb1_common_direct_start().map_err(error)?.is_some()
            || state.tb1_initial_recovery().map_err(error)?.is_some()
            || state.tb1_common_initial_recovery().map_err(error)?.is_some()
            || state.tb1_current_common_handover().map_err(error)?.is_some()
        {
            return Err(error("direct start already consumed, inactive or outside original window"));
        }
        let plan = c.reviewed_plan(params, &self.seats).map_err(error)?;
        Allocation::check(params, state, self.assignment, &plan, blue, daa, c.evidence_until_exclusive)
            .map_err(error)?
            .ok_or_else(|| error("direct first service lacks reserved capacity"))?;
        // W12 reads the actual SCHEDULE and Court usage from the
        // selected sink below. Fixed partitions are legacy-only.
        if params.palw_tb1_carriage.is_some_and(|r| r.per_edge()) { return Ok(()); }
        let cost = succession::carrier::demand(params, starting).map_err(error)?;
        let mut room = params.palw_tb1_stage_capacity_policy().ok_or_else(|| error("missing stage policy"))?.partition;
        if let Some(schedule) = params.palw_winner_schedule_policy() {
            room = room.subtract(schedule.schedule_partition).ok_or_else(|| error("no direct room after SCHEDULE"))?;
        }
        room.subtract(cost).ok_or_else(|| error("direct carrier exceeds the remaining stage capacity"))?;
        Ok(())
    }
}

fn owner<'a>(state: &'a PalwChainStateV2, app: &Application) -> Result<&'a [u8; 2592], CliError> {
    state
        .bond(&app.participant.bond)
        .ok_or_else(|| error("missing direct owner bond"))?
        .pubkey
        .as_slice()
        .try_into()
        .map_err(|_| error("wrong direct bond key length"))
}

fn keys(setup: &Setup, app: &Application, owner: &[u8; 2592]) -> Result<Vec<MLDSA87KeyPair>, CliError> {
    let read = |path: &Path| read_operator_seed(path).map(ml_dsa_87::generate_key_pair).map_err(error);
    let mut keys = Vec::with_capacity(7);
    keys.push(read(&setup.owner_seed)?);
    keys.push(read(&setup.operator_seed)?);
    keys.extend(existing_worker_pairs(&setup.custody).map_err(error)?);
    keys.push(read(&setup.payer_seed)?);
    validate_signers(&keys, app, owner)?;
    Ok(keys)
}

fn validate_signers(keys: &[MLDSA87KeyPair], app: &Application, owner: &[u8; 2592]) -> CliResult {
    if keys.len() != 7 {
        return Err(error("direct registration requires seven signing roles"));
    }
    let public = |i: usize| keys[i].verification_key.as_slice();
    if public(0) != owner
        || palw_operator_id_v2(public(1)) != app.participant.operator
        || kaspa_hashes::blake2b_512_address_payload(public(6)) != app.mandate.payer
    {
        return Err(error("direct owner, operator or fee payer differs from Genesis"));
    }
    for (i, k) in keys.iter().enumerate() {
        let commitment = channel_commitment(k.verification_key.as_slice().try_into().map_err(|_| error("wrong ML-DSA key length"))?);
        if !(match i {
            2..=5 => app.keys[i - 2] == commitment,
            _ => !app.keys.contains(&commitment),
        }) {
            return Err(error("direct duty or channel key differs from the original consent"));
        }
    }
    Ok(())
}

// Every signer owns a separate durable intent. An interrupted signature
// stops its lane; a completed one is authenticated before continuing.
fn registration(journal: &Journal, app: &Application, owner: &[u8; 2592], keys: &[MLDSA87KeyPair]) -> Result<Vec<u8>, CliError> {
    validate_signers(keys, app, owner)?;
    let message = direct::register_message(app);
    let mut packet = message.clone();
    let stages = ["owner", "operator", "duty", "exec", "panel", "role", "payer"];
    let request = signing_journal::digest(&message)?;
    let mut missing = false;
    for stage in stages {
        if journal.inspect::<Vec<u8>>(stage, &request, 32768)?.is_none() {
            missing = true;
        } else if missing {
            return Err(error("direct registration lost an earlier signature"));
        }
    }
    for (i, (pair, domain)) in keys.iter().zip(direct::DOMAINS).enumerate() {
        let sig = match journal.begin::<Vec<u8>>(stages[i], &request, 32768)? {
            Step::Saved(sig) => sig,
            Step::Fresh(pending) => {
                let sig = kaspa_consensus_core::pq_accounts::trust_anchor::sign_leaf(&pair.signing_key, &message, domain, [0; 32])
                    .map_err(|_| error("direct TB1 consent signing failed"))?;
                let bytes = sig.as_slice().to_vec();
                pending.complete(&bytes)?;
                bytes
            }
        };
        let signature =
            ml_dsa_87::MLDSA87Signature::new(sig.as_slice().try_into().map_err(|_| error("invalid retained consent length"))?);
        kaspa_consensus_core::pq_accounts::auth_limits::ml87::verify_portable(&pair.verification_key, &message, domain, &signature)
            .map_err(|_| error("retained direct consent signature differs"))?;
        if i != 0 {
            packet.extend_from_slice(pair.verification_key.as_slice());
        }
        packet.extend_from_slice(&sig);
    }
    direct::verify_registration_payload(app, owner, &packet).map_err(error)?;
    Ok(packet)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Stability {
    point: Hash64,
    anchor: Hash64,
    #[serde(alias = "selectedCut")]
    parent_finality_point: Hash64,
    #[serde(default)]
    rules_id: Option<Hash64>,
    #[serde(default)]
    source_commit: Option<String>,
    stable: bool,
}

impl Stability {
    fn require(&self, tip: Hash64, block: Hash64) -> CliResult {
        if self.point != tip || self.anchor != block || self.parent_finality_point == Hash64::default() || !self.stable {
            return Err(error("registration has not reached the committed stability condition"));
        }
        Ok(())
    }
}

async fn observe_stability(node: &NodeView, tip: Hash64, block: Hash64) -> Result<Stability, CliError> {
    let config = direct::Config::selected(&node.params).map_err(error)?;
    let rules = (config.version == direct::AUTHENTICATED).then(|| config.registration_rules());
    let result = node
        .client
        .get_palw_fence_schedule(kaspa_rpc_core::GetPalwFenceScheduleRequest {
            view: if rules.is_some() { "tb1-direct-registration" } else { "tb1-recovery-anchor" }.into(),
            key: format!("{tip}/{block}"),
        })
        .await
        .map_err(error)?;
    if !result.available || !result.found {
        return Err(error("native registration stability unavailable"));
    }
    let status = serde_json::from_str::<Stability>(&result.view_json).map_err(error)?;
    if status.rules_id != rules || status.point != tip || status.anchor != block || status.parent_finality_point == Hash64::default() {
        return Err(error("different selected finality observation"));
    }
    Ok(status)
}

async fn stable(node: &NodeView, tip: Hash64, block: Hash64) -> CliResult {
    observe_stability(node, tip, block).await?.require(tip, block)
}

#[derive(Deserialize,PartialEq)]
#[serde(rename_all="camelCase")]
struct PositionRead {
    version: u16,
    kind: String,
    genesis: Hash64,
    selected_block: Hash64,
    native_post_state_root: Hash64,
    import_epoch: String,
    virtual_generation: String,
    read_only: bool,
    found: bool,
    state: initial::Quote,
}

async fn position_read(node:&NodeView,tip:Hash64,clock:(u64,u64),starting:bool) -> Result<Option<PositionRead>,CliError> {
    if !node.params.palw_tb1_carriage.is_some_and(|r|r.per_edge()) { return Ok(None); }
    let action=if starting {"start"} else {"register"};
    let response=node.client.get_palw_fence_schedule(kaspa_rpc_core::GetPalwFenceScheduleRequest{
        view:initial::VIEW.into(),key:format!("{tip}/{action}"),
    }).await.map_err(error)?;
    if !response.available || !response.found || response.view_json.len()>16384 {
        return Err(error("W12 initial capacity unavailable"));
    }
    let read:PositionRead=serde_json::from_str(&response.view_json).map_err(error)?;
    read.state.check(&node.params,tip,clock,starting).map_err(error)?;
    if read.version!=1 || read.kind!=initial::VIEW || read.genesis!=node.params.genesis.hash
        || read.selected_block!=tip || read.native_post_state_root!=read.state.root
        || read.import_epoch.parse::<u64>().is_err() || read.virtual_generation.parse::<u64>().is_err()
        || !read.found || !read.read_only {
        return Err(error("mismatched W12 initial capacity owner"));
    }
    Ok(Some(read))
}

struct Reviewed {
    position: Option<PositionRead>,
    registrations: [Hash64; 4],
    payer: Hash64,
    debit: Fee,
    entry: UtxoEntry,
}

impl Reviewed {
    fn check_payment(&self, params: &Params, tx: &Transaction, signed: bool) -> CliResult {
        let ([input], [output]) = (tx.inputs.as_slice(), tx.outputs.as_slice()) else {
            return Err(error("direct carrier needs one fee input and one change"));
        };
        if input.previous_outpoint != self.debit.input
            || output.value == 0
            || output.script_public_key != p2pkh_mldsa87_spk(&self.payer.as_bytes())
            || self.entry.amount.checked_sub(output.value).is_none_or(|fee| fee == 0 || fee > self.debit.cap)
        {
            return Err(error("direct carrier changes the reviewed payer, outpoint, cap or change"));
        }
        if let Some(read) = &self.position {
            if signed {
                read.state.check_packet(params, tx, &self.entry).map_err(error)?;
            } else {
                read.state.preview_payment(params, tx, &self.entry).map_err(error)?;
            }
        }
        Ok(())
    }
}

async fn review(
    node: &NodeView,
    state: &PalwChainStateV2,
    tip: Hash64,
    clock: (u64, u64),
    scope: &Scope<'_>,
    proposed: Option<&Application>,
) -> Result<Reviewed, CliError> {
    let starting = proposed.is_none();
    scope.validate_window(&node.params, state, clock, starting)?;
    let mut registrations = [Hash64::default(); 4];
    let mut used = HashSet::new();
    let mut live = HashMap::new();
    let mut candidate = None;
    for (i, seat) in scope.seats.iter().enumerate() {
        let existing = state.tb1_direct_registration(i as u8).map_err(error)?;
        let new = proposed.filter(|app| app.participant == *seat);
        let app = match (existing, new) {
            (None, None) if !starting => continue,
            (None, None) => return Err(error("direct start needs four selected registrations")),
            (Some(_), Some(_)) => return Err(error("direct registration already accepted")),
            (Some(row), None) => {
                scope.check_row(state, i, &row)?;
                if starting {
                    stable(node, tip, row.block).await?;
                    if i == 0 {
                        candidate = Some((row.application.mandate.payer, row.application.mandate.registration));
                    }
                }
                registrations[i] = row.id();
                row.application
            }
            (None, Some(app)) => {
                let m = app.mandate;
                candidate = Some((m.payer, m.join));
                live.insert(m.join.input, (m.payer, m.join.cap));
                *app
            }
        };
        direct::check_app(scope.config, &scope.seats, scope.assignment, i, &app).map_err(error)?;
        let m = app.mandate;
        if palw_operator_id_v2(owner(state, &app)?) != scope.config.seats[i].owner
            || !used.insert(m.join.input)
            || !used.insert(m.registration.input)
        {
            return Err(error("direct registration changed owner or reused a reserved fee source"));
        }
        live.insert(m.registration.input, (m.payer, m.registration.cap));
    }
    let (payer, debit) = candidate.ok_or_else(|| error("no matching direct seat"))?;
    let mut points: Vec<TransactionOutpoint> = live.keys().copied().collect();
    if direct::fee_conflict(state, &points).map_err(error)? {
        return Err(error("direct fee inputs already reserved"));
    }
    // Include every bond before the native operator deduplication. Limiting
    // this read to four preferred candidates could hide a conflicting bond.
    points.extend(state.bonds_iter().map(|(k, _)| k.0));
    let mut balances = HashMap::new();
    let mut selected_debit = None;
    for chunk in points.chunks(64) {
        let outpoints: Vec<_> = chunk.iter().map(|p| format!("{}:{}", p.transaction_id, p.index)).collect();
        let read = node
            .client
            .get_palw_acceptance_reads(kaspa_rpc_core::GetPalwAcceptanceReadsRequest {
                reserve_blocks: Vec::new(),
                outpoints: outpoints.clone(),
            })
            .await
            .map_err(error)?;
        if !read.available || read.sink != tip.to_string() || read.outpoints.len() != chunk.len() {
            return Err(error("missing direct collateral or fee inventory at pinned sink"));
        }
        for ((p, expected), row) in chunk.iter().zip(outpoints).zip(read.outpoints) {
            if row.outpoint != expected {
                return Err(error("misordered direct inventory"));
            }
            if let Some((payee, cap)) = live.get(p) {
                let script = p2pkh_mldsa87_spk(&payee.as_bytes());
                if !row.present
                    || row.amount <= *cap
                    || row.script_version != script.version()
                    || row.script_hex != faster_hex::hex_string(script.script())
                    || row.block_daa_score > clock.1
                    || kaspa_consensus_core::config::drill::palw_t12_public_genesis_txid_v1(&p.transaction_id)
                    || row.is_coinbase
                        && !kaspa_consensus_core::dns_finality::coinbase_spend_settled(
                            row.block_daa_score,
                            clock.1,
                            node.params.coinbase_spend_maturity(),
                            None,
                        )
                {
                    return Err(error("unavailable, immature or wrong direct fee source"));
                }
                if *p == debit.input {
                    selected_debit = Some(UtxoEntry::new(row.amount, script, row.block_daa_score, row.is_coinbase));
                }
            }
            if row.present {
                balances.insert(*p, row.amount);
            }
        }
    }
    let funded = funded_common_candidates(&node.params, state, scope.config.exposure_sompi, scope.config.max_candidates, |p| {
        balances.get(p).copied()
    })
    .map_err(error)?;
    if scope.seats.iter().any(|seat| !funded.contains(seat)) || worker_sink(node).await? != tip {
        return Err(error("direct service lacks four funded seats at the reviewed sink"));
    }
    let position=position_read(node,tip,clock,starting).await?;
    if let Some(read)=&position {
        let q=&read.state;
        // The signed carriage contains the state of the sink's parent.
        // The candidate is the sink's child, even if DAA did not move.
        let prior=state.tb1_selected_position(node.params.genesis.hash,q.rules).map_err(error)?;
        if prior.checked_add(2)!=Some(q.edge) || q.assignment!=scope.assignment || q.registrations!=registrations
            || q.start_payer!=starting.then_some(debit.input) {
            return Err(error("initial position, mandate or selected registrations changed"));
        }
    }
    Ok(Reviewed { position, registrations, payer, debit, entry: selected_debit.ok_or_else(|| error("direct fee input missing"))? })
}

pub(super) async fn review_signed(
    node: &NodeView,
    state: &PalwChainStateV2,
    tip: Hash64,
    clock: (u64, u64),
    tx: &Transaction,
) -> CliResult {
    let scope = Scope::new(&node.params)?;
    if !direct::framed(&tx.payload) {
        return Err(error("invalid direct TB1 packet"));
    }
    let app = if tx.payload.starts_with(direct::REGISTER) {
        let app: Application = borsh::from_slice(&tx.payload[8..succession::WITHDRAW_LEN - 4627]).map_err(error)?;
        direct::verify_registration_payload(&app, owner(state, &app)?, &tx.payload).map_err(error)?;
        Some(app)
    } else {
        None
    };
    let checked = review(node, state, tip, clock, &scope, app.as_ref()).await?;
    if app.is_none() && tx.payload != direct::start_payload(scope.assignment, checked.registrations) {
        return Err(error("direct start lost one of the original selected registrations"));
    }
    checked.check_payment(&node.params, tx, true)
}

fn approval(setup: &Setup, app: &Application, join: &Funding, start: &Funding) -> Result<Hash64, CliError> {
    // Deliberately omit the observation tip: the same two finite payments
    // remain authorized across retry, never a new input, fee or deadline.
    signing_journal::digest(&(
        "tb1-direct-grant-v1",
        setup.genesis,
        setup.configuration,
        setup.seat,
        direct::register_message(app),
        &join.output,
        join.accepting_daa,
        &start.output,
        start.accepting_daa,
    ))
}

impl Args {
    fn read_only(&self) -> CliResult {
        if self.action != Action::Status || self.setup.is_some() || self.approved.is_some() || self.output_packet.is_some() {
            return Err(error("read-only status accepts only a pinned block"));
        }
        Ok(())
    }
}

pub(crate) async fn run(ctx: &Ctx, args: Args) -> CliResult {
    if args.action == Action::Status {
        args.read_only()?;
        return status::run(ctx, args.pinned_block).await;
    }
    let setup: Setup = load(args.setup.as_deref().ok_or_else(|| error("direct action requires seat setup"))?)?;
    let starting = args.action == Action::Start;
    let node = wallet::connect(ctx).await?;
    let scope = Scope::new(&node.params)?;
    if setup.version != 1
        || setup.genesis != node.params.genesis.hash
        || setup.configuration != scope.config.id()
        || setup.seat >= 4
        || starting && setup.seat != 0
    {
        return Err(error("direct setup does not match this Genesis or designated start payer"));
    }
    super::check_paid_profile(&node).await?;
    let tip = args.pinned_block;
    let (view, head) = super::selected_carriage(&node, tip).await?;
    let state = &view.state;
    let join: Funding = load(&setup.join_funding)?;
    let start: Funding = load(&setup.start_funding)?;
    let app = scope.application(setup.seat, &join, &start)?;
    let grant = approval(&setup, &app, &join, &start)?;
    if args.approved.is_some_and(|id| id != grant) {
        return Err(error("changed direct setup, owner, payer or fee terms"));
    }
    if starting && state.tb1_direct_registration(0).map_err(error)?.is_none_or(|r| r.application != app) {
        return Err(error("the start payer did not register these exact terms"));
    }
    let payer_script = p2pkh_mldsa87_spk(&app.mandate.payer.as_bytes());
    let mut unique = HashSet::new();
    for input in [&join, &start] {
        if input.output.script_public_key != payer_script {
            return Err(error("direct funding differs from Genesis payer"));
        }
        input.inspect_payer(&mut unique).map_err(error)?;
    }
    let active = if starting { &start } else { &join };
    let holds = if starting && node.params.palw_tb1_carriage.is_some_and(|r|r.per_edge()) {
        let h = direct::funding::read(&node.params,state,head.daa_score).map_err(error)?;
        if h.pending_payer()!=Some(start.point) { return Err(error("missing selected Start fee hold")); }
        Some(h)
    } else { None };
    let check_active = || async {
        if let Some((_,why)) = super::fee_inputs_hold_with_start(&node,std::slice::from_ref(active),holds.as_ref()).await? {
            return Err(error(why));
        }
        Ok::<(),CliError>(())
    };
    check_active().await?;
    if !starting {
        super::check_spendable_fee_input(&node, &start).await?;
    }
    let clock = paid_hex64::candidate_clock(&node.client, &node.params, &head, active).await.map_err(error)?;
    let checked = review(&node, state, tip, clock, &scope, (!starting).then_some(&app)).await?;
    let owner_key = owner(state, &app)?;
    let signers = keys(&setup, &app, owner_key)?;
    let config = Config::new(node.params.clone());
    let start_body = direct::start_payload(scope.assignment, checked.registrations);
    // Price both actual frame lengths before registering. No placeholder
    // signature is published, retained as an authorization or submitted.
    let sizing = if starting {
        start_body.clone()
    } else {
        let mut bytes = direct::register_message(&app);
        bytes.resize(succession::JOIN_LEN, 0);
        bytes
    };
    let envelope = active.prepare_holder_payment(&config, sizing).map_err(error)?;
    checked.check_payment(&node.params, envelope.unsigned_transaction(), false)?;
    if !starting && setup.seat == 0 {
        start.prepare_holder_payment(&config, start_body.clone()).map_err(error)?;
    }
    let mut report = json!({"version":1,"genesis":setup.genesis,"configuration":setup.configuration,"assignment":scope.assignment,
        "approval":grant,"seat":setup.seat,"pinnedBlock":tip,"committedParent":view.parent,"candidateBlue":clock.0,"candidateDaa":clock.1,
        "startUntilExclusive":scope.config.start_until_exclusive,"serviceUntilExclusive":scope.config.service_until_exclusive,
        "evidenceUntilExclusive":scope.config.evidence_until_exclusive,"exposureSompi":scope.config.exposure_sompi,
        "joinInput":join.point,"startInput":start.point,"joinFeeCap":join.approved_fee_cap(),"startFeeCap":start.approved_fee_cap(),
        "registrations":checked.registrations,"action":if starting{"start"}else{"register"},"signed":false,"submitted":false});
    // Bind the fleet preview and signed result to the same post-state.
    // This quote covers only the next marker, never a future reservation.
    if let Some(read) = &checked.position {
        report["initialPosition"] = json!(&read.state);
    }
    let recheck = || async {
        let current = paid_hex64::candidate_clock(&node.client, &node.params, &head, active).await.map_err(error)?;
        super::check_tb1_fee_clock(tip, head.hash, clock, current)?;
        if checked.position != position_read(&node,tip,current,starting).await? || worker_sink(&node).await? != tip {
            return Err(error("direct TB1 selected tip or reservation changed; retain the original signing evidence"));
        }
        Ok::<(), CliError>(())
    };
    recheck().await?;
    let Some(output) = args.output_packet else {
        println!("{report}");
        return Ok(());
    };
    if args.approved != Some(grant) {
        return Err(error("explicit original direct approval required"));
    }
    let dir = setup.custody.join(format!("tb1-direct-{}-{}", setup.genesis, setup.seat));
    let _writer = node.writer()?;
    let journal = if starting { Journal::resume(&dir, grant)? } else { Journal::open(&dir, grant)? };
    let body = if starting {
        let prior = state.tb1_direct_registration(0).map_err(error)?.ok_or_else(|| error("missing direct start payer"))?;
        let mut original = direct::register_message(&app);
        let request = signing_journal::digest(&original)?;
        for (i, stage) in ["owner", "operator", "duty", "exec", "panel", "role", "payer"].iter().enumerate() {
            let signature =
                journal.inspect::<Vec<u8>>(stage, &request, 32768)?.ok_or_else(|| error("lost direct consent before start"))?;
            if i != 0 {
                original.extend_from_slice(signers[i].verification_key.as_slice());
            }
            original.extend_from_slice(&signature);
        }
        direct::verify_registration_payload(&app, owner_key, &original).map_err(error)?;
        let key = signing_journal::digest(&(grant, signing_journal::digest(&original)?, join.point, join.approved_fee_cap()))?;
        let saved = journal
            .inspect::<RpcTransaction>("registration-carrier", &key, 512 << 10)?
            .ok_or_else(|| error("lost direct registration before start"))?;
        let tx = Transaction::try_from(saved).map_err(error)?;
        join.prepare_holder_payment(&config, original).map_err(error)?.verify_signed(&tx).map_err(error)?;
        if tx.id() != prior.transaction {
            return Err(error("start registration differs from the retained original"));
        }
        start_body
    } else {
        registration(&journal, &app, owner_key, &signers)?
    };
    let exact = active.prepare_holder_payment(&config, body.clone()).map_err(error)?;
    checked.check_payment(&node.params, exact.unsigned_transaction(), false)?;
    let request = signing_journal::digest(&(grant, signing_journal::digest(&body)?, active.point, active.approved_fee_cap()))?;
    let name = if starting { "start-carrier" } else { "registration-carrier" };
    check_active().await?;
    recheck().await?;
    let tx = match journal.begin::<RpcTransaction>(name, &request, 512 << 10)? {
        Step::Saved(saved) => Transaction::try_from(saved).map_err(error)?,
        Step::Fresh(pending) => {
            let signed = exact.sign(&signers[6]).map_err(error)?;
            exact.verify_signed(&signed).map_err(error)?;
            pending.complete(&RpcTransaction::from(&signed))?;
            signed
        }
    };
    exact.verify_signed(&tx).map_err(error)?;
    checked.check_payment(&node.params, &tx, true)?;
    recheck().await?;
    super::save(&output, tip, &node.params, &json!({"point":view.parent,"transactions":[RpcTransaction::from(&tx)]}))?;
    report["transactionId"] = json!(tx.id());
    report["packet"] = json!(output);
    report["signed"] = json!(true);
    println!("{report}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::palw_state_v2::PalwBondKeyV2;

    fn h(n: u64) -> Hash64 {
        Hash64::from_u64_word(n)
    }

    #[test]
    fn direct_command_needs_an_explicit_signing_pair() {
        use clap::Parser;
        let pin = h(1).to_string();
        let base = ["misaka", "mining", "tb1-direct", "--pinned-block", &pin, "--setup", "setup.json", "--action"];
        let accepts = |tail: &[&str]| crate::Cli::try_parse_from(base.iter().copied().chain(tail.iter().copied())).is_ok();
        assert!(accepts(&["register"]));
        assert!(accepts(&["start", "--approved", &pin, "--output-packet", "start.json"]));
        assert!(!accepts(&["start", "--approved", &pin]));
        assert!(!accepts(&["register", "--output-packet", "pending.json"]));
        assert!(!accepts(&["recover"]));
    }

    #[test]
    fn old_genesis_and_stale_or_unstable_anchors_are_not_start_authority() {
        assert!(Scope::new(&kaspa_consensus_core::config::params::palw_t12_shipped_params()).is_err());
        let mut status = Stability { point: h(1), anchor: h(2), parent_finality_point: h(3), rules_id: None, source_commit: None, stable: true };
        status.require(h(1), h(2)).unwrap();
        assert!(status.require(h(2), h(2)).is_err());
        assert!(status.require(h(1), h(1)).is_err());
        status.stable = false;
        assert!(status.require(h(1), h(2)).is_err());
    }

    #[test]
    fn direct_consent_uses_seven_distinct_domains_and_only_replays_completed_bytes() {
        std::thread::Builder::new()
            .stack_size(16 << 20)
            .spawn(|| {
                let keys: Vec<_> = (1..=7u8).map(|seed| ml_dsa_87::generate_key_pair([seed; 32])).collect();
                let owner = keys[0].verification_key.as_slice().try_into().unwrap();
                let app = Application {
                    scope: h(1),
                    participant: CommonRoleSeat {
                        operator: palw_operator_id_v2(keys[1].verification_key.as_slice()),
                        bond: PalwBondKeyV2(TransactionOutpoint::new(h(2), 0)),
                    },
                    keys: std::array::from_fn(|i| channel_commitment(keys[2 + i].verification_key.as_slice().try_into().unwrap())),
                    mandate: Mandate {
                        payer: kaspa_hashes::blake2b_512_address_payload(keys[6].verification_key.as_slice()),
                        join: Fee { input: TransactionOutpoint::new(h(3), 0), cap: 100 },
                        registration: Fee { input: TransactionOutpoint::new(h(3), 1), cap: 100 },
                        total_cap: 200,
                        until_exclusive_daa: 55,
                    },
                };
                let dir = tempfile::tempdir().unwrap();
                let root = dir.path().join("grant");
                let journal = Journal::open(&root, h(4)).unwrap();
                assert!(registration(&journal, &app, owner, &keys[..6]).is_err());
                assert!(!root.join("owner.intent.json").exists());
                let mut other = app;
                other.keys.swap(0, 2);
                assert!(registration(&journal, &other, owner, &keys).is_err());
                assert!(!root.join("owner.intent.json").exists());
                let raw = registration(&journal, &app, owner, &keys).unwrap();
                assert!(direct::framed(&raw));
                assert_eq!(raw.len(), succession::JOIN_LEN);
                let resumed = Journal::resume(&root, h(4)).unwrap();
                assert_eq!(registration(&resumed, &app, owner, &keys).unwrap(), raw);
                for index in 0..7 {
                    let mut changed = raw.clone();
                    changed[succession::WITHDRAW_LEN - 1 + index * (2592 + 4627)] ^= 1;
                    assert!(direct::verify_registration_payload(&app, owner, &changed).is_err());
                }
                let mut changed = app;
                changed.mandate.until_exclusive_daa += 1;
                assert!(registration(&resumed, &changed, owner, &keys).is_err());
                std::fs::remove_file(root.join("exec.completed.json")).unwrap();
                assert!(registration(&resumed, &app, owner, &keys).is_err());
                assert!(!root.join("exec.completed.json").exists());
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
