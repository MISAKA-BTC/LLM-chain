//! Selected-state monetary accounting. All events originate in the selected
//! fold. No message carries an amount to credit or a "confirmed" flag.
//! v4 replays a fixed event journal. v5 uses current credit generations and
//! an exact selected-clock prefix sum. A separately pinned migration adds
//! predecessor windows and debts without changing fresh trial encodings.
mod rolling;
pub(crate) mod history;
pub use history::input::{LegacyAward, MigrationReplay};
use super::*;
use crate::palw_kernel_route_v1::PalwKernelRouteStateV1;
use crate::palw_model_market_v1::moe3::mdc24::checkpoint::View;
use crate::palw_model_market_v1::moe3::mdc24::{BurnId, Ledger, Profile as Budget, Source};
use crate::palw_state_v2::moe3_award::AwardReceipt;
use kaspa_hashes::blake2b_512_keyed;
pub(super) use rolling::room;
pub(in crate::palw_state_v2) mod pending;
const PENDING: &[u8] = b"MOE3/batch/v1/unconfirmed/";
const EVENTS: &[u8] = b"MOE3/batch/v1/accounting/";
const MAX_EVENTS: u32 = 4096;
type Waiting = (u64, Hash64, u64); // original DAA, receipt, posted burn
type Debit = ((Hash64, Hash64, Hash64, Hash64), (Hash64, u64, u64));
type Event = (u64, Option<(Hash64, u64)>, Option<Debit>);

#[derive(Clone, Copy, Debug, PartialEq, Eq, borsh::BorshSerialize, borsh::BorshDeserialize, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trial {
    pub base_7_days: u64,
    pub supply_limit: u64,
    pub max_events: u32,
    pub maturity_daa: u64,
}
native_struct!(Trial;base_7_days,supply_limit,max_events,maturity_daa);
crate::palw_native_resource_v1::wire::wire_struct!(Trial;u64,u64,u32,u64);
impl Trial {
    /// RFC-0016. Gross lifetime issuance includes imported rewards and
    /// reservations. Burn never replenishes this cap. Settlement protection
    /// is required independently of the two-score maturity floor.
    pub const MAINNET_V4: Self = Self {
        base_7_days: crate::palw_model_market_v1::moe3::mdc24::opening::BASE_7_DAYS,
        supply_limit: crate::constants::MAX_SOMPI - crate::config::premine::MISAKA_PREMINE_CAP_SOMPI,
        max_events: 0,
        maturity_daa: 2,
    };


    /// Zero was invalid in v4 and is reserved to the digest-pinned v5 wrapper.
    pub fn rolling(self) -> bool {
        self.max_events == 0
    }
    fn budget(self) -> Budget {
        Budget {
            base_7_days: self.base_7_days,
            supply_limit: self.supply_limit,
            max_records: if self.rolling() { rolling::MAX_PENDING } else { self.max_events },
        }
    }
    fn open(self) -> Result<Ledger, PalwStateV2Error> {
        if self.maturity_daa == 0 || self.max_events > MAX_EVENTS {
            return Err(DeltaMismatch("invalid MDC trial bounds"));
        }
        Ledger::genesis(self.budget()).map_err(|_| DeltaMismatch("invalid MDC trial budget"))
    }
    pub(super) fn valid(self) -> bool {
        self.open().is_ok()
    }
}

pub(super) fn scan<R: io::Read>(key: &[u8], frame: &mut NativeWireReaderV1<R>) -> Option<io::Result<NativeWireShapeV1>> {
    if key.strip_prefix(PENDING).is_some_and(|k| k.len() == 64) {
        Some(Waiting::scan_native_wire_v1(frame))
    } else if key.strip_prefix(EVENTS).is_some_and(|k| k.len() == 4) {
        Some(Event::scan_native_wire_v1(frame))
    } else {
        history::scan(key, frame).or_else(||rolling::scan(key, frame))
    }
}

pub(super) fn rows<'a>(route: &'a PalwKernelRouteStateV1, prefix: &'static [u8]) -> impl Iterator<Item = (&'a [u8], &'a [u8])> {
    route
        .aux
        .range((TABLE, prefix.to_vec())..)
        .take_while(move |((t, k), _)| *t == TABLE && k.starts_with(prefix))
        .map(move |((_, k), v)| (&k[prefix.len()..], v.as_slice()))
}
fn route(s: &PalwChainStateV2) -> Result<&PalwKernelRouteStateV1, PalwStateV2Error> {
    s.kernel_route.as_ref().ok_or(DeltaMismatch("MDC market registry unavailable"))
}

fn posted(route: &PalwKernelRouteStateV1, id: Hash64, amount: u64) -> Result<u64, PalwStateV2Error> {
    let raw = route.aux.get(&(TABLE, index(CLOSE, id))).ok_or(DeltaMismatch("missing MDC clearing"))?;
    let ((block, model, period, root), (price, matched, pool, burn, _), _): Receipt =
        borsh::from_slice(raw).map_err(|_| DeltaMismatch("invalid MDC clearing"))?;
    if price == 0 || (matched == 0 && pool == 0) || amount == 0 || amount != burn || receipt_id(block, model, period, root) != id {
        return Err(DeltaMismatch("MDC leg does not match settled burn"));
    }
    // Per-model round numbers are not comparable. v6 credits in original
    // selected DAA order across all auctions and continuous executions.
    if let Some(raw)=route.aux.get(&(TABLE,index(venue::HEIGHT,id))) {
        return borsh::from_slice(raw).map_err(|_|DeltaMismatch("invalid MDC source DAA"));
    }
    Ok(period)
}

fn apply_event(route: &PalwKernelRouteStateV1, ledger: &mut Ledger, event: Event) -> Result<(), PalwStateV2Error> {
    let (time, credit, debit) = event;
    ledger.advance(time).map_err(|_| DeltaMismatch("MDC time reversal"))?;
    match (credit, debit) {
        (Some((id, burn)), None) => {
            posted(route, id, burn)?;
            ledger
                .credit_burn(BurnId { transaction: id, leg: 0 }, burn)
                .map_err(|_| DeltaMismatch("invalid or duplicate MDC burn"))?;
        }
        (None, Some(((id, work, ticket, recipient), (model, amount, cap)))) => {
            let source = Source { id, work, ticket, recipient };
            // Actual issuance and the coinbase debit coincide for this trial.
            // Custody and maturity of the issued amount are not a second issue.
            ledger
                .reserve(source, amount, cap, time, &[(model, 1)])
                .map_err(|_| DeltaMismatch("MDC source exceeds available award budget"))?;
            ledger.issue(source).map_err(|_| DeltaMismatch("MDC issuance window exceeded"))?;
        }
        _ => return Err(DeltaMismatch("ambiguous MDC event")),
    }
    Ok(())
}

// v4 fixed events and rolling splits must describe the same actual issue.
// The live writer installs its receipt after reserving the debit, so this
// belongs to replay of completed records, not to append().
fn verify_debit(r: &PalwKernelRouteStateV1, debit: Debit) -> Result<(), PalwStateV2Error> {
    let ((id, work, ticket, payee), (model, amount, cap)) = debit;
    let bad = DeltaMismatch("MDC debit does not match committed award");
    let claim: Hash64 = r.aux_row(TABLE, &row(b's', id.as_byte_slice())).ok_or_else(|| bad.clone())?;
    let award: AwardReceipt = r.aux_row(TABLE, &row(b'r', claim.as_byte_slice())).ok_or_else(|| bad.clone())?;
    let actual = crate::palw_state_v2::moe3_award::minimal_review::issued(r, claim, &award).map_err(DeltaMismatch)?;
    if actual != amount || award.check_conservation().is_err()
        || r.aux_row::<Hash64>(TABLE, &row(b'w', work.as_byte_slice())) != Some(claim)
        || (award.source, award.work, award.reservation, award.model, award.coinbase) != (id, work, ticket, model, cap)
        || recipient(&award.miner)? != payee
    {
        return Err(bad);
    }
    Ok(())
}

fn replay(route: &PalwKernelRouteStateV1, trial: Trial, now: u64) -> Result<(Ledger, u32), PalwStateV2Error> {
    let mut ledger = trial.open()?;
    let mut n = 0u32;
    for (k, raw) in rows(route, EVENTS) {
        if n >= trial.max_events || k != n.to_be_bytes() {
            return Err(DeltaMismatch("MDC event order"));
        }
        let event: Event = borsh::from_slice(raw).map_err(|_| DeltaMismatch("MDC event decode"))?;
        if let Some(debit) = event.2 {
            verify_debit(route, debit)?;
        }
        apply_event(route, &mut ledger, event)?;
        n += 1;
    }
    ledger.advance(now).map_err(|_| DeltaMismatch("MDC checkpoint is ahead of clock"))?;
    Ok((ledger, n))
}
pub(super) fn restore(route: &PalwKernelRouteStateV1, clock: Option<Clock>) -> Result<(), PalwStateV2Error> {
    history::restore(route,clock)?;
    let Some((start, current, Profile { mdc: Some(trial), .. })) = clock else {
        if rolling::present(route) || rows(route, PENDING).next().is_some() || rows(route, EVENTS).next().is_some() {
            return Err(DeltaMismatch("orphan MDC journal"));
        }
        return Ok(());
    };
    if trial.rolling() {
        return rolling::restore(route, trial, current.checked_sub(start).ok_or(DeltaMismatch("bad MDC clock"))?);
    }
    if rolling::present(route) {
        return Err(DeltaMismatch("mixed MDC versions"));
    }
    let (ledger, n) = replay(route, trial, current.checked_sub(start).ok_or(DeltaMismatch("MDC clock underflow"))?)?;
    for (i, (k, raw)) in rows(route, PENDING).enumerate() {
        let (_, id, burn): Waiting = borsh::from_slice(raw).map_err(|_| DeltaMismatch("MDC pending burn decode"))?;
        if i >= (trial.max_events - n) as usize || k != id.as_byte_slice() || ledger.has_burn(BurnId { transaction: id, leg: 0 }) {
            return Err(DeltaMismatch("MDC pending count or duplicate"));
        }
        posted(route, id, burn)?;
    }
    Ok(())
}

impl PalwChainStateV2 {
    pub fn mdc_trial(&self) -> Result<Option<View>, PalwStateV2Error> {
        Ok(self.mdc_trial_with_terms()?.map(|(_, view)| view))
    }

    /// Read both the terms and the amounts from one committed auction clock.
    /// The consumer must compare the terms with the profile at this parent.
    pub fn mdc_trial_with_terms(&self) -> Result<Option<(Trial, View)>, PalwStateV2Error> {
        let Some(r) = self.kernel_route.as_ref() else {return Ok(None)};
        let Some(raw) = r.aux.get(&(TABLE, CLOCK.to_vec())) else {
            history::restore(r, None)?;
            return Ok(None);
        };
        let (start, current, profile): Clock = borsh::from_slice(raw).map_err(|_| DeltaMismatch("invalid auction clock"))?;
        let Some(trial) = profile.mdc else {
            history::restore(r, Some((start,current,profile)))?;
            return Ok(None);
        };
        let now = current.checked_sub(start).ok_or(DeltaMismatch("invalid MDC clock"))?;
        let ledger = if trial.rolling() { rolling::load(r, trial, now)?.1 } else { replay(r, trial, now)?.0 };
        let view = history::view(r, trial, now, View::from(&ledger))?;
        Ok(Some((trial, view)))
    }
}

pub(super) fn enqueue(
    builder: &mut TransitionBuilder<'_>,
    trial: Trial,
    daa: u64,
    id: Hash64,
    burn: u64,
) -> Result<(), PalwStateV2Error> {
    if burn == 0 {
        return Ok(());
    }
    if builder.extras.batch_auction.is_some_and(|p|p.listing.is_some()) {
        let key=index(venue::HEIGHT,id);
        if route(&builder.state)?.aux.contains_key(&(TABLE,key.clone())) {return Err(DeltaMismatch("duplicate MDC source")); }
        builder.write_kernel_row_encoded_v1(TABLE,&key,Some(&daa))?;
    }
    let route = route(&builder.state)?;
    let period = posted(route, id, burn)?;
    if trial.rolling() {
        if !room(route, 1)? || route.aux.contains_key(&(TABLE, index(PENDING, id))) || rolling::credited(route, period)? {
            return Err(DeltaMismatch("duplicate or unreserved MDC burn"));
        }
        return builder.write_kernel_row_encoded_v1(TABLE, &index(PENDING, id), Some(&(daa, id, burn)));
    }
    let room = trial.max_events as usize;
    if rows(route, EVENTS).chain(rows(route, PENDING)).take(room).count() == room
        || route.aux.contains_key(&(TABLE, index(PENDING, id)))
    {
        return Err(DeltaMismatch("MDC trial capacity or duplicate burn"));
    }
    builder.write_kernel_row_encoded_v1(TABLE, &index(PENDING, id), Some(&(daa, id, burn)))
}
fn append(
    builder: &mut TransitionBuilder<'_>,
    trial: Trial,
    ledger: &mut Ledger,
    n: &mut u32,
    event: Event,
) -> Result<(), PalwStateV2Error> {
    if *n >= trial.max_events {
        return Err(DeltaMismatch("MDC trial full"));
    }
    apply_event(route(&builder.state)?, ledger, event)?;
    let key = [EVENTS, &n.to_be_bytes()].concat();
    builder.write_kernel_row_encoded_v1(TABLE, &key, Some(&event))?;
    *n += 1;
    Ok(())
}
pub(super) fn mature(builder: &mut TransitionBuilder<'_>, trial: Trial, now: u64, daa: u64) -> Result<(), PalwStateV2Error> {
    let Some(bound) = builder.extras.batch_protected_before else {
        return Ok(());
    };
    if bound > daa {
        return Err(DeltaMismatch("MDC protection is ahead of selected DAA"));
    }
    let r = route(&builder.state)?;
    let mut ready = Vec::new();
    for (i, (k, raw)) in rows(r, PENDING).enumerate() {
        let (source, id, burn): Waiting = borsh::from_slice(raw).map_err(|_| DeltaMismatch("MDC pending burn"))?;
        if i >= trial.budget().max_records as usize || k != id.as_byte_slice() {
            return Err(DeltaMismatch("MDC pending key"));
        }
        if builder.extras.batch_auction.is_some_and(|p|p.listing.is_some())
            && r.aux_row::<u64>(TABLE,&index(venue::HEIGHT,id))!=Some(source) {
            return Err(DeltaMismatch("MDC pending burn changed its selected source height"));
        }
        if source < bound && daa.checked_sub(source).is_some_and(|age| age >= trial.maturity_daa) {
            ready.push((id, burn))
        }
    }
    if ready.is_empty() {
        return Ok(());
    }
    if trial.rolling() {
        return rolling::mature(builder, trial, now, daa, bound, ready);
    }
    let (mut ledger, mut n) = replay(r, trial, now)?;
    for item in ready {
        append(builder, trial, &mut ledger, &mut n, (now, Some(item), None))?;
        builder.write_kernel_row(TABLE, index(PENDING, item.0), None)?;
    }
    Ok(())
}

fn recipient(miner:&PalwBondKeyV2)->Result<Hash64,PalwStateV2Error>{
    Ok(blake2b_512_keyed(b"MISAKA/mdc/miner/v1", &borsh::to_vec(miner).map_err(|_| DeltaMismatch("MDC miner"))?))
}
fn source(receipt:&AwardReceipt)->Result<Source,PalwStateV2Error>{
    Ok(Source{id:receipt.source,work:receipt.work,ticket:receipt.reservation,recipient:recipient(&receipt.miner)?})
}

pub(in crate::palw_state_v2) fn issue(
    builder: &mut TransitionBuilder<'_>,
    claim: Hash64,
    receipt: &AwardReceipt,
    issued: u64,
    work_cap: u64,
) -> Result<(), PalwStateV2Error> {
    let Some(trial) = builder.extras.batch_auction.and_then(|p| p.mdc) else {
        return Ok(());
    };
    if issued == 0 {
        return Ok(());
    }
    let now = builder.state.batch_elapsed_ms()?.ok_or(DeltaMismatch("missing MDC clock"))?;
    let source = source(receipt)?;
    if issued > work_cap || receipt.coinbase != work_cap {return Err(DeltaMismatch("MDC nominal award mismatch"))}
    if history::debit(builder, trial, now, source, issued, claim, false)? {return Ok(())}
    let debit = ((source.id, source.work, source.ticket, source.recipient), (receipt.model, issued, work_cap));
    if trial.rolling() {
        return rolling::issue(builder, trial, now, debit);
    }
    let r = route(&builder.state)?;
    let (mut ledger, mut n) = replay(r, trial, now)?;
    if rows(r, PENDING).take((trial.max_events - n) as usize).count() >= (trial.max_events - n) as usize {
        return Err(DeltaMismatch("MDC pending events reserved"));
    }
    append(builder, trial, &mut ledger, &mut n, (now, None, Some(debit)))
}
