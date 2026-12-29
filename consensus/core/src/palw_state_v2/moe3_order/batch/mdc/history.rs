//! A historical activation must name one complete selected parent. There is
//! no RPC, transaction flag or fallback to a fresh-genesis opening. The parent and
//! digest are journalled. The immutable opening must also ship to pruned readers.
use super::*;
mod debt;
pub(in crate::palw_state_v2) mod edge;
pub mod input;
pub(super) mod replay;
use crate::palw_model_market_v1::moe3::mdc24::{
    WINDOW,
    opening::{BASE_30_DAYS, Opening, PriorSource, PriorStatus},
};
use std::sync::OnceLock;

const CUT: &[u8] = b"MOE3/mdc24/cut/v1";
const PAID: &[u8] = b"MOE3/mdc24/prior-paid/v2/";
type Anchor = (Hash64, Hash64, Hash64); // approved digest, selected parent, state root
type Paid = (u64, Hash64, bool, u64); // elapsed RateClock, claim, MOE2, cumulative prior payments
type Checked<T> = Result<T, PalwStateV2Error>;
const BAD: PalwStateV2Error = DeltaMismatch("MDC selected issuance history mismatch");

// A future integration supplies the authenticated replay export and its
// independently approved digest in the consensus identity. No public default.
struct Approved {
    manifest: Manifest<'static>,
    digest: Hash64,
    book: OnceLock<Option<Book>>,
}
static APPROVED: &[Approved] = &[];
#[derive(Clone, Copy, borsh::BorshSerialize)]
struct Manifest<'a> {
    network: Hash64,
    parent: Hash64,
    parent_root: Hash64,
    profile: Profile,
    opening: Opening,
    rows: &'a [PriorSource],
    // Issued identities before the moving windows, with gross sum pinned in opening.
    retired: &'a [(Source, u64)],
}
impl Manifest<'_> {
    fn digest(&self) -> Checked<Hash64> {
        let mut digest = blake2b_simd::Params::new().hash_length(64).key(b"MISAKA/mdc24/selected-history/v3").to_state();
        // The same source records under the old 30-day policy cannot authorize this cut.
        let cap = self.profile.mdc.ok_or(BAD)?.budget().window_cap().map_err(|_| BAD)?;
        borsh::to_writer(&mut digest, &(WINDOW, cap, self)).map_err(|_| BAD)?;
        Ok(Hash64::from_bytes(*digest.finalize().as_array()))
    }
}

// Exact suffix sums over the immutable input. The pre-cut seven-day archive
// and the full set of predecessor debts are not replayed per block.
#[derive(Default)]
struct Suffix(BTreeMap<u64, u64>);
impl Suffix {
    fn insert(&mut self, cut: u64, at: u64, amount: u64) -> Checked<()> {
        let age = cut.checked_sub(at).ok_or(BAD)?;
        if age < WINDOW {
            let v = self.0.entry(WINDOW - age).or_default();
            *v = v.checked_add(amount).ok_or(BAD)?;
        }
        Ok(())
    }
    fn seal(&mut self) -> Checked<()> {
        let mut total = 0u64;
        for x in self.0.values_mut().rev() {
            total = total.checked_add(*x).ok_or(BAD)?;
            *x = total;
        }
        Ok(())
    }
    fn at(&self, now: u64) -> u64 {
        self.0.range((std::ops::Bound::Excluded(now), std::ops::Bound::Unbounded)).next().map_or(0, |(_, x)| *x)
    }
}

struct Book {
    network: Hash64,
    parent: Hash64,
    parent_root: Hash64,
    profile: Profile,
    digest: Hash64,
    trial: Trial,
    opening: Opening,
    // Derived once from retained rows, never serialized as a new pin.
    last_prior_event_ms: u64,
    prior: BTreeMap<Hash64, PriorSource>,
    deadlines: debt::Deadlines,
    prior_issues: BTreeMap<Hash64, (Source, u64)>,
    ids: BTreeSet<Hash64>,
    works: BTreeSet<Hash64>,
    tickets: BTreeSet<Hash64>,
    reserved: Suffix,
    issued: Suffix,
}
impl Book {
    fn authenticate(m: Manifest<'_>, expected: Hash64) -> Checked<Self> {
        let trial = m.profile.mdc.ok_or(BAD)?;
        if m.network == Hash64::default()
            || expected == Hash64::default()
            || !trial.rolling()
            || !m.profile.valid()
            || m.profile.budget_with_history(m.profile.max_orders.into(), true).is_none()
            || trial.base_30_days != BASE_30_DAYS
            || m.digest()? != expected
            || m.parent == Hash64::default()
            || m.parent_root == Hash64::default()
        {
            return Err(BAD);
        }
        let profile = Budget { max_records: m.opening.sources.max(1), ..trial.budget() };
        Ledger::from_selected_history(profile, m.opening, m.rows).map_err(|_| BAD)?;
        let mut book = Self {
            network: m.network,
            parent: m.parent,
            parent_root: m.parent_root,
            profile: m.profile,
            digest: expected,
            trial,
            opening: m.opening,
            last_prior_event_ms: 0,
            prior: BTreeMap::new(),
            deadlines: debt::Deadlines::default(),
            prior_issues: BTreeMap::new(),
            ids: BTreeSet::new(),
            works: BTreeSet::new(),
            tickets: BTreeSet::new(),
            reserved: Suffix::default(),
            issued: Suffix::default(),
        };
        for source in m.rows.iter().map(|r| r.source).chain(m.retired.iter().map(|r| r.0)) {
            // A zero-filled gap in either replay can balance the opening but
            // prevent the real owner from collecting a pending obligation.
            if [source.id, source.work, source.ticket, source.recipient].contains(&Hash64::default())
                || !book.ids.insert(source.id)
                || !book.works.insert(source.work)
                || !book.tickets.insert(source.ticket)
            {
                return Err(BAD);
            }
        }
        let mut older = 0u64;
        for &(source, amount) in m.retired {
            if amount == 0 {
                return Err(BAD);
            }
            older = older.checked_add(amount).ok_or(BAD)?;
            book.prior_issues.insert(source.id, (source, amount));
        }
        if older != m.opening.issued_before_window {
            return Err(BAD);
        }
        for &r in m.rows {
            book.last_prior_event_ms = book.last_prior_event_ms.max(r.reserved_ms);
            book.reserved.insert(m.opening.cut_ms, r.reserved_ms, r.amount)?;
            match r.status {
                PriorStatus::Issued { at_ms } => {
                    book.last_prior_event_ms = book.last_prior_event_ms.max(at_ms);
                    book.issued.insert(m.opening.cut_ms, at_ms, r.amount)?;
                    book.prior_issues.insert(r.source.id, (r.source, r.amount));
                }
                PriorStatus::Pending { deadline_ms } => {
                    book.deadlines.insert(deadline_ms.checked_sub(m.opening.cut_ms).ok_or(BAD)?, r.source.id, r.amount);
                    book.prior.insert(r.source.id, r);
                }
                PriorStatus::Forfeited => {}
            }
        }
        book.deadlines.seal(book.opening.outstanding)?;
        book.reserved.seal()?;
        book.issued.seal()?;
        Ok(book)
    }
    fn opening_id(&self, network: Hash64, parent: Hash64, root: Hash64, at: u64) -> Checked<Hash64> {
        if (network, parent, root, at) != (self.network, self.parent, self.parent_root, self.profile.activation_daa) {
            return Err(BAD);
        }
        Ok(self.digest)
    }

    fn check_previous(&self, r: &PalwKernelRouteStateV1, claim: Hash64, receipt: &AwardReceipt) -> Checked<()> {
        let src = source(receipt)?;
        let (stored, amount) = self.prior_issues.get(&src.id).ok_or(BAD)?;
        let actual = crate::palw_state_v2::moe3_award::minimal_review::issued(r, claim, receipt).map_err(DeltaMismatch)?;
        if *stored != src || *amount != actual {
            return Err(BAD);
        }
        Ok(())
    }
    // The native award paths exclude one another even for legacy claims
    // without GC2 Original rows. Recheck that exclusion at the cut and on
    // import, after the original one-use budget rows may have retired.
    fn check_moe2(&self, s: &PalwChainStateV2) -> Checked<()> {
        let r = route(s)?;
        for (claim, receipt) in &s.private_moe2_exec_settlements {
            let (src, amount) = if receipt.position.point.daa_score < self.profile.activation_daa {
                *self.prior_issues.get(claim).ok_or(BAD)?
            } else {
                let prior = self.prior.get(claim).ok_or(BAD)?;
                if !r.aux_row::<Paid>(TABLE, &index(PAID, *claim)).is_some_and(|(_, id, old, _)| old && id == *claim) {
                    return Err(BAD);
                }
                (prior.source, prior.amount)
            };
            if receipt.reservation != src.ticket
                || receipt.total_reward() != Some(amount)
                || s.private_moe2_work_claim(&src.work) != Some(claim)
                || r.aux.contains_key(&(TABLE, row(b'r', claim.as_byte_slice())))
                || s.moe3_work_consumed(src.work)
                || s.moe3_consumed_slot(src.ticket)?.is_some()
            {
                return Err(BAD);
            }
        }
        if s.private_moe2_attempt_uses.keys().any(|attempt| s.moe3_attempt_consumed(attempt)) {
            return Err(BAD);
        }
        // A journal entry without a native payment must not release a debt.
        for (key, raw) in rows(r, PAID) {
            let (_, claim, moe2, _): Paid = borsh::from_slice(raw).map_err(|_| BAD)?;
            if moe2
                && (key != claim.as_byte_slice()
                    || s.private_moe2_exec_settlement(&claim).is_none_or(|r| r.position.point.daa_score < self.profile.activation_daa))
            {
                return Err(BAD);
            }
        }
        Ok(())
    }
    // The offline audit and the activation fold check the same retained
    // awards. Older source times and omitted ordinary subsidies cannot be
    // recovered from a single state and still require selected replay.
    fn check_native_parent(&self, parent: &PalwChainStateV2) -> Checked<()> {
        let r = route(parent)?;
        // The cut is the first new carrier. No predecessor may reserve or
        // issue in the gap between it and the last selected old carrier.
        // Pending deadlines may be later. Equal timestamps are legitimate.
        if let Some(at) = parent.selected_rate_clock_ms().map_err(|_| BAD)? {
            if !(self.last_prior_event_ms..=self.opening.cut_ms).contains(&at) {
                return Err(BAD);
            }
        }
        for (key, raw) in rows(r, b"MOE3r") {
            let claim = Hash64::from_bytes(key.try_into().map_err(|_| BAD)?);
            let receipt: AwardReceipt = borsh::from_slice(raw).map_err(|_| BAD)?;
            self.check_previous(r, claim, &receipt)?;
        }
        self.check_moe2(parent)
    }
    fn anchor(&self) -> Anchor {
        (self.digest, self.parent, self.parent_root)
    }
    fn check_anchor(&self, parent: Hash64, root: Hash64, p: Profile, origin: u64) -> Checked<()> {
        if (parent, root, p, origin) != (self.parent, self.parent_root, self.profile, self.opening.cut_ms) {
            return Err(BAD);
        }
        Ok(())
    }
    // A clock is valid only in the network, profile and elapsed-time domain
    // pinned at activation. Recheck on quote and debit, including after reorg.
    fn checked_clock(&self, r: &PalwKernelRouteStateV1) -> Checked<u64> {
        let (start, time, p): Clock = r.aux_row(TABLE, CLOCK).ok_or(BAD)?;
        if r.header.policy.network_domain != self.network.as_bytes()
            || r.aux_row(TABLE, CUT) != Some(self.anchor())
            || p != self.profile
            || start != self.opening.cut_ms
        {
            return Err(BAD);
        }
        time.checked_sub(start).ok_or(BAD)
    }
    // advance_at caps each market step. The market clock may lag the
    // selected carrier but can never run ahead and prematurely retire debt.
    fn check_selected_clock(&self, state: &PalwChainStateV2, r: &PalwKernelRouteStateV1) -> Checked<()> {
        let elapsed = self.checked_clock(r)?;
        let selected = state.selected_rate_clock_ms().map_err(|_| BAD)?.ok_or(BAD)?;
        if selected.checked_sub(self.opening.cut_ms).is_none_or(|limit| elapsed > limit) {
            return Err(BAD);
        }
        Ok(())
    }
    fn view(&self, r: &PalwKernelRouteStateV1, now: u64, current: View) -> Checked<View> {
        let (due, paid, recent) = self.deadlines.balances(r, now)?;
        let paid = self.opening.issued_total.checked_add(paid).ok_or(BAD)?;
        let window = self.issued.at(now).checked_add(recent).ok_or(BAD)?;
        current.with_predecessor(self.trial.budget(), due, paid, self.reserved.at(now), window).map_err(|_| BAD)
    }
    fn debit(
        &self,
        b: &mut TransitionBuilder<'_>,
        now: u64,
        current: View,
        source: Source,
        amount: u64,
        claim: Hash64,
        moe2: bool,
    ) -> Checked<bool> {
        let r = route(&b.state)?;
        let combined = self.view(r, now, current)?;
        if let Some(prior) = self.prior.get(&source.id) {
            let PriorStatus::Pending { deadline_ms } = prior.status else { return Err(BAD) };
            let key = index(PAID, source.id);
            let cap = self.trial.budget().window_cap().map_err(|_| BAD)?;
            if r.aux.contains_key(&(TABLE, key.clone()))
                || source != prior.source
                || amount != prior.amount
                || now > deadline_ms.checked_sub(self.opening.cut_ms).ok_or(BAD)?
                || combined.windows().1.checked_add(amount).is_none_or(|x| x > cap)
            {
                return Err(BAD);
            }
            self.deadlines.pay(b, now, deadline_ms.checked_sub(self.opening.cut_ms).ok_or(BAD)?, source.id, amount, claim, moe2)?;
            return Ok(true);
        }
        if moe2
            || self.ids.contains(&source.id)
            || self.works.contains(&source.work)
            || self.tickets.contains(&source.ticket)
            || amount > combined.available()
        {
            return Err(BAD);
        }
        Ok(false)
    }
}

// The compiled binary may support several independent public histories.
// Each digest, authentication cache and liability set belongs to one domain.
fn unique_pin<T>(pins: &[T], network: Hash64, domain: impl Fn(&T) -> Hash64) -> Checked<Option<&T>> {
    let mut rows = pins.iter().filter(|row| domain(row) == network);
    let pin = rows.next();
    if rows.next().is_some() { return Err(BAD); }
    Ok(pin)
}

fn approved(network: Hash64) -> Checked<Option<&'static Book>> {
    lookup(APPROVED, network)
}

fn lookup(pins: &[Approved], network: Hash64) -> Checked<Option<&Book>> {
    let Some(pin) = unique_pin(pins, network, |p| p.manifest.network)? else { return Ok(None) };
    let m = pin.manifest;
    if m.profile.mdc != Some(Trial::MAINNET_V4) { return Err(BAD); }
    pin.book.get_or_init(|| Book::authenticate(m, pin.digest).ok()).as_ref().map(Some).ok_or(BAD)
}

fn selected_pin(state: &PalwChainStateV2) -> Checked<Option<&'static Book>> {
    let Some(route) = &state.kernel_route else { return Ok(None) };
    for_route(route)
}
/// No config flag or submitted replay can replace a reviewed release pin.
pub(crate) fn approved_opening(network: Hash64, parent: Hash64, root: Hash64, at: u64) -> Checked<Hash64> {
    approved(network)?.ok_or(BAD)?.opening_id(network, parent, root, at)
}

pub(crate) fn check_adoption_parent(parent: &PalwChainStateV2, at: u64) -> Checked<()> {
    let book = selected_pin(parent)?.ok_or(BAD)?;
    let r = route(parent)?;
    let point = parent.last_point().ok_or(BAD)?;
    if r.header.policy.network_domain != book.network.as_bytes() || point.daa_score >= at {
        return Err(BAD);
    }
    book.opening_id(book.network, point.block, parent.state_root(), at)?;
    check_pre_cut(r)?;
    book.check_native_parent(parent)
}

pub(crate) fn migration(network: Hash64, profile: Profile) -> Checked<bool> {
    let Some(book) = approved(network)? else { return Ok(false) };
    if profile != book.profile {
        return Err(BAD);
    }
    Ok(true)
}
fn for_route(r: &PalwKernelRouteStateV1) -> Checked<Option<&'static Book>> {
    let approved = approved(Hash64::from_bytes(r.header.policy.network_domain))?;
    if approved.is_none() && rows(r, b"MOE3/mdc24/").next().is_some() {
        return Err(BAD);
    }
    Ok(approved)
}

pub(super) fn migrated(r: &PalwKernelRouteStateV1, trial: Trial) -> Checked<bool> {
    let Some(book) = for_route(r)? else { return Ok(false) };
    if trial != book.trial || r.aux_row::<Anchor>(TABLE, CUT) != Some(book.anchor()) {
        return Err(BAD);
    }
    Ok(true)
}

pub(super) fn scan<R: io::Read>(key: &[u8], f: &mut NativeWireReaderV1<R>) -> Option<io::Result<NativeWireShapeV1>> {
    if key == CUT {
        Some(Anchor::scan_native_wire_v1(f))
    } else if key.strip_prefix(PAID).is_some_and(|k| k.len() == 64) {
        Some(Paid::scan_native_wire_v1(f))
    } else {
        debt::scan(key, f)
    }
}

fn check_pre_cut(r: &PalwKernelRouteStateV1) -> Checked<()> {
    if r.aux.contains_key(&(TABLE, CLOCK.to_vec()))
        || rows(r, b"MOE3/mdc24/").next().is_some()
        || rolling::present(r)
        || rows(r, PENDING).next().is_some()
        || rows(r, EVENTS).next().is_some()
    {
        return Err(BAD);
    }
    Ok(())
}

pub(in crate::palw_state_v2) fn begin(
    b: &mut TransitionBuilder<'_>,
    parent: &PalwChainStateV2,
    point: &PalwBlockContextV2,
) -> Checked<()> {
    let Some(book) = selected_pin(parent)?.or(selected_pin(&b.state)?) else { return Ok(()) };
    if point.daa_score < book.profile.activation_daa {
        return Ok(());
    }
    let predecessor = parent.kernel_route.as_ref().filter(|r| r.header.policy.network_domain == book.network.as_bytes());
    let selected = b.state.kernel_route.as_ref().filter(|r| r.header.policy.network_domain == book.network.as_bytes());
    let r = match (predecessor, selected) {
        (None, None) => return Ok(()),
        (Some(r), Some(_)) => r,
        _ => return Err(BAD),
    };
    let p = b.extras.batch_auction.ok_or(BAD)?;
    if !b.extras.private_common_admission || p != book.profile {
        return Err(BAD);
    }
    let prev = parent.last_point().ok_or(BAD)?;
    if prev.daa_score >= book.profile.activation_daa {
        return book.check_selected_clock(parent, r);
    }
    check_pre_cut(r)?;
    let time = b.extras.exec_carrier.as_ref().and_then(|c| c.as_ref().ok()).ok_or(BAD)?.inclusion_window().rate_clock_ms;
    let root = b.native_reservation.state_root_v2(parent).map_err(PalwStateV2Error::NativeResource)?;
    book.check_anchor(prev.block, root, p, time)?;
    book.check_native_parent(parent)?;
    b.write_kernel_row_encoded_v1(TABLE, CUT, Some(&book.anchor()))
}

pub(super) fn view(r: &PalwKernelRouteStateV1, trial: Trial, now: u64, current: View) -> Checked<View> {
    let Some(book) = for_route(r)? else { return Ok(current) };
    if trial != book.trial || book.checked_clock(r)? != now {
        return Err(BAD);
    }
    book.view(r, now, current)
}

pub(super) fn debit(
    b: &mut TransitionBuilder<'_>,
    trial: Trial,
    now: u64,
    source: Source,
    amount: u64,
    claim: Hash64,
    moe2: bool,
) -> Checked<bool> {
    let r = route(&b.state)?;
    let Some(book) = for_route(r)? else { return Ok(false) };
    if trial != book.trial || book.checked_clock(r)? != now {
        return Err(BAD);
    }
    let current = View::from(&rolling::load(r, trial, now)?.1);
    book.debit(b, now, current, source, amount, claim, moe2)
}

pub(in crate::palw_state_v2) fn old_award(
    b: &mut TransitionBuilder<'_>,
    claim: Hash64,
    work: Hash64,
    ticket: Hash64,
    miner: PalwBondKeyV2,
    amount: u64,
) -> Checked<()> {
    let Some(t) = b.extras.batch_auction.and_then(|p| p.mdc) else { return Ok(()) };
    if for_route(route(&b.state)?)?.is_none() {
        return Ok(());
    }
    let source = Source { id: claim, work, ticket, recipient: recipient(&miner)? };
    let now = b.state.batch_elapsed_ms()?.ok_or(BAD)?;
    if !debit(b, t, now, source, amount, claim, true)? {
        return Err(BAD);
    }
    Ok(())
}

pub(super) fn restore(r: &PalwKernelRouteStateV1, clock: Option<Clock>) -> Checked<()> {
    // No migrated chain accepted the earlier unindexed draft. Do not
    // silently reinterpret or drop such a row when the profile is absent.
    if rows(r, b"MOE3/mdc24/prior-paid/v1/").next().is_some() {
        return Err(BAD);
    }
    let marked = r.aux.contains_key(&(TABLE, CUT.to_vec()));
    let Some(book) = for_route(r)? else { return Ok(()) };
    let Some((start, current, p)) = clock else {
        return if marked || debt::present(r) || rolling::credits::present(r) { Err(BAD) } else { Ok(()) };
    };
    restore_book(r, book, start, current, p)
}
fn restore_book(r: &PalwKernelRouteStateV1, book: &Book, start: u64, current: u64, p: Profile) -> Checked<()> {
    let (digest, parent, root): Anchor = r.aux_row(TABLE, CUT).ok_or(BAD)?;
    if digest != book.digest || r.header.policy.network_domain != book.network.as_bytes() {
        return Err(BAD);
    }
    book.check_anchor(parent, root, p, start)?;
    let now = current.checked_sub(start).ok_or(BAD)?;
    debt::audit(book, r, now)?;
    let current = View::from(&rolling::load(r, book.trial, now)?.1);
    book.view(r, now, current)?;
    // No award may be dropped from the opening, fresh splits or old debt journal.
    for (key, raw) in rows(r, b"MOE3r") {
        let claim = Hash64::from_bytes(key.try_into().map_err(|_| BAD)?);
        let receipt: AwardReceipt = borsh::from_slice(raw).map_err(|_| BAD)?;
        let src = source(&receipt)?;
        let fresh = rolling::owned(r, src.id);
        let paid = r.aux_row::<Paid>(TABLE, &index(PAID, src.id));
        if book.prior.contains_key(&src.id) {
            if fresh || !paid.is_some_and(|(_, id, old, _)| !old && id == claim) {
                return Err(BAD);
            }
        } else if book.ids.contains(&src.id) {
            book.check_previous(r, claim, &receipt)?;
            if fresh || paid.is_some() {
                return Err(BAD);
            }
        } else if !fresh || paid.is_some() || book.tickets.contains(&src.ticket) || book.works.contains(&src.work) {
            return Err(BAD);
        }
    }
    for (key, raw) in rows(r, PAID) {
        let id = Hash64::from_bytes(key.try_into().map_err(|_| BAD)?);
        let prior = book.prior.get(&id).ok_or(BAD)?;
        let (_, claim, moe2, _): Paid = borsh::from_slice(raw).map_err(|_| BAD)?;
        if moe2 {
            if claim != id {
                return Err(BAD);
            }
        } else {
            let receipt: AwardReceipt = r.aux_row(TABLE, &row(b'r', claim.as_byte_slice())).ok_or(BAD)?;
            let actual = crate::palw_state_v2::moe3_award::minimal_review::issued(r, claim, &receipt).map_err(DeltaMismatch)?;
            if source(&receipt)? != prior.source || actual != prior.amount {
                return Err(BAD);
            }
        }
    }
    Ok(())
}

pub(in crate::palw_state_v2) fn validate_state(s: &PalwChainStateV2) -> Checked<()> {
    let Some(r) = &s.kernel_route else { return Ok(()) };
    if let Some(book) = for_route(r)? {
        edge::check_contract(s, book)?;
        return validate_selected(s, r, book);
    }
    // Fresh ledgers also need a selected DAA for every pending burn.
    // An empty queue does not require a pre-activation clock.
    if rows(r, PENDING).next().is_some() {
        let (_, _, profile): Clock = r.aux_row(TABLE, CLOCK).ok_or(BAD)?;
        profile.mdc.ok_or(BAD)?;
        rolling::credits::check_selected_daa(r, profile.activation_daa, s.last_point().ok_or(BAD)?.daa_score)?;
    }
    Ok(())
}

fn validate_selected(s: &PalwChainStateV2, r: &PalwKernelRouteStateV1, book: &Book) -> Checked<()> {
    let after = s.last_point().is_some_and(|p| p.daa_score >= book.profile.activation_daa);
    if after != r.aux.contains_key(&(TABLE, CUT.to_vec())) {
        return Err(BAD);
    }
    if !after {
        return check_pre_cut(r);
    }
    book.check_selected_clock(s, r)?;
    rolling::credits::check_selected_daa(r, book.profile.activation_daa, s.last_point().ok_or(BAD)?.daa_score)?;
    book.check_moe2(s)
}

// Used by the candidate processor after authenticated coinbase validation.
// Net supply changes, refunds and transfers of issued custody never enter here.
impl PalwChainStateV2 {
    pub fn mdc24_new_issuance(&self, parent: &Self, expected: Option<Profile>, genesis: Hash64) -> Checked<Option<u64>> {
        // A missing activation or a different network cannot turn an
        // already active journal into a fresh ledger with zero prior issue.
        let pin = selected_pin(self)?;
        if let Some(old) = selected_pin(parent)? {
            if pin.is_none_or(|next| next.anchor() != old.anchor()) {
                return Err(BAD);
            }
        }
        let clock = |s: &Self| -> Checked<Option<Clock>> {
            let Some(raw) = s.kernel_route.as_ref().and_then(|r| r.aux.get(&(TABLE, CLOCK.to_vec()))) else {
                return Ok(None);
            };
            borsh::from_slice(raw).map(Some).map_err(|_| BAD)
        };
        let current = clock(self)?;
        if expected.and_then(|p| p.mdc).is_none() {
            if current.is_some_and(|(_, _, p)| p.mdc.is_some()) || clock(parent)?.is_some_and(|(_, _, p)| p.mdc.is_some()) {
                return Err(BAD);
            }
            if pin.is_none() { return Ok(None); }
        }
        let tip = self.last_point().ok_or(BAD)?;
        let book = pin.filter(|b| tip.daa_score >= b.profile.activation_daa
            && self.kernel_route.as_ref().is_some_and(|r| b.network.as_bytes() == r.header.policy.network_domain));
        if book.is_some_and(|b| expected != Some(b.profile)) {
            return Err(BAD);
        }
        let Some(p) = expected.filter(|p| p.mdc.is_some()) else { return Ok(None) };
        let selected = parent.last_point().ok_or(BAD)?;
        let (origin, now, active) = current.ok_or(BAD)?;
        let domain = route(self)?.header.policy.network_domain;
        if tip.daa_score < p.activation_daa || selected.daa_score > tip.daa_score || active != p || now < origin
            || parent.kernel_route.as_ref().is_some_and(|r| r.header.policy.network_domain != domain)
        {
            return Err(BAD);
        }
        // Only the first selected block may start without a parent ledger.
        // A historical cut imports its reviewed cumulative issue exactly once.
        let prior = if selected.block == genesis || selected.daa_score < p.activation_daa {
            if clock(parent)?.is_some() || book.is_some_and(|b| b.parent != selected.block || b.opening.cut_ms != origin) {
                return Err(BAD);
            }
            book.map_or(0, |b| b.opening.issued_total)
        } else {
            let (start, previous, original) = clock(parent)?.ok_or(BAD)?;
            if original != p || start != origin || previous > now { return Err(BAD); }
            parent.mdc_trial()?.ok_or(BAD)?.balances().1
        };
        let issued = self.mdc_trial()?.ok_or(BAD)?.balances().1;
        Ok(Some(issued.checked_sub(prior).ok_or(BAD)?))
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod activation_boundary;

#[test]
fn mdc_history_lookup_reopens_only_the_selected_network_and_rejects_duplicate_pins() {
    let a = Hash64::from_u64_word(1);
    let b = Hash64::from_u64_word(2);
    let rows = [(a, 10), (b, 11), (b, 12)];
    assert_eq!(unique_pin(&rows, a, |r| r.0).unwrap(), Some(&rows[0]));
    assert!(unique_pin(&rows, b, |r| r.0).is_err());
    assert!(unique_pin(&rows, Hash64::default(), |r| r.0).unwrap().is_none());
    assert_eq!(unique_pin(&rows[..2], b, |r| r.0).unwrap(), Some(&rows[1]));
    assert_eq!(unique_pin(&rows, a, |r| r.0).unwrap(), Some(&rows[0]));
}
