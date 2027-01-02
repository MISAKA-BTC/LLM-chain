//! A private grant covers selected first responses, one op14 and one partial
//! op12. The ordinary wallet's shared book survives an outbox rollback.
pub(crate) mod assignment;
mod receipt;
mod scope;
mod standing;
use super::{
    error, grant_inventory as inventory,
    signing_journal::{self, Journal, Step, digest},
};
use crate::{
    CliError, CliResult,
    node::Ctx,
    wallet::{self, NodeView},
};
use kaspa_consensus_core::{
    Hash64,
    constants::MAX_SOMPI,
    hashing::sighash_type::SIG_HASH_ALL,
    mldsa87_primitives::MLDSA87_SIGNATURE_LEN as WIDTH,
    pq_accounts::trust_anchor::sign_leaf,
    tx::{Transaction, TransactionOutpoint as Point},
};
use kaspa_rpc_core::{RpcTransaction, api::rpc::RpcApi};
use kaspa_txscript::{MLDSA87_TX_CONTEXT, script_builder::ScriptBuilder};
use kaspa_wrpc_client::client::ReadSession;
use libcrux_ml_dsa::ml_dsa_87::{self, MLDSA87KeyPair as Key};
use misaka_input_reservations::{Mode, shared::RequiredHold};
use misaka_palw_sdk::{positive_source::*, resident_job::checked_import};
use serde::{Deserialize, Serialize};
pub(crate) use standing::series_template;
use std::{
    fs::File,
    path::{Path, PathBuf},
    time::Duration,
};
use zeroize::Zeroizing;

#[derive(Debug, clap::Args)]
pub(crate) struct Args {
    /// Private JSON approval for the exact native spend and separate registration fee.
    #[arg(long)]
    grant: String,
    /// Interpret the private grant as a bounded series of exact Case units.
    #[arg(long)]
    series: bool,
    #[arg(long)]
    journal: PathBuf,
    #[arg(long, requires = "submit")]
    payer_key_file: Option<String>,
    /// Allow one signing and delivery per approved stage. Otherwise reconcile only.
    #[arg(long, requires = "payer_key_file")]
    submit: bool,
    /// Seconds to follow selected tips, including in read-only mode. No retry replenishes an approval.
    #[arg(long,default_value_t=0,value_parser=clap::value_parser!(u16).range(0..=600))]
    follow_seconds: u16,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Grant {
    genesis: Hash64,
    assignment: Hash64,
    request: Hash64,
    result: Hash64,
    unit: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    batch: Vec<CasePaymentLine>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    scope: Option<SourceScopeV2>,
    duty: Receipt,
    response: Receipt,
    debit: Point,
    fee_input: Point,
    registration_input: Point,
    external_fee: u64,
    max_registration_fee: u64,
    max_metadata_fee: u64,
    register_before_daa: u64,
    funding_admission_before_daa: u64,
    custody_until_daa: u64,
    spend_id: Hash64,
    terms_id: Hash64,
}

fn held() -> CliError {
    error("Case grant or selected payment changed; retain the original journal and input reservations")
}

impl Grant {
    fn inputs(&self) -> [Point; 3] {
        [self.debit, self.fee_input, self.registration_input]
    }
    fn operations(&self) -> Result<Vec<(Hash64, Hash64)>, CliError> {
        if self.batch.is_empty() {
            return Ok(vec![(self.legacy_operation()?, self.operation()?)]);
        }
        if self.scope.is_none()
            || !(2..=61).contains(&self.batch.len())
            || self.batch[0].unit != self.unit
            || self.batch[0].response != self.response
            || !self.batch.windows(2).all(|p| p[0].unit < p[1].unit)
        {
            return Err(held());
        }
        self.batch
            .iter()
            .map(|line| {
                let legacy = digest(&("case-payment-v2", self.genesis, self.assignment, self.result, line.unit))?;
                Ok((legacy, scope::operation(legacy, self.scope)?))
            })
            .collect()
    }

    fn hold(&self, directory: &Path, binding: Hash64) -> Result<RequiredHold, CliError> {
        let mut hold = inventory::client_hold(self.genesis, directory, "case-payment-v2", self.operation()?, binding, self.inputs())?;
        // Reserve every scoped unit under the same writer as the three
        // inputs, so overlapping batches cannot each begin signing.
        for (_, op) in self.operations()?.into_iter().skip(1) {
            hold.keys.push(inventory::client_slot(self.genesis, "case-payment-v2", op)?);
        }
        hold.keys.sort_unstable_by_key(|key| key.as_bytes());
        Ok(hold)
    }

    fn check(&self, o: &Observation) -> CliResult {
        self.operations()?;
        let s = o.status.as_ref().map_err(|_| held())?;
        let (duty, response) = match s.charge {
            Charge::Unpaid { duty, response } if s.current == Some(self.debit) => (duty, response),
            Charge::Paid { duty, response, debit, output, .. } if debit == self.debit && output == Point::new(self.spend_id, 0) => {
                (duty, response)
            }
            _ => return Err(held()),
        };
        let [a, b, c] = self.inputs();
        if self.genesis != o.genesis
            || s.assignment != self.assignment
            || self.duty != duty
            || self.response != response
            || self.request != o.query.request
            || self.unit != o.query.unit
            || self.result != o.query.result
            || a == b
            || a == c
            || b == c
            || [b, c].contains(&s.original)
            || [self.external_fee, self.max_registration_fee, self.max_metadata_fee].iter().any(|n| *n == 0 || *n > MAX_SOMPI)
            || self.register_before_daa > self.funding_admission_before_daa
            || self.custody_until_daa == u64::MAX
            || self.funding_admission_before_daa > self.custody_until_daa
        {
            return Err(held());
        }
        Ok(())
    }
    fn legacy_operation(&self) -> Result<Hash64, CliError> {
        digest(&("case-payment-v2", self.genesis, self.assignment, self.result, self.unit))
    }
    fn operation(&self) -> Result<Hash64, CliError> {
        scope::operation(self.legacy_operation()?, self.scope)
    }
    fn preflight_unit(&self) -> CliResult {
        let root = inventory::root()?;
        for (legacy, operation) in self.operations()? {
            scope::preflight(&root, self.genesis, legacy, operation)?;
        }
        Ok(())
    }
    fn match_scope(&self, actual: SourceScopeV2) -> CliResult {
        if self.scope.is_some_and(|expected| expected != actual) {
            return Err(error("Case payment differs from the original source kind or source identifier"));
        }
        Ok(())
    }
    fn match_scoped_receipt(&self, (scope, fees): (SourceScopeV2, CasePaymentFees)) -> CliResult {
        // Unlike the op14 cap, the op12 fee fixes the signed change output.
        if !fees.registration_by_payer
            || !fees.external_by_payer
            || self.external_fee != fees.external
            || fees.registration > self.max_registration_fee
            || fees.metadata > self.max_metadata_fee
            || fees.metadata > fees.registration
        {
            return Err(error("Case payment differs from the approved payer or fee bounds"));
        }
        self.match_scope(scope)
    }
    fn window(&self, now: u64) -> CaseRelayWindow {
        CaseRelayWindow {
            registration_daa: now,
            register_before_daa: self.register_before_daa,
            funding_admission_before_daa: self.funding_admission_before_daa,
            custody_until_daa: self.custody_until_daa,
            max_metadata_fee: self.max_metadata_fee,
        }
    }
}

fn sign(key: &Key, hash: Hash64, context: &[u8]) -> Result<[u8; WIDTH], CliError> {
    let signature = sign_leaf(&key.signing_key, hash.as_byte_slice(), context, [0; 32]).map_err(error)?;
    Ok(*signature.as_ref())
}

fn authorize(key: &Key, unsigned: &Transaction, hashes: &[Hash64]) -> Result<Transaction, CliError> {
    let mut tx = unsigned.clone();
    if hashes.len() != tx.inputs.len() || hashes.is_empty() {
        return Err(held());
    }
    for (input, h) in tx.inputs.iter_mut().zip(hashes) {
        let mut data = sign(key, *h, MLDSA87_TX_CONTEXT)?.to_vec();
        data.push(SIG_HASH_ALL.to_u8());
        input.signature_script =
            ScriptBuilder::new().add_data(&data).and_then(|b| b.add_data(key.verification_key.as_slice())).map_err(error)?.drain();
    }
    tx.finalize();
    Ok(tx)
}

const LIMIT: usize = 512 << 10;
struct Outbox<'a> {
    journal: Journal,
    binding: Hash64,
    operation: Hash64,
    directory: &'a Path,
    _lock: File,
}

fn stage_hold(operation: Hash64, binding: Hash64, name: &str) -> Result<RequiredHold, CliError> {
    Ok(RequiredHold { owner: digest(&("case-stage-v2", binding, name))?, keys: vec![digest(&("case-once-v2", operation, name))?] })
}

impl<'a> Outbox<'a> {
    fn open(g: &Grant, directory: &'a Path, enroll: bool) -> Result<Self, CliError> {
        let operation = g.operation()?;
        let binding = digest(&("case-grant-v2", g))?;
        let existing = inventory::held(g.genesis, g.debit)?;
        let journal = if existing {
            Journal::resume(directory, binding)?
        } else if enroll {
            Journal::open(directory, binding)?
        } else {
            return Err(held());
        };
        let lock = File::open(directory).map_err(error)?;
        lock.try_lock().map_err(|_| error("Case grant already in use"))?;
        if !existing {
            if g.scope.is_some() {
                for (legacy, _) in g.operations()? {
                    scope::reserve(&inventory::root()?, g.genesis, legacy)?;
                }
            }
            g.hold(directory, binding)?.prepare(&inventory::root()?, Mode::Fresh).and_then(|guard| guard.commit()).map_err(error)?;
        }
        let this = Self { journal, operation, binding, directory, _lock: lock };
        this.check(g)?;
        Ok(this)
    }
    fn check(&self, g: &Grant) -> CliResult {
        if g.scope.is_some() {
            for (legacy, _) in g.operations()? {
                scope::guard(g.genesis, legacy)?.verify(&inventory::root()?).map_err(error)?;
            }
        }
        g.hold(self.directory, self.binding)?.verify(&inventory::root()?).map_err(error)
    }
    fn saved(&self, name: &str) -> Result<Option<String>, CliError> {
        let value = self.journal.inspect::<String>(name, &self.binding, LIMIT)?;
        let hold = stage_hold(self.operation, self.binding, name)?;
        let root = inventory::root()?;
        if value.is_some() {
            hold.verify(&root).map_err(error)?;
        } else if misaka_input_reservations::occupied(&root, &hold.keys[0].as_bytes()).map_err(error)? {
            return Err(error("Case journal lost a consumed stage; recover the original before continuing"));
        }
        Ok(value)
    }
    fn once(
        &self,
        node: &NodeView,
        g: &Grant,
        name: &str,
        action: impl FnOnce() -> Result<String, CliError>,
    ) -> Result<String, CliError> {
        self.check(g)?;
        let _writer = node.writer()?;
        let Step::Fresh(intent) = self.journal.begin::<String>(name, &self.binding, LIMIT)? else { return Err(held()) };
        let root = inventory::root()?;
        stage_hold(self.operation, self.binding, name)?.prepare(&root, Mode::Fresh).and_then(|p| p.commit()).map_err(error)?;
        let value = action()?;
        intent.complete(&value)?;
        if self.saved(name)?.as_ref() != Some(&value) {
            return Err(held());
        }
        Ok(value)
    }
}

fn encode(tx: &Transaction) -> Result<String, CliError> {
    Ok(faster_hex::hex_string(&borsh::to_vec(tx).map_err(error)?))
}
fn decode(value: &str) -> Result<Transaction, CliError> {
    let mut bytes = vec![0; value.len() / 2];
    faster_hex::hex_decode(value.as_bytes(), &mut bytes).map_err(error)?;
    let tx: Transaction = borsh::from_slice(&bytes).map_err(error)?;
    if !tx.id_is_current() || encode(&tx)? != value {
        return Err(held());
    }
    Ok(tx)
}
struct Read<'a> {
    node: &'a NodeView,
    session: ReadSession,
    epoch: Option<u64>,
    report: Observation,
}

impl Read<'_> {
    async fn current(&self) -> CliResult {
        let client = &self.node.client;
        if selected_source_accounting(client, self.report.genesis, self.report.query).await.map_err(error)? != self.report {
            return Err(held());
        }
        self.connection_current().await
    }
    async fn connection_current(&self) -> CliResult {
        let client = &self.node.client;
        if checked_import(client, &self.node.params).await.map_err(error)? != self.epoch
            || client.get_sink().await.map_err(error)?.sink != self.report.query.selected_parent
            || !client.same_read_session(&self.session)
        {
            return Err(held());
        }
        Ok(())
    }
    // History can disappear between planning and a signing or dispatch
    // boundary. Return no clearance, even for a journaled transaction.
    async fn ready(&self, g: &Grant, plan: &CaseRelayPlan, registration: Option<&Transaction>) -> Result<Option<()>, CliError> {
        let node = self.node;
        let client = &node.client;
        let (fee, entry, _) = plan.payer_fee_coin().map_err(error)?;
        let mut ordinary = vec![fee];
        if let Some(tx) = registration {
            if receipt::history(plan.check_exact_registration(client, &node.params, &self.report, tx).await)?.is_none() {
                self.current().await?;
                return Ok(None);
            }
        } else {
            plan.check_unregistered(client, &self.report).await.map_err(error)?;
            if !g.batch.is_empty() {
                let more: Vec<_> = g.batch.iter().skip(1).map(|line| line.unit).collect();
                let current = Box::pin(selected_source_batch(client, &node.params, &self.report, &more)).await;
                let Some(selected) = receipt::history(current)? else {
                    self.current().await?;
                    return Ok(None);
                };
                let (candidate, scope) = selected.ok_or_else(held)?;
                g.match_scope(scope)?;
                if candidate.payments() != g.batch.as_slice() {
                    return Err(held());
                }
            }
            let priced = plan
                .check_payer_registration_cost(client, &node.params, &self.report, g.max_registration_fee, Some(g.registration_input))
                .await;
            if receipt::history(priced)?.is_none() {
                self.current().await?;
                return Ok(None);
            }
            ordinary.push(g.registration_input);
        }
        wallet::ordinary_locks::check_node(node, None, ordinary.iter().copied()).await?;
        ordinary.push(g.debit);
        wallet::ordinary_locks::check_local(node, &ordinary)?;
        let address = kaspa_txscript::extract_script_pub_key_address(&entry.script_public_key, node.params.prefix()).map_err(error)?;
        let pending = client.get_mempool_entries_by_addresses(vec![address], true, false).await.map_err(error)?;
        if pending.iter().flat_map(|a| a.sending.iter().chain(&a.receiving)).any(|e| {
            e.transaction
                .inputs
                .iter()
                .any(|i| ordinary.iter().any(|p| i.previous_outpoint == kaspa_rpc_core::RpcTransactionOutpoint::from(*p)))
        }) {
            return Err(error("Case input already pending"));
        }
        self.current().await.map(Some)
    }
}

fn signed_stage(out: &Outbox<'_>, name: &str, dispatch: &str) -> Result<Option<Transaction>, CliError> {
    let tx = out.saved(name)?.as_deref().map(decode).transpose()?;
    if let Some(saved) = out.saved(dispatch)? {
        if tx.as_ref().map(encode).transpose()?.as_ref() != Some(&saved) {
            return Err(held());
        }
    }
    Ok(tx)
}

struct Saved {
    consent: Option<String>,
    reg: Option<Transaction>,
    payment: Option<Transaction>,
}

impl Saved {
    fn read(out: &Outbox<'_>, g: &Grant) -> Result<Self, CliError> {
        let consent = out.saved("consents")?;
        let reg = signed_stage(out, "registration", "send-registration")?;
        let payment = signed_stage(out, "payment", "send-payment")?;
        let stages = Self { consent, reg, payment };
        stages.check(g.inputs(), g.spend_id)?;
        Ok(stages)
    }

    fn check(&self, [debit, fee, registration]: [Point; 3], spend: Hash64) -> CliResult {
        if let Some(reg) = &self.reg {
            let [input] = reg.inputs.as_slice() else { return Err(held()) };
            if input.previous_outpoint != registration || self.consent.as_ref() != Some(&faster_hex::hex_string(&reg.payload)) {
                return Err(held());
            }
        }
        if let Some(payment) = &self.payment {
            let [first, second] = payment.inputs.as_slice() else { return Err(held()) };
            if self.reg.is_none() || payment.id() != spend || first.previous_outpoint != debit || second.previous_outpoint != fee {
                return Err(held());
            }
        }
        Ok(())
    }
}

// A retry only restarts observation. Never classify an arbitrary SDK
// error (e.g. a missing coin) as a new selection by its error text.
#[derive(Default)]
struct Pass {
    parent: Option<Hash64>,
    first: Option<(Query, u64, u64)>,
    stopped: bool,
    confirmed: Option<receipt::Confirmed>,
}

impl Pass {
    fn observe(&mut self, o: &Observation) {
        if let Ok(s) = &o.status {
            self.first.get_or_insert((o.query, s.generation, s.import_epoch));
        }
    }

    fn changed(&self, query: Query, version: Result<(u64, u64), Hold>) -> bool {
        !self.stopped
            && self.first.is_some_and(|(first, generation, epoch)| {
                first == query
                    && match version {
                        Ok(value) => value != (generation, epoch),
                        Err(reason) => reason == Hold::Changed,
                    }
            })
    }

    // Check the first unit again on failure only. The selected parent
    // can survive both a virtual publication change and a fresh import.
    async fn refresh(&self, node: &NodeView, failed: bool) -> Result<bool, CliError> {
        let Some(parent) = self.parent else { return Ok(false) };
        if failed && self.stopped {
            return Ok(false);
        }
        if node.client.get_sink().await.map_err(error)?.sink != parent {
            return Ok(true);
        }
        if failed
            && let Some((query, _, _)) = self.first
            && let Ok(o) = selected_source_accounting(&node.client, node.params.genesis.hash, query).await
        {
            return Ok(self.changed(o.query, o.status.map(|s| (s.generation, s.import_epoch))));
        }
        Ok(false)
    }

    // An ambiguous local write or dispatch is never a stale read.
    fn record<T>(&mut self, result: Result<T, CliError>) -> Result<T, CliError> {
        if result.is_err() {
            self.stopped = true;
        }
        result
    }
}

fn waiting(reason: Hold) -> Result<&'static str, CliError> {
    match reason {
        Hold::MissingOriginal => Ok("missingOriginal"),
        Hold::Budget => Ok("waitingForCapacity"),
        Hold::Unavailable => Ok("sourceUnavailable"),
        Hold::Changed => Ok("selectionChanged"),
        other => Err(error(format!("Case series held for selected source history ({other:?})"))),
    }
}

async fn step(node: &NodeView, g: &Grant, args: &Args) -> Result<(&'static str, Option<receipt::Confirmed>), CliError> {
    let mut pass = Pass::default();
    let result = Box::pin(selected_step(node, g, args, None, &mut pass)).await;
    if result.is_err() && args.follow_seconds > 0 && pass.refresh(node, true).await? {
        return Ok(("selectionChanged", None));
    }
    Ok((result?, pass.confirmed))
}

async fn selected_step(
    node: &NodeView,
    g: &Grant,
    args: &Args,
    pinned: Option<(&Observation, &ReadSession)>,
    pass: &mut Pass,
) -> Result<&'static str, CliError> {
    let client = &node.client;
    let params = &node.params;
    if !params.is_paid_devnet() || g.genesis != params.genesis.hash {
        return Err(error("Case payments require the approved paid Devnet profile"));
    }
    let session = client.read_session();
    let epoch = checked_import(client, params).await.map_err(error)?;
    let parent = client.get_sink().await.map_err(error)?.sink;
    pass.parent.get_or_insert(parent);
    let query = Query { selected_parent: parent, request: g.request, result: g.result, unit: g.unit };
    let report = match pinned {
        Some((prior, connection)) if prior.query == query && client.same_read_session(connection) => prior.clone(),
        Some(_) => return Err(error("selected Case series changed during review; reopen its original journal")),
        None => selected_source_accounting(client, g.genesis, query).await.map_err(error)?,
    };
    pass.observe(&report);
    if let Err(reason) = report.status {
        return waiting(reason);
    }
    pass.record(g.check(&report))?;
    let s = report.status.map_err(|_| held())?;
    if epoch.is_some_and(|e| e != s.import_epoch) {
        return Err(held());
    }
    let read = Read { node, session, epoch, report };
    let o = &read.report;
    if matches!(s.charge, Charge::Paid { .. }) {
        let found = Box::pin(receipt::paid_carrier(&read, g, &args.journal, args.submit, pass)).await?;
        return Ok(if found.is_some() { "selectedPayment" } else { "paymentHistoryUnavailable" });
    }
    // A retained grant must reopen all earlier literal packets before
    // extending the chain, including after the C cursor has moved.
    let resumed = if inventory::held(g.genesis, g.debit)? {
        let out = pass.record(Outbox::open(g, &args.journal, false))?;
        let saved = pass.record(Saved::read(&out, g))?;
        if pass.record(receipt::was_selected(&out, saved.payment.as_ref()))? {
            read.current().await?;
            return Ok("paymentNoLongerSelected");
        }
        Some((out, saved))
    } else {
        None
    };
    let more: Vec<_> = g.batch.iter().skip(1).map(|v| v.unit).collect();
    let Some(candidate) = receipt::history(Box::pin(selected_source_batch(client, params, o, &more)).await)? else {
        read.current().await?;
        return Ok("paymentHistoryUnavailable");
    };
    let (candidate, scope) = candidate.ok_or_else(held)?;
    if candidate.payments() != g.batch.as_slice() {
        return Err(held());
    }
    pass.record(g.match_scope(scope))?;
    let vacant = candidate.vacant_registration(client, o, g.spend_id).await.map_err(error)?;
    let now = s.close.now_daa;
    if now >= g.funding_admission_before_daa || (vacant && now >= g.register_before_daa) {
        return Err(error("Case window closed; retain reservations for selected-history reconciliation"));
    }
    let plan = if vacant {
        candidate.pinned_payer_relay(client, params, o, g.window(now), g.fee_input, g.external_fee).await
    } else {
        let saved = resumed.as_ref().and_then(|(_, stages)| stages.reg.as_ref()).ok_or_else(held)?;
        candidate
            .resume_pinned_case_registration(client, params, o, g.external_fee, g.fee_input, g.spend_id, saved, g.max_registration_fee)
            .await
    };
    let Some(plan) = receipt::history(plan)? else {
        read.current().await?;
        return Ok("paymentHistoryUnavailable");
    };
    let (purpose, template) = plan.signing_hashes().map_err(error)?;
    let terms = plan.terms();
    if purpose != g.terms_id
        || plan.spend().id() != g.spend_id
        || plan.payer_fee_coin().map_err(error)?.0 != g.fee_input
        || terms.register_before_daa != g.register_before_daa
        || terms.funding_admission_before_daa != g.funding_admission_before_daa
        || terms.custody_until_daa != g.custody_until_daa
        || terms.max_metadata_fee != g.max_metadata_fee
    {
        return Err(held());
    }
    if resumed.is_none() {
        if !vacant || !args.submit {
            return Err(held());
        }
        pass.record(g.preflight_unit())?;
        let Some(()) = read.ready(g, &plan, None).await? else { return Ok("paymentHistoryUnavailable") };
    }
    let pair = if args.submit {
        let path = args.payer_key_file.as_ref().ok_or_else(held)?;
        crate::keys::require_key_file_mode(path)?;
        let seed = Zeroizing::new(crate::keys::KeySource { key_file: Some(path.clone()), key_stdin: false }.resolve()?);
        let pair = ml_dsa_87::generate_key_pair(*seed);
        if pair.verification_key.as_slice() != plan.payer_key().as_slice() {
            return Err(held());
        }
        Some(pair)
    } else {
        None
    };
    let (out, Saved { consent, reg, payment }) = if let Some(prior) = resumed {
        prior
    } else {
        let out = pass.record(Outbox::open(g, &args.journal, true))?;
        let saved = pass.record(Saved::read(&out, g))?;
        (out, saved)
    };
    if vacant && (payment.is_some() || out.saved("send-registration")?.is_some()) {
        read.current().await?;
        return Ok("awaitingSelectedRegistration");
    }
    let previous = if vacant { None } else { Some(reg.as_ref().ok_or_else(held)?) };
    // The pinned resume already checked the selected op14 in its original
    // slot. Read::ready repeats the live check before each privileged step.
    if let Some(registered) = previous {
        if g.scope.is_some() && !plan.registration_fee_by_payer(registered).map_err(error)? {
            return Err(held());
        }
        if let Some(tx) = &payment {
            plan.verify_payer_spend(tx).map_err(error)?
        }
        if out.saved("send-payment")?.is_some() {
            read.current().await?;
            return Ok("awaitingSelectedPayment");
        }
    }
    let Some(key) = pair.as_ref() else {
        read.current().await?;
        return Ok(if vacant { "registrationNotSelected" } else { "registrationSelected" });
    };
    let (dispatch, signed) = if vacant {
        let payload = if let Some(saved) = consent {
            saved
        } else {
            let Some(()) = read.ready(g, &plan, None).await? else { return Ok("paymentHistoryUnavailable") };
            pass.record(out.once(node, g, "consents", || {
                let a = sign(key, purpose, FUNDING_RELAY_REGISTER_CONTEXT_V2)?;
                let b = sign(key, template, MLDSA87_TX_CONTEXT)?;
                Ok(faster_hex::hex_string(&plan.registration_payload(a, b).map_err(error)?))
            }))?
        };
        let mut bytes = vec![0; payload.len() / 2];
        faster_hex::hex_decode(payload.as_bytes(), &mut bytes).map_err(error)?;
        let quote = plan
            .prepare_selected_registration(
                client,
                params,
                o,
                &bytes,
                plan.payer_key(),
                g.max_registration_fee,
                Some(g.registration_input),
            )
            .await;
        let Some(quote) = receipt::history(quote)? else {
            read.current().await?;
            return Ok("paymentHistoryUnavailable");
        };
        let tx = if let Some(tx) = reg.as_ref() {
            tx.clone()
        } else {
            let Some(()) = read.ready(g, &plan, None).await? else { return Ok("paymentHistoryUnavailable") };
            decode(&pass.record(
                out.once(node, g, "registration", || encode(&authorize(key, quote.transaction(), &[quote.signing_hash()])?)),
            )?)?
        };
        quote.verify_signed(&tx).map_err(error)?;
        ("send-registration", tx)
    } else {
        let tx = if let Some(tx) = payment {
            tx
        } else {
            let Some(()) = read.ready(g, &plan, previous).await? else { return Ok("paymentHistoryUnavailable") };
            decode(&pass.record(
                out.once(node, g, "payment", || encode(&authorize(key, plan.spend(), &plan.payer_spend_hashes().map_err(error)?)?)),
            )?)?
        };
        plan.verify_payer_spend(&tx).map_err(error)?;
        ("send-payment", tx)
    };
    let Some(()) = read.ready(g, &plan, previous).await? else { return Ok("paymentHistoryUnavailable") };
    // Consume the sole delivery right before the first RPC poll. Loss of
    // the response leaves the exact signed packet for selection checks.
    pass.stopped = true;
    out.once(node, g, dispatch, || encode(&signed))?;
    if !client.same_read_session(&read.session) {
        return Err(held());
    }
    let ack = node
        .writer()?
        .submit(RpcTransaction::from(&signed))
        .await
        .map_err(|_| error("Case dispatch uncertain; retain journal and reconcile selected bytes"))?;
    if ack != signed.id() {
        return Err(held());
    }
    Ok(if vacant { "awaitingSelectedRegistration" } else { "awaitingSelectedPayment" })
}

pub(crate) async fn run(ctx: &Ctx, args: Args) -> CliResult {
    crate::keys::require_key_file_mode(&args.grant)?;
    if args.series {
        return Box::pin(standing::run(ctx, args)).await;
    }
    let g: Grant = signing_journal::read(Path::new(&args.grant), 128 << 10)?.ok_or_else(held)?;
    let node = wallet::connect(ctx).await?;
    let start = tokio::time::Instant::now();
    let limit = Duration::from_secs(u64::from(args.follow_seconds));
    loop {
        let (status, confirmed) = step(&node, &g, &args).await?;
        let mut doc = serde_json::json!({"status":status,"spendId":g.spend_id,"termsId":g.terms_id});
        if let Some(confirmed) = confirmed {
            doc["selectedReceipt"] = serde_json::json!(confirmed);
        }
        println!("{doc}");
        if status == "selectedPayment" || start.elapsed() >= limit {
            break;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
        if start.elapsed() > limit {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn case_follow_reopens_only_a_changed_publication_of_the_same_unit() {
        let h = Hash64::from_u64_word;
        let query = Query { selected_parent: h(1), request: h(2), result: h(3), unit: 4 };
        let mut pass = Pass { parent: Some(query.selected_parent), first: Some((query, 7, 8)), ..Pass::default() };
        assert!(!pass.changed(query, Ok((7, 8))));
        assert!(!pass.changed(Query { unit: 5, ..query }, Ok((8, 8))));
        assert!(!pass.changed(Query { request: h(9), ..query }, Ok((8, 8))));
        assert!(!pass.changed(query, Err(Hold::Unavailable)));
        assert!(pass.changed(query, Err(Hold::Changed)));
        assert!(pass.changed(query, Ok((8, 8))));
        assert!(pass.changed(query, Ok((7, 9))));
        pass.record(Ok(())).unwrap();
        assert!(pass.changed(query, Ok((8, 9))));
        assert!(pass.record::<()>(Err(held())).is_err());
        assert!(!pass.changed(query, Ok((8, 9))));
        assert!(!pass.changed(query, Err(Hold::Changed)));
    }

    #[test]
    fn case_follow_never_treats_a_scope_or_deadline_error_as_a_pending_receipt() {
        for reason in [Hold::Inactive, Hold::Mismatch, Hold::OutOfRange, Hold::Deadline, Hold::Unsupported] {
            assert!(waiting(reason).is_err());
        }
        assert_eq!(waiting(Hold::Changed).unwrap(), "selectionChanged");
        assert_eq!(waiting(Hold::MissingOriginal).unwrap(), "missingOriginal");
        assert_eq!(waiting(Hold::Unavailable).unwrap(), "sourceUnavailable");
        assert_eq!(waiting(Hold::Budget).unwrap(), "waitingForCapacity");
    }

    #[test]
    fn case_resume_links_the_exact_consent_registration_and_two_payment_inputs() {
        use kaspa_consensus_core::tx::TransactionInput;
        let points = [1, 2, 3].map(|id| Point::new(Hash64::from_u64_word(id), 0));
        let [debit, fee, carrier] = points;
        let input = |p| TransactionInput::new(p, vec![1], 0, 1);
        let mut reg = Transaction::default();
        reg.inputs = vec![input(carrier)];
        reg.payload = vec![1, 0, 176, 2, 0, 1, 0, 14];
        reg.finalize();
        let mut payment = Transaction::default();
        payment.inputs = vec![input(debit), input(fee)];
        payment.payload = vec![1, 0, 176, 2, 0, 1, 0, 12];
        payment.finalize();
        let id = payment.id();
        let mut saved = Saved { consent: Some(faster_hex::hex_string(&reg.payload)), reg: Some(reg), payment: Some(payment) };
        saved.check(points, id).unwrap();
        assert!(saved.check([debit, carrier, fee], id).is_err());
        assert!(saved.check([fee, debit, carrier], id).is_err());
        assert!(saved.check(points, Hash64::default()).is_err());
        saved.consent.as_mut().unwrap().push_str("00");
        assert!(saved.check(points, id).is_err());
        saved.reg = None;
        assert!(saved.check(points, id).is_err());
    }

    #[test]
    fn case_stage_is_single_use_across_journal_rollback_and_fee_replacement() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("book");
        let h = Hash64::from_u64_word;
        let first = stage_hold(h(1), h(2), "send-registration").unwrap();
        first.prepare(&root, Mode::Fresh).unwrap().commit().unwrap();
        first.verify(&root).unwrap();
        assert!(first.prepare(&root, Mode::Fresh).is_err());
        let other = stage_hold(h(1), h(3), "send-registration").unwrap();
        assert!(other.verify(&root).is_err());
        assert!(other.prepare(&root, Mode::Fresh).is_err());
        stage_hold(h(1), h(2), "send-payment").unwrap().prepare(&root, Mode::Fresh).unwrap().commit().unwrap();
    }
    #[test]
    fn case_delivery_needs_both_submit_and_payer_but_reconciliation_needs_neither() {
        use clap::Parser;
        let args = ["misaka", "palw", "source-payment", "--grant", "grant", "--journal", "directory"];
        assert!(crate::Cli::try_parse_from(args).is_ok());
        assert!(crate::Cli::try_parse_from(args.into_iter().chain(["--series"])).is_ok());
        assert!(crate::Cli::try_parse_from(args.into_iter().chain(["--series", "--submit"])).is_err());
        assert!(crate::Cli::try_parse_from(args.into_iter().chain(["--submit"])).is_err());
        assert!(crate::Cli::try_parse_from(args.into_iter().chain(["--payer-key-file", "file"])).is_err());
        assert!(crate::Cli::try_parse_from(args.into_iter().chain(["--submit", "--payer-key-file", "file"])).is_ok());
    }
    #[test]
    fn case_packet_roundtrip_preserves_mass_and_rejects_trailing_bytes() {
        let mut tx = Transaction::default();
        tx.finalize();
        tx.set_mass(123);
        let bytes = encode(&tx).unwrap();
        assert_eq!(decode(&bytes).unwrap().mass(), 123);
        assert!(decode(&(bytes + "00")).is_err());
    }
}
