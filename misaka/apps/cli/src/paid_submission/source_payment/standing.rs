//! One finite instruction from the original Case payer. Follow the native
//! order of first deliveries, then use the same single-unit signing outbox.
//! A saved grant pins a transaction, never a selected payment or a balance.
use super::*;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Unit {
    request: Hash64,
    unit: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    scope: Option<SourceScopeV2>,
    max_amount: u64,
    fee_input: Point,
    registration_input: Point,
    external_fee: u64,
    max_registration_fee: u64,
    max_metadata_fee: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Series {
    genesis: Hash64,
    assignment: Hash64,
    case: Hash64,
    result: Hash64,
    recipient: Hash64,
    schedule: Hash64,
    original: Point,
    initial: Point,
    initial_locked: u64,
    payer: Hash64,
    before_daa: u64,
    max_principal: u64,
    max_fees: u64,
    units: Vec<Unit>,
}

/// Emit the same schema as the bounded reader, without any signing
/// authorization. Amounts and clocks must remain exact JSON integers.
pub(crate) fn series_template(
    o: &Observation,
    c: &PaymentCandidate,
    scope: SourceScopeV2,
    plan: &CaseRelayPlan,
    registration_input: Point,
    max_registration_fee: u64,
) -> Option<serde_json::Value> {
    let s = o.status.as_ref().ok()?;
    let (fee_input, _, external_fee) = plan.payer_fee_coin().ok()?;
    let example = Series {
        genesis: o.genesis,
        assignment: s.assignment,
        case: s.case,
        result: o.query.result,
        recipient: c.recipient,
        schedule: s.schedule,
        original: s.original,
        initial: c.debit,
        initial_locked: c.input_amount,
        payer: kaspa_hashes::blake2b_512_address_payload(plan.payer_key()),
        before_daa: plan.terms().funding_admission_before_daa,
        max_principal: c.amount,
        max_fees: external_fee.checked_add(max_registration_fee)?,
        units: vec![Unit {
            request: o.query.request,
            unit: o.query.unit,
            scope: Some(scope),
            max_amount: c.amount,
            fee_input,
            registration_input,
            external_fee,
            max_registration_fee,
            max_metadata_fee: plan.terms().max_metadata_fee,
        }],
    };
    example.validate().ok()?;
    serde_json::to_value(example).ok()
}

fn invalid() -> CliError {
    error("Case series differs from the approved scope, original coins or finite limits")
}

// Requests can overlap. Scope comes from the first accepted duty, never
// from a request ID alone. Old series use one unqualified number space.
type UnitKey = (Option<(SourceScopeKindV2, [u8; 64])>, u64);
fn unit_key(scope: Option<SourceScopeV2>, unit: u64) -> UnitKey {
    (scope.map(|s| (s.kind, s.source.as_bytes())), unit)
}

impl Series {
    fn validate(&self) -> CliResult {
        let mut coins = std::collections::BTreeSet::new();
        let mut units = std::collections::BTreeSet::new();
        if self.units.is_empty()
            || self.before_daa == 0
            || self.before_daa == u64::MAX
            || [
                self.genesis,
                self.assignment,
                self.case,
                self.result,
                self.recipient,
                self.schedule,
                self.original.transaction_id,
                self.initial.transaction_id,
                self.payer,
            ]
            .contains(&Hash64::default())
            || (self.original.transaction_id == self.initial.transaction_id && self.original != self.initial)
            || self.initial_locked > MAX_SOMPI
            || self.initial_locked == 0
            || self.max_principal > MAX_SOMPI
            || self.max_fees > MAX_SOMPI
        {
            return Err(invalid());
        }
        let mut principal = self.max_principal;
        let mut fees = self.max_fees;
        let mut queries = std::collections::BTreeSet::new();
        for item in &self.units {
            if item.scope.is_some() != self.units[0].scope.is_some()
                || !units.insert(unit_key(item.scope, item.unit))
                || !queries.insert((item.request.as_bytes(), item.unit))
                || item.request == Hash64::default()
                || item.max_amount == 0
                || item.external_fee == 0
                || item.max_registration_fee == 0
                || item.max_metadata_fee == 0
                || item.max_metadata_fee > MAX_SOMPI
            {
                return Err(invalid());
            }
            for p in [item.fee_input, item.registration_input] {
                if p.transaction_id == Hash64::default()
                    || [self.original, self.initial].contains(&p)
                    || !coins.insert((p.transaction_id.as_bytes(), p.index))
                {
                    return Err(invalid());
                }
            }
            // The metadata charge is already part of the gross op14 fee.
            principal = principal.checked_sub(item.max_amount).ok_or_else(invalid)?;
            fees = fees.checked_sub(item.external_fee).and_then(|f| f.checked_sub(item.max_registration_fee)).ok_or_else(invalid)?;
        }
        Ok(())
    }

    fn item(&self, o: &Observation) -> Result<&Unit, CliError> {
        let s = o.status.as_ref().map_err(|_| held())?;
        let item = self.units.iter().find(|u| u.request == o.query.request && u.unit == o.query.unit).ok_or_else(invalid)?;
        if self.genesis != o.genesis
            || self.result != o.query.result
            || self.assignment != s.assignment
            || self.case != s.case
            || self.original != s.original
            || self.recipient != s.recipient
            || self.schedule != s.schedule
            || s.accounting().map_err(error)?.unit > item.max_amount
        {
            return Err(invalid());
        }
        Ok(item)
    }

    fn check_member(&self, o: &Observation, cursor: Point, g: &Grant) -> CliResult {
        let item = self.item(o)?;
        g.check(o)?;
        if !g.batch.is_empty()
            || g.scope != item.scope
            || g.debit != cursor
            || g.fee_input != item.fee_input
            || g.registration_input != item.registration_input
            || g.external_fee != item.external_fee
            || g.max_registration_fee != item.max_registration_fee
            || g.max_metadata_fee != item.max_metadata_fee
            || g.funding_admission_before_daa > self.before_daa
            || self.units.iter().any(|u| [u.fee_input, u.registration_input].contains(&g.debit))
        {
            return Err(invalid());
        }
        Ok(())
    }

    /// Only derive a new grant when the native discovery and all previously
    /// paid units agree on one current output in the very same publication.
    async fn derive(&self, node: &NodeView, o: &Observation, cursor: Point) -> Result<Option<Grant>, CliError> {
        let item = self.item(o)?;
        let s = o.status.as_ref().map_err(|_| held())?;
        let Charge::Unpaid { duty, response } = s.charge else { return Err(held()) };
        if s.current != Some(cursor) || s.close.now_daa >= self.before_daa {
            return Err(invalid());
        }
        for p in [cursor, item.fee_input, item.registration_input] {
            if inventory::held(self.genesis, p)? {
                return Err(error("Case input reserved; retain the original series and signed outbox"));
            }
        }
        wallet::ordinary_locks::check_local(node, &[cursor, item.fee_input, item.registration_input])?;
        wallet::ordinary_locks::check_node(node, None, [item.fee_input, item.registration_input]).await?;
        let client = &node.client;
        let params = &node.params;
        let Some(candidate) = receipt::history(selected_scoped_source_candidate(client, params, o).await)? else {
            return Ok(None);
        };
        let (c, scope) = candidate.ok_or_else(held)?;
        if item.scope.is_some_and(|expected| expected != scope) {
            return Err(invalid());
        }
        let Some(mut plan) = receipt::history(
            Box::pin(c.plan_pinned_payer_relay(client, params, o, item.external_fee, item.max_metadata_fee, item.fee_input)).await,
        )?
        else {
            return Ok(None);
        };
        if plan.terms().funding_admission_before_daa > self.before_daa {
            // Shorten only our spending consent. Never move service deadlines,
            // shorten custody or refresh this window on a restart.
            let window = CaseRelayWindow {
                registration_daa: s.close.now_daa,
                register_before_daa: plan.terms().register_before_daa.min(self.before_daa),
                funding_admission_before_daa: self.before_daa,
                custody_until_daa: plan.terms().custody_until_daa,
                max_metadata_fee: item.max_metadata_fee,
            };
            let Some(shorter) =
                receipt::history(Box::pin(c.pinned_payer_relay(client, params, o, window, item.fee_input, item.external_fee)).await)?
            else {
                return Ok(None);
            };
            plan = shorter;
        }
        if kaspa_hashes::blake2b_512_address_payload(plan.payer_key()) != self.payer {
            return Err(invalid());
        }
        plan.check_unregistered(client, o).await.map_err(error)?;
        let priced =
            plan.check_payer_registration_cost(client, params, o, item.max_registration_fee, Some(item.registration_input)).await;
        if receipt::history(priced)?.is_none() {
            return Ok(None);
        }
        let terms = plan.terms();
        let g = Grant {
            batch: Vec::new(),
            genesis: self.genesis,
            assignment: self.assignment,
            request: item.request,
            result: self.result,
            unit: item.unit,
            scope: item.scope,
            duty,
            response,
            debit: cursor,
            fee_input: item.fee_input,
            registration_input: item.registration_input,
            external_fee: item.external_fee,
            max_registration_fee: item.max_registration_fee,
            max_metadata_fee: item.max_metadata_fee,
            register_before_daa: terms.register_before_daa,
            funding_admission_before_daa: terms.funding_admission_before_daa,
            custody_until_daa: terms.custody_until_daa,
            spend_id: plan.spend().id(),
            terms_id: plan.signing_hashes().map_err(error)?.0,
        };
        self.check_member(o, cursor, &g)?;
        Ok(Some(g))
    }
}

// Only compare aggregate balances within one pinned selection. The unit
// price and receipt differ between queries. New duties may legitimately
// change the aggregates observed on a later pass.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Account {
    current: Point,
    locked: u64,
    paid: u64,
    reserved: u64,
    unpaid: u64,
    fee_remaining: u64,
}

#[derive(Default)]
struct Prefix {
    account: Option<Account>,
    previous: Option<Receipt>,
    publication: Option<(Hash64, Hash64, u64, u64)>,
    seen: std::collections::BTreeSet<UnitKey>,
}

impl Prefix {
    fn observe(&mut self, o: &Observation, scope: Option<SourceScopeV2>) -> CliResult {
        let s = o.status.as_ref().map_err(|_| held())?;
        self.accept((s.state_root, s.accepted_prefix, s.generation, s.import_epoch), unit_key(scope, o.query.unit))?;
        let account = Account {
            current: s.current.ok_or_else(held)?,
            locked: s.basis.ok_or_else(held)?.current_locked,
            paid: s.paid,
            reserved: s.reserved,
            unpaid: s.unpaid,
            fee_remaining: s.fee_remaining,
        };
        self.record(account, s.charge)
    }
    fn record(&mut self, account: Account, charge: Charge) -> CliResult {
        if self.account.is_some_and(|prior| prior != account) {
            return Err(held());
        }
        if let Charge::Paid { settlement, debit, .. } = charge {
            // Every consecutive op12 needs a distinct successor registration
            // accepted after the prior debit and before this accepting block.
            if self.previous.is_some_and(|prev| {
                debit != Point::new(prev.transaction, 1)
                    || settlement.accepting_block == prev.accepting_block
                    || settlement.accepted_blue_score <= prev.accepted_blue_score
                    || settlement.accepted_daa < prev.accepted_daa
            }) {
                return Err(held());
            }
            self.previous = Some(settlement);
        }
        self.account = Some(account);
        Ok(())
    }
    fn check_cursor(&self, cursor: Point, locked: u64, complete: bool) -> CliResult {
        if let Some(account) = self.account {
            // A later, unrelated debit cannot reopen an already completed
            // series. It also cannot supply a new cursor for a partial one.
            if account.current == cursor {
                if account.locked != locked {
                    return Err(held());
                }
            } else if !complete || account.locked >= locked || account.current.transaction_id == cursor.transaction_id {
                return Err(held());
            }
        }
        Ok(())
    }
    fn accept(&mut self, stamp: (Hash64, Hash64, u64, u64), unit: UnitKey) -> CliResult {
        if self.publication.is_some_and(|p| p != stamp) || !self.seen.insert(unit) {
            return Err(held());
        }
        self.publication = Some(stamp);
        Ok(())
    }
}

fn member_args(args: &Args, index: usize, submit: bool) -> Args {
    Args {
        series: false,
        grant: args.grant.clone(),
        journal: args.journal.join(format!("payment-{index}")),
        payer_key_file: if submit { args.payer_key_file.clone() } else { None },
        submit,
        follow_seconds: 0,
    }
}

fn record(index: usize) -> String {
    format!("unit-{index}")
}
const MAX_MEMBER: usize = 32 << 10;

fn member_hold(binding: Hash64, index: usize, g: &Grant) -> Result<RequiredHold, CliError> {
    stage_hold(binding, digest(&(binding, index, g))?, &record(index))
}

fn members(root: &Path, journal: Option<&Journal>, binding: Hash64, count: usize) -> Result<Vec<Grant>, CliError> {
    let mut grants = Vec::new();

    for i in 0..count {
        let name = record(i);
        let grant = match journal {
            Some(journal) => journal.inspect::<Grant>(&name, &binding, MAX_MEMBER)?,
            None => None,
        };
        if let Some(g) = grant {
            if i != grants.len() {
                return Err(held());
            }
            member_hold(binding, i, &g)?.verify(root).map_err(error)?;
            grants.push(g);
        } else {
            let key = stage_hold(binding, binding, &name)?.keys[0];
            if misaka_input_reservations::occupied(root, &key.as_bytes()).map_err(error)? {
                return Err(error("missing frozen Case grant; restore the original journal"));
            }
        }
    }
    Ok(grants)
}

fn freeze(root: &Path, journal: &Journal, binding: Hash64, index: usize, g: &Grant) -> CliResult {
    let name = record(index);
    let Step::Fresh(intent) = journal.begin::<Grant>(&name, &binding, MAX_MEMBER)? else { return Err(held()) };
    member_hold(binding, index, g)?.prepare(root, Mode::Fresh).and_then(|p| p.commit()).map_err(error)?;
    intent.complete(g)?;
    let saved = journal.inspect::<Grant>(&name, &binding, MAX_MEMBER)?.ok_or_else(held)?;
    if digest(&saved)? != digest(g)? {
        return Err(held());
    }
    Ok(())
}

fn continue_paid(payer: Hash64, before: u64, amount: u64, tx: &Transaction) -> Result<u64, CliError> {
    use kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_payload;
    let [paid, next, tail @ ..] = tx.outputs.as_slice() else { return Err(held()) };
    if tail.len() > 1
        || amount == 0
        || paid.value != amount
        || next.value == 0
        || next.value.checked_add(amount) != Some(before)
        || tx.outputs[1..].iter().any(|o| o.value == 0 || p2pkh_mldsa87_payload(&o.script_public_key) != Some(payer))
    {
        return Err(held());
    }
    Ok(next.value)
}

struct Progress {
    state: &'static str,
    paid: usize,
    spend: Option<Hash64>,
}

async fn tick(
    node: &NodeView,
    args: &Args,
    series: &Series,
    journal: Option<&Journal>,
    binding: Hash64,
    selected_parent: Hash64,
    pass: &mut Pass,
) -> Result<Progress, CliError> {
    let root = inventory::root()?;
    let saved = pass.record(members(&root, journal, binding, series.units.len()))?;
    let client = &node.client;
    let session = client.read_session();
    let epoch = checked_import(client, &node.params).await.map_err(error)?;
    let mut prefix = Prefix::default();
    let mut cursor = series.initial;
    let mut locked = series.initial_locked;
    let mut last = None;
    for (index, g) in saved.iter().enumerate() {
        let query = Query { selected_parent, request: g.request, result: g.result, unit: g.unit };
        let o = selected_source_accounting(client, g.genesis, query).await.map_err(error)?;
        if let Err(reason) = o.status {
            let state = pass.record(waiting(reason))?;
            if client.get_server_info().await.map_err(error)?.virtual_daa_score >= series.before_daa {
                return Err(error("Case series ended before the saved payment history could be confirmed"));
            }
            return Ok(Progress { state, paid: index, spend: Some(g.spend_id) });
        }
        pass.observe(&o);
        prefix.observe(&o, g.scope)?;
        if epoch.is_some_and(|e| o.status.as_ref().map_or(true, |s| s.import_epoch != e)) {
            return Err(held());
        }
        pass.record(series.check_member(&o, cursor, g))?;
        let paid = matches!(o.status.map_err(|_| held())?.charge, Charge::Paid { .. });
        // If a paid prefix disappeared, never use a later member's present
        // balance or an old ACK to repair it or send the successor.
        if !paid && index + 1 != saved.len() {
            let read = Read { node, session: session.clone(), epoch, report: o.clone() };
            read.current().await?;
            return Ok(Progress { state: "paymentNoLongerSelected", paid: index, spend: Some(g.spend_id) });
        }
        let unit_args = member_args(args, index, args.submit && !paid);
        let s = o.status.as_ref().map_err(|_| held())?;
        last = Some(g.spend_id);
        if !paid {
            if s.basis.ok_or_else(held)?.current_locked != locked {
                return Err(held());
            }
            let state = Box::pin(selected_step(node, g, &unit_args, Some((&o, &session)), pass)).await?;
            return Ok(Progress { state, paid: index, spend: last });
        }
        let read = Read { node, session: session.clone(), epoch, report: o.clone() };
        let Some(tx) = Box::pin(receipt::paid_carrier(&read, g, &unit_args.journal, args.submit, pass)).await? else {
            return Ok(Progress { state: "paymentHistoryUnavailable", paid: index, spend: last });
        };
        locked = continue_paid(series.payer, locked, s.unit_amount, &tx)?;
        cursor = Point::new(g.spend_id, 1);
    }
    let paid = saved.len();
    prefix.check_cursor(cursor, locked, paid == series.units.len())?;
    let next = if paid == series.units.len() {
        None
    } else {
        let q = NextQuery { selected_parent, result: series.result };
        match selected_next_source_payment(client, series.genesis, q).await.map_err(error)?.status {
            Ok(value) => value,
            Err(reason) => {
                let state = pass.record(waiting(reason))?;
                if client.get_server_info().await.map_err(error)?.virtual_daa_score >= series.before_daa {
                    return Err(error("Case series ended before the source history could be confirmed"));
                }
                return Ok(Progress { state, paid, spend: None });
            }
        }
    };
    if checked_import(client, &node.params).await.map_err(error)? != epoch
        || client.get_sink().await.map_err(error)?.sink != selected_parent
        || !client.same_read_session(&session)
    {
        return Err(held());
    }
    if paid == series.units.len() {
        return Ok(Progress { state: "selectedSeries", paid, spend: last });
    }
    let Some(o) = next else {
        let now = client.get_server_info().await.map_err(error)?.virtual_daa_score;
        if now >= series.before_daa {
            return Err(error("Case series cutoff reached without every approved delivery"));
        }
        return Ok(Progress { state: "awaitingFirstResponse", paid, spend: None });
    };
    pass.observe(&o);
    prefix.observe(&o, series.item(&o)?.scope)?;
    if o.query.selected_parent != selected_parent || epoch.is_some_and(|e| o.status.as_ref().map_or(true, |s| s.import_epoch != e)) {
        return Err(held());
    }
    if o.status.as_ref().map_err(|_| held())?.basis.ok_or_else(held)?.current_locked != locked {
        return Err(held());
    }
    let Some(g) = Box::pin(series.derive(node, &o, cursor)).await? else {
        let read = Read { node, session, epoch, report: o };
        read.current().await?;
        return Ok(Progress { state: "paymentHistoryUnavailable", paid, spend: None });
    };
    pass.record(g.preflight_unit())?;
    let spend = Some(g.spend_id);
    if !args.submit {
        return Ok(Progress { state: "nextUnitQuoted", paid, spend });
    }
    if selected_source_accounting(client, series.genesis, o.query).await.map_err(error)? != o || !client.same_read_session(&session) {
        return Err(held());
    }
    {
        let _writer = node.writer()?;
        pass.record(freeze(&root, journal.ok_or_else(held)?, binding, paid, &g))?;
    }
    let unit_args = member_args(args, paid, true);
    let state = Box::pin(selected_step(node, &g, &unit_args, Some((&o, &session)), pass)).await?;
    Ok(Progress { state, paid, spend })
}

pub(super) async fn run(ctx: &Ctx, args: Args) -> CliResult {
    let series: Series = signing_journal::read(Path::new(&args.grant), 64 << 10)?.ok_or_else(invalid)?;
    series.validate()?;
    let node = wallet::connect(ctx).await?;
    if !node.params.is_paid_devnet() || node.params.genesis.hash != series.genesis {
        return Err(invalid());
    }
    let binding = digest(&("case-series-v1", &series))?;
    let journal = if args.submit {
        Some(Journal::open(&args.journal, binding)?)
    } else {
        match args.journal.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            _ => Some(Journal::resume(&args.journal, binding)?),
        }
    };
    let _lock = if journal.is_some() {
        let file = File::open(&args.journal).map_err(error)?;
        file.try_lock().map_err(|_| error("Case series already in use"))?;
        Some(file)
    } else {
        None
    };
    let deadline = tokio::time::Instant::now() + Duration::from_secs(u64::from(args.follow_seconds));
    loop {
        let parent = node.client.get_sink().await.map_err(error)?.sink;
        let mut pass = Pass { parent: Some(parent), ..Pass::default() };
        let result = Box::pin(tick(&node, &args, &series, journal.as_ref(), binding, parent, &mut pass)).await;
        // A changed selection invalidates this entire pass. Always start
        // again with the original grant and consumed-stage markers.
        if pass.refresh(&node, result.is_err()).await? {
            println!("{}", serde_json::json!({"status":"selectionChanged","series":binding,"selectedPayments":null}));
            if tokio::time::Instant::now() >= deadline {
                return Err(held());
            }
        } else {
            let p = result?;
            let mut doc = serde_json::json!({"status":p.state,"series":binding,"selectedBlock":parent,"spendId":p.spend,
                "selectedPayments":p.paid,"approvedUnits":series.units.len()});
            if let Some(receipt) = pass.confirmed.filter(|r| Some(r.settlement.transaction) == p.spend) {
                doc["selectedReceipt"] = serde_json::json!(receipt);
            }
            println!("{doc}");
            if matches!(p.state, "selectedSeries" | "nextUnitQuoted") {
                break;
            }
        }
        if tokio::time::Instant::now() >= deadline {
            break;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
        if tokio::time::Instant::now() >= deadline {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn point(i: u64) -> Point {
        Point::new(Hash64::from_u64_word(i), 0)
    }
    fn series() -> Series {
        let h = Hash64::from_u64_word;
        let units = [0, 1]
            .map(|i| Unit {
                request: h(9),
                unit: i,
                scope: None,
                max_amount: 40,
                fee_input: point(10 + i * 2),
                registration_input: point(11 + i * 2),
                external_fee: 3,
                max_registration_fee: 5,
                max_metadata_fee: 4,
            })
            .into_iter()
            .collect();
        Series {
            genesis: h(1),
            assignment: h(2),
            case: h(3),
            result: h(4),
            recipient: h(5),
            schedule: h(6),
            original: point(7),
            initial: point(8),
            initial_locked: 100,
            payer: h(16),
            before_daa: 100,
            max_principal: 80,
            max_fees: 16,
            units,
        }
    }
    #[test]
    fn case_series_recomputes_every_continuation_without_counting_external_change() {
        use kaspa_consensus_core::{mldsa87_primitives::p2pkh_mldsa87_spk, tx::TransactionOutput};
        let s = series();
        let output = |amount, p: Hash64| TransactionOutput::new(amount, p2pkh_mldsa87_spk(&p.as_bytes()));
        let mut tx = Transaction::default();
        tx.outputs = vec![output(40, s.recipient), output(60, s.payer), output(11, s.payer)];
        let remaining = continue_paid(s.payer, 100, 40, &tx).unwrap();
        assert_eq!(remaining, 60);
        assert!(continue_paid(s.payer, 111, 40, &tx).is_err());
        tx.outputs[1] = output(20, s.payer);
        assert_eq!(continue_paid(s.payer, remaining, 40, &tx).unwrap(), 20);
        tx.outputs[1] = output(20, s.recipient);
        assert!(continue_paid(s.payer, remaining, 40, &tx).is_err());
    }
    #[test]
    fn series_holds_disconnected_or_reordered_debits_and_only_allows_later_payments_after_completion() {
        let h = Hash64::from_u64_word;
        let at = |n: u64| Receipt {
            digest: h(n),
            transaction: h(n),
            accepting_block: h(n + 10),
            accepted_daa: 40,
            accepted_blue_score: n,
            tx_ordinal: 1,
            event_ordinal: 0,
        };
        let paid = |n: u64, debit| Charge::Paid { duty: at(1), response: at(2), settlement: at(n), debit, output: point(n) };
        let live = Account { current: Point::new(h(6), 1), locked: 20, paid: 80, reserved: 1, unpaid: 4, fee_remaining: 10 };
        let first = Point::new(h(4), 1);
        let mut prefix = Prefix::default();
        prefix.record(live, paid(4, point(9))).unwrap();
        assert!(prefix.record(live, paid(3, first)).is_err());
        assert!(prefix.record(live, paid(6, Point::new(h(4), 2))).is_err());
        assert!(prefix.record(Account { paid: 79, ..live }, paid(6, first)).is_err());
        assert!(prefix.check_cursor(first, 60, false).is_err());
        prefix.check_cursor(first, 60, true).unwrap();
        assert!(prefix.check_cursor(first, 20, true).is_err());
        prefix.record(live, paid(6, first)).unwrap();
        prefix.check_cursor(live.current, 20, false).unwrap();
        assert!(prefix.check_cursor(live.current, 21, true).is_err());
        let mut resumed = Prefix::default();
        resumed.record(Account { reserved: 2, ..live }, paid(4, point(9))).unwrap();
    }
    #[test]
    fn case_series_caps_cover_every_unit_and_the_gross_registration_fee_once() {
        let mut s = series();
        s.validate().unwrap();
        let mut wire = serde_json::to_value(&s).unwrap();
        let restored: Series = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(digest(&s).unwrap(), digest(&restored).unwrap());
        wire["units"][0]["extra"] = serde_json::json!(true);
        assert!(serde_json::from_value::<Series>(wire).is_err());
        s.max_fees -= 1;
        assert!(s.validate().is_err());
        s.max_fees += 1;
        s.max_principal -= 1;
        assert!(s.validate().is_err());
        s.max_principal = 90;
        s.units[1].max_amount = u64::MAX;
        assert!(s.validate().is_err());
        s = series();
        s.units[1].max_metadata_fee = u64::MAX;
        assert!(s.validate().is_err());
    }

    #[test]
    fn case_series_separates_distinct_sources_but_never_uses_an_overlapping_range_twice() {
        let mut s = series();
        let h = Hash64::from_u64_word;
        let legacy = serde_json::to_value(&s).unwrap();
        assert!(legacy["units"][0].get("scope").is_none());
        let a = SourceScopeV2 { kind: SourceScopeKindV2::Input, source: h(23) };
        let b = SourceScopeV2 { kind: SourceScopeKindV2::ArtifactInventory, ..a };
        s.units[0].scope = Some(a);
        assert!(s.validate().is_err()); // no mixed legacy and scoped grant
        s.units[1].unit = 0;
        s.units[1].scope = Some(b);
        assert!(s.validate().is_err()); // one query cannot select two sources
        s.units[1].request = h(22);
        s.validate().unwrap();
        let saved: Series = serde_json::from_value(serde_json::to_value(&s).unwrap()).unwrap();
        assert_eq!(digest(&saved).unwrap(), digest(&s).unwrap());
        let mut prefix = Prefix::default();
        let stamp = (h(1), h(2), 3, 4);
        prefix.accept(stamp, unit_key(Some(a), 0)).unwrap();
        prefix.accept(stamp, unit_key(Some(b), 0)).unwrap();
        assert!(prefix.accept(stamp, unit_key(Some(a), 0)).is_err());
        s.units[1].scope = Some(a);
        assert!(s.validate().is_err());
        s.units[1].scope = Some(SourceScopeV2 { source: h(24), ..a });
        s.validate().unwrap();
    }

    #[test]
    fn case_series_rejects_overlapping_requests_and_any_shared_external_coin() {
        let mut s = series();
        s.units[1].request = Hash64::from_u64_word(19);
        s.units[1].unit = 0;
        assert!(s.validate().is_err());
        s.units[1].unit = 1;
        for p in [s.original, s.initial, s.units[0].fee_input, s.units[0].registration_input, s.units[1].fee_input] {
            s.units[1].registration_input = p;
            assert!(s.validate().is_err());
        }
    }

    #[test]
    fn case_series_prefix_requires_distinct_first_units_on_one_virtual_generation_and_import() {
        let h = Hash64::from_u64_word;
        let mut prefix = Prefix::default();
        let stamp = (h(1), h(2), 3, 4);
        prefix.accept(stamp, unit_key(None, 7)).unwrap();
        assert!(prefix.accept(stamp, unit_key(None, 7)).is_err());
        for changed in [(h(9), h(2), 3, 4), (h(1), h(9), 3, 4), (h(1), h(2), 5, 4), (h(1), h(2), 3, 5)] {
            assert!(prefix.accept(changed, unit_key(None, 8)).is_err());
        }
        prefix.accept(stamp, unit_key(None, 8)).unwrap();
    }

    #[test]
    fn case_series_reopens_the_frozen_window_and_refuses_an_outbox_rollback() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("book");
        let dir = tmp.path().join("journal");
        let s = series();
        let binding = digest(&s).unwrap();
        let journal = Journal::open(&dir, binding).unwrap();
        let h = Hash64::from_u64_word;
        let receipt = |n| Receipt {
            digest: h(n),
            accepting_block: h(8),
            transaction: h(n),
            accepted_daa: 5,
            accepted_blue_score: 6,
            tx_ordinal: n as u32,
            event_ordinal: 0,
        };
        let mut g = Grant {
            batch: Vec::new(),
            genesis: s.genesis,
            assignment: s.assignment,
            request: h(9),
            result: s.result,
            unit: 0,
            scope: None,
            duty: receipt(1),
            response: receipt(2),
            debit: s.initial,
            fee_input: point(10),
            registration_input: point(11),
            external_fee: 3,
            max_registration_fee: 5,
            max_metadata_fee: 4,
            register_before_daa: 60,
            funding_admission_before_daa: 90,
            custody_until_daa: 120,
            spend_id: h(21),
            terms_id: h(22),
        };
        assert!(serde_json::to_value(&g).unwrap().get("scope").is_none());
        let legacy = digest(&("case-payment-v2", g.genesis, g.assignment, g.result, g.unit)).unwrap();
        assert_eq!(g.operation().unwrap(), legacy);
        let scope = SourceScopeV2 { kind: SourceScopeKindV2::Input, source: h(33) };
        g.scope = Some(scope);
        let fees = CasePaymentFees {
            external: 3,
            registration: 5,
            metadata: g.max_metadata_fee.min(5),
            registration_by_payer: true,
            external_by_payer: true,
        };
        g.match_scoped_receipt((scope, fees)).unwrap();
        for changed in [
            CasePaymentFees { external: 2, ..fees },
            CasePaymentFees { external: 4, ..fees },
            CasePaymentFees { registration: 6, ..fees },
            CasePaymentFees { metadata: g.max_metadata_fee + 1, ..fees },
            CasePaymentFees { registration_by_payer: false, ..fees },
            CasePaymentFees { external_by_payer: false, ..fees },
        ] {
            assert!(g.match_scoped_receipt((scope, changed)).is_err());
        }
        assert!(g.match_scoped_receipt((SourceScopeV2 { source: h(34), ..scope }, fees)).is_err());
        let first = g.operation().unwrap();
        {
            let line = |unit, response| CasePaymentLine { unit, response, amount: 10, carrier: h(44), ordered_carrier_index: None };
            let before = digest(&g).unwrap();
            assert!(serde_json::to_value(&g).unwrap().get("batch").is_none());
            g.batch = vec![line(g.unit, g.response), line(g.unit + 1, receipt(5))];
            let directory = tempfile::tempdir().unwrap();
            let journal = directory.path().join("journal");
            std::fs::create_dir(&journal).unwrap();
            let batch = g.hold(&journal, digest(&g).unwrap()).unwrap();
            assert_eq!(batch.keys.len(), 5);
            let root = directory.path().join("book");
            batch.prepare(&root, Mode::Fresh).unwrap().commit().unwrap();
            let (_, op) = g.operations().unwrap()[1];
            assert!(scope::preflight(&root, g.genesis, op, op).is_err());
            g.batch.swap(0, 1);
            assert!(g.operations().is_err());
            g.batch.clear();
            assert_eq!(digest(&g).unwrap(), before);
        }
        assert_ne!(first, legacy);
        g.request = h(10);
        assert_eq!(g.operation().unwrap(), first);
        g.scope = None;
        g.request = h(9);
        freeze(&root, &journal, binding, 0, &g).unwrap();
        let again = Journal::resume(&dir, binding).unwrap();
        let saved = members(&root, Some(&again), binding, 2).unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].register_before_daa, 60);
        g.register_before_daa = 61;
        assert!(freeze(&root, &again, binding, 0, &g).is_err());
        let rolled = Journal::open(&tmp.path().join("lost"), binding).unwrap();
        assert!(members(&root, Some(&rolled), binding, 2).is_err());
        assert!(members(&root, None, binding, 2).is_err());
        assert!(freeze(&root, &rolled, binding, 0, &g).is_err());
    }
}
