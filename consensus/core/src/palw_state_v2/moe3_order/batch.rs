//! RFC-0016 §11 selected branch adapter. Bounded fixed rows keep reservations
//! on the ordinary kernel journal and use the existing payout/refund queues.
pub mod mdc;
pub mod venue;
mod reservations;
mod fee;
mod seller;
pub mod settlement;
mod sources;
use sources::Sources;
pub use seller::SellerLeg;
mod checkpoint;
pub use checkpoint::holdings::{SelectedHoldingsV1, WholeHoldingV1};
pub mod resources;
mod status;
use super::*;
use crate::{
    palw_model_market_v1::moe3::auction::{
        Assets, Book, Limit, PERIOD_MS, Rules, Side as Direction,
    },
    palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1, NativeWireShapeV1},
};
use PalwStateV2Error::DeltaMismatch;
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
};
pub const TAG: &[u8; 8] = b"MOE3BA01";
const OPEN: &[u8] = b"MOE3/batch/v1/open/";
const CLOSE: &[u8] = b"MOE3/batch/v1/close/";
const CLOCK: &[u8] = b"MOE3/batch/v1/clock";
// A single journaled row pins the new contract even after the last order
// closes. Old books have no row. The original clock and order bytes stay intact.
const BURN_ONLY: &[u8] = b"MOE3/batch/v2/burn-only";
fn burn_only_book(route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1) -> bool {
    route.aux.contains_key(&(TABLE, BURN_ONLY.to_vec()))
}
const CANCEL: &[u8] = b"MOE3/batch/v1/cancel/";
const FILL: &[u8] = b"MOE3/batch/v1/fill/";
type Outcome = ((Hash64, Hash64, bool), (u64, u64, u64, u128));
type Clock = (u64, u64, Profile);
// Final bit pins the 1% legacy leg. False is the common burn-only book rate
// for both origins. The model record remains authoritative for provenance.
type Pending = (
    (Hash64, Hash64, u64, bool),
    (u32, u64, u64, u64),
    (u64, bool),
);
/// Block, model, period, input root, price, matched lots, pool lots, fees, fill root.
pub(crate) type Receipt = (
    (Hash64, Hash64, u64, Hash64),
    (u64, u64, u64, u64, u64),
    Hash64,
);

#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    serde::Serialize,
    serde::Deserialize,
)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub activation_daa: u64,
    pub max_step_ms: u64,
    pub lot_atoms: u128,
    pub max_tick: u32,
    pub max_orders: u32,
    pub max_lots: u64,
    pub mdc: Option<mdc::Trial>,
    #[serde(default,skip_serializing_if="Option::is_none")]
    pub listing: Option<venue::Policy>,
}
native_struct!(venue::Policy;reference,low,high,max_matches);
native_struct!(Profile;activation_daa,max_step_ms,lot_atoms,max_tick,max_orders,max_lots,mdc,listing);

impl Profile {
    pub fn rules(self) -> Rules {
        Rules {
            lot_atoms: self.lot_atoms,
            max_tick: self.max_tick,
            max_orders: self.max_orders,
            max_lots: self.max_lots,
        }
    }
    pub fn valid(self) -> bool {
        self.activation_daa != u64::MAX
            && self.max_step_ms > 0
            && self.mdc.is_none_or(mdc::Trial::valid)
            && self.listing.is_none_or(|p| p.valid(self.rules()) && self.mdc.is_none_or(mdc::Trial::rolling))
            && self.rules().validate().is_ok()
            && self.max_orders as usize <= PALW_V2_MAX_PENDING_PAYOUTS / 4
            && self.budget(self.max_orders.into()).is_some()
            && self.max_tick.checked_mul(self.max_orders).is_some()
    }
}

pub(crate) fn scan<R: io::Read>(
    key: &[u8],
    frame: &mut NativeWireReaderV1<R>,
) -> Option<io::Result<NativeWireShapeV1>> {
    let suffix = |prefix: &[u8]| key.strip_prefix(prefix).is_some_and(|v| v.len() == 64);
    if reservations::recognizes(key) {
        Some(<(u64, u64, u128)>::scan_native_wire_v1(frame))
    } else if key == BURN_ONLY {
        Some(u64::scan_native_wire_v1(frame))
    } else if key == CLOCK {
        Some(Clock::scan_native_wire_v1(frame))
    } else if suffix(OPEN) {
        Some(Pending::scan_native_wire_v1(frame))
    } else if suffix(FILL) {
        Some(Outcome::scan_native_wire_v1(frame))
    } else if suffix(CANCEL) {
        Some(<(Hash64, Hash64)>::scan_native_wire_v1(frame))
    } else if suffix(CLOSE) {
        Some(Receipt::scan_native_wire_v1(frame))
    } else {
        venue::scan(key, frame).or_else(||mdc::scan(key, frame))
    }
}

/// The authenticated checkpoint retains the exact rules which priced each
/// outstanding reservation. Never reconstruct a deposit using a new lot size.
pub(super) fn check_snapshot(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    refunded: &BTreeSet<Hash64>,
    payouts: Option<&BTreeMap<Hash64, PalwPayoutV2>>,
) -> io::Result<()> {
    let bad = || {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid batch reservation checkpoint",
        )
    };
    let clock = route
        .aux
        .get(&(TABLE, CLOCK.to_vec()))
        .map(|v| borsh::from_slice::<Clock>(v))
        .transpose()?;
    if let Some(raw) = route.aux.get(&(TABLE, BURN_ONLY.to_vec()))
        && borsh::from_slice::<u64>(raw)? != clock.ok_or_else(bad)?.2.activation_daa {
        return Err(bad());
    }
    if clock.is_some_and(|(a, b, p)| b < a || !p.valid()) {
        return Err(bad());
    }
    checkpoint::verify_journal(route, clock)?;
    mdc::restore(route, clock).map_err(|_| bad())?;
    venue::snapshot(route, clock, refunded, payouts).map_err(|e| match e {
        PalwStateV2Error::NativeResource(_) => io::Error::new(io::ErrorKind::OutOfMemory, "auction snapshot workspace"),
        _ => bad(),
    })?;
    if clock.is_some_and(|c|c.2.listing.is_some()){return Ok(());}
    let mut expected = BTreeMap::new();
    let mut books = BTreeMap::new();
    for (count, ((_, key), v)) in route
        .aux
        .range((TABLE, OPEN.to_vec())..)
        .take_while(|((table, k), _)| *table == TABLE && k.starts_with(OPEN))
        .enumerate()
    {
        let (start, now, profile) = clock.ok_or_else(bad)?;
        if key.len() != OPEN.len() + 64 || count >= profile.max_orders as usize {
            return Err(bad());
        }
        let id = Hash64::from_slice(&key[OPEN.len()..]);
        if [FILL, CANCEL]
            .into_iter()
            .any(|prefix| route.aux.contains_key(&(TABLE, index(prefix, id))))
            || refunded.contains(&id)
            || payouts.is_some_and(|p| p.contains_key(&palw_model_refund_payout_key_v1(&id)))
        {
            return Err(bad());
        }
        let row = decode(v).map_err(|_| bad())?;
        reservations::rebuild(&mut expected, profile, row).map_err(|_| bad())?;
        let ((model, _, period, _), _, (_, registered)) = row;
        fee::pending(route, row).map_err(|_| bad())?;
        let (book, old) = books.entry(model).or_insert((
            Book::open(model, now - start, profile.rules()).map_err(|_| bad())?,
            registered,
        ));
        if *old != registered || period != book.period {
            return Err(bad());
        }
        book.admit(
            period * PERIOD_MS,
            id,
            limit(row),
            fee::rate(route, model).map_err(|_| bad())?,
        )
        .map_err(|_| bad())?;
    }
    if !reservations::matches(route, &expected) {
        return Err(bad());
    }
    Ok(())
}

fn index(prefix: &[u8], id: Hash64) -> Vec<u8> {
    [prefix, id.as_byte_slice()].concat()
}
fn pending(state: &PalwChainStateV2) -> impl Iterator<Item = (&(u8, Vec<u8>), &Vec<u8>)> {
    state.kernel_route.iter().flat_map(|route| {
        route
            .aux
            .range((TABLE, OPEN.to_vec())..)
            .take_while(|((t, k), _)| *t == TABLE && k.starts_with(OPEN))
    })
}
/// Sell reservations have already left the wallet. This bounded index
/// lookup reconciles the owner's holdings without debiting the wallet again.
pub fn reserved_wallet_atoms(state: &PalwChainStateV2, model: Hash64, owner: Hash64) -> Result<u128, PalwStateV2Error> {
    reservations::balances(state, model, owner).map(|(_, atoms)| atoms)
}

pub(super) fn open_count(state: &PalwChainStateV2) -> usize {
    reservations::count(state)
}
fn decode(raw: &[u8]) -> Result<Pending, PalwStateV2Error> {
    borsh::from_slice(raw).map_err(|_| DeltaMismatch("invalid batch reservation"))
}
fn limit(row: Pending) -> Limit {
    let ((_, owner, _, buy), (tick, lots, max_fee, expires_ms), _) = row;
    Limit {
        owner,
        side: if buy { Direction::Buy } else { Direction::Sell },
        tick,
        lots,
        max_fee,
        expires_ms,
    }
}

struct Prepared {
    row: Pending,
    assets: Assets,
    creator: Creator,
    changes: reservations::Changes,
    remaining: Option<u128>,
    replacement: Option<(Hash64, Assets)>,
}
impl PalwChainStateV2 {
    // Called by both the signing client and the accepting fold. Never
    // quote an empty book when the selected state already has reservations.
    fn prepare_limit(
        &self,
        profile: Profile,
        order: Order,
        payer: Hash64,
        daa: u64,
        cut: Option<u64>,
        now: u64,
    ) -> Result<Option<Prepared>, PalwStateV2Error> {
        let model = order.model;
        let (Side::Limit { buy,lots,tick,max_fee,expires_ms,period,.. }
            | Side::Replace { buy,lots,tick,max_fee,expires_ms,period,.. }) = order.side
        else {
            return Ok(None);
        };
        // Both preflight and acceptance read the pinned fee schedule. advance_at
        // checks the network rule before admitting any order on this branch.
        let Some(route) = self.kernel_route.as_ref() else { return Ok(None) };
        let burn_only = fee::pinned(route, profile.activation_daa)?;
        let Some(creator) = self.moe3_trade_terms(model, daa, cut, burn_only).map(Creator::book_rate) else {
            return Ok(None);
        };
        let replacement = if let Side::Replace {target,..}=order.side {
            if profile.listing.is_none() || period==venue::CONTINUOUS
                || !self.internal_market_phase(model)?.is_some_and(|(signed,_,_,cancel)|signed==period && cancel) {return Ok(None);}
            let Some(raw) = self.kernel_route.as_ref().and_then(|r|r.aux.get(&(TABLE,index(OPEN,target)))) else{return Ok(None)};
            let old=decode(raw)?;
            if old.0 != (model,payer,period,buy) || old.1.3 < now || old.2.0 < daa
                || old.2.1 != (creator==Creator::LegacyRegistered) {return Ok(None);}
            let held=limit(old).reservation(profile.rules()).map_err(|_|DeltaMismatch("old reservation"))?;
            Some((target,old,held))
        }else{None};
        let count = open_count(self).checked_sub(usize::from(replacement.is_some())).ok_or(DeltaMismatch("missing order count"))?;
        // A continuous taker is not a resting order. Check the book limit
        // after the maker walk, but still fund the entire input, payout room
        // and an independent receipt before any selected-state writes.
        let continuous = profile.listing.is_some() && period == venue::CONTINUOUS;
        if expires_ms < now
            || profile.budget(count as u64 + u64::from(!continuous)).is_none()
            || (profile.mdc.is_some_and(|t| t.rolling())
                && !mdc::room(self.kernel_route.as_ref().ok_or(DeltaMismatch("missing MDC route"))?, count + 1)?)
            || !self.model_mining_authorized_at_cut(model, daa, cut)
            || self.read_moe3_market(model)?.is_none()
            || !self.moe3_trade_payees_admitted(model, creator, daa, cut)
            || palw_model_payout_room_v1(self) < (count + 1) * 4 + deferred_count(self) as usize
        {
            return Ok(None);
        }
        let row: Pending = (
            (model, payer, period, buy),
            (tick, lots, max_fee, expires_ms),
            (order.deadline, creator == Creator::LegacyRegistered),
        );
        let Ok(assets) = limit(row).checked(profile.rules(), creator) else {
            return Ok(None);
        };
        let plan=match replacement {
            None if continuous => Some(reservations::Changes::new()),
            Some((_, old,_))=>reservations::replace(self,profile,old,row)?,
            None=>reservations::plan(self,profile,row,true)?,
        };
        let Some(changes) = plan else {
            return Ok(None);
        };
        let remaining = if buy {
            None
        } else {
            let held: u128 = self.position_value(&wallet_position(model, payer))?;
            let released=replacement.map_or(0,|v|v.2.atoms);
            let Some(rest) = held.checked_add(released).and_then(|v|v.checked_sub(assets.atoms)) else {
                return Ok(None);
            };
            Some(rest)
        };
        Ok(Some(Prepared {
            row,
            assets,
            creator,
            changes,
            remaining,
            replacement: replacement.map(|(id,_,held)|(id,held)),
        }))
    }

    /// Selected parent preview. Authorization, funding and the actual branch
    /// are checked again at script execution and at acceptance.
    pub fn preview_batch_limit(
        &self,
        profile: Profile,
        order: Order,
        payer: Hash64,
        daa: u64,
        cut: Option<u64>,
    ) -> Result<Option<(Assets, Creator)>, PalwStateV2Error> {
        let order = if profile.listing.is_some() {
            let Some(parsed) = venue::internal_order(self.t13_listing_enabled(), order) else { return Ok(None) };
            parsed
        } else { order };
        let (Side::Limit { period, nonce, .. }|Side::Replace{period,nonce,..}) = order.side else {
            return Ok(None);
        };
        let Some(raw) = self
            .kernel_route
            .as_ref()
            .and_then(|r| r.aux.get(&(TABLE, CLOCK.to_vec())))
        else {
            return Ok(None);
        };
        let (start, last, saved): Clock =
            borsh::from_slice(raw).map_err(|_| DeltaMismatch("invalid auction clock"))?;
        let now = last
            .checked_sub(start)
            .ok_or(DeltaMismatch("invalid auction time"))?;
        if saved != profile
            || !profile.valid()
            || daa < profile.activation_daa
            || order.deadline < daa
            || order.bond.is_some()
            || nonce == u64::MAX
            || nonce != self.moe3_next_nonce(order.model, payer)?
            || (profile.listing.is_none() && period != now / PERIOD_MS)
        {
            return Ok(None);
        }
        let local=if profile.listing.is_some() {
            let Some((signed,elapsed,allowed,_))=self.internal_market_phase(order.model)? else {return Ok(None)};
            let (Side::Limit{tick,..}|Side::Replace{tick,..})=order.side else{return Ok(None)};
            if !allowed || period != signed || !venue::tick_allowed(self,profile,order.model,period,tick)? {
                return Ok(None);
            }
            elapsed
        }else{now};
        let Some(prepared) = self.prepare_limit(profile, order, payer, daa, cut, local)? else {
            return Ok(None);
        };
        if profile.listing.is_some() && period == venue::CONTINUOUS
            && !venue::preview(self, profile, &prepared, local, daa)?
        {
            return Ok(None);
        }
        Ok(Some((prepared.assets, prepared.creator)))
    }

    pub fn batch_order_owned_by(
        &self,
        model: Hash64,
        id: Hash64,
        owner: Hash64,
        period: u64,
    ) -> bool {
        let period = if self.t13_listing_enabled() {
            let Some(inside) = venue::internal_period(true, period) else { return false };
            inside
        } else { period };
        self.kernel_route
            .as_ref()
            .and_then(|r| r.aux.get(&(TABLE, index(OPEN, id))))
            .and_then(|v| decode(v).ok())
            .is_some_and(|((m, p, k, _), _, _)| (m, p, k) == (model, owner, period))
    }
    pub fn batch_elapsed_ms(&self) -> Result<Option<u64>, PalwStateV2Error> {
        self.kernel_route
            .as_ref()
            .and_then(|r| r.aux.get(&(TABLE, CLOCK.to_vec())))
            .map(|v| {
                let (start, current, _): Clock =
                    borsh::from_slice(v).map_err(|_| DeltaMismatch("invalid auction clock"))?;
                current
                    .checked_sub(start)
                    .ok_or(DeltaMismatch("negative auction time"))
            })
            .transpose()
    }
}

fn refund(
    builder: &mut TransitionBuilder<'_>,
    ctx: &PalwBlockContextV2,
    id: Hash64,
    payer: Hash64,
    amount: u64,
) -> Result<(), PalwStateV2Error> {
    if amount != 0 {
        queue_refund(
            builder,
            ctx,
            id,
            PalwPayoutV2 {
                payload: payer,
                amount,
            },
        )?;
    }
    Ok(())
}
fn credit(
    builder: &mut TransitionBuilder<'_>,
    model: Hash64,
    owner: Hash64,
    atoms: u128,
) -> Result<(), PalwStateV2Error> {
    if atoms != 0 {
        let k = wallet_position(model, owner);
        let held: u128 = builder.state.position_value(&k)?;
        write_atoms(
            builder,
            k,
            held.checked_add(atoms)
                .ok_or(DeltaMismatch("auction atom overflow"))?,
        )?;
    }
    Ok(())
}

fn group(
    state: &PalwChainStateV2,
    profile: Profile,
    now: u64,
) -> Result<BTreeMap<Hash64, (Book, Creator)>, PalwStateV2Error> {
    let mut books = BTreeMap::new();
    for (count, ((_, k), v)) in pending(state).enumerate() {
        if count >= profile.max_orders as usize || k.len() != OPEN.len() + 64 {
            return Err(DeltaMismatch("auction order bound"));
        }
        let row = decode(v)?;
        let ((model, _, period, _), _, _) = row;
        let creator = fee::rate(state.kernel_route.as_ref().ok_or(DeltaMismatch("missing book fee ledger"))?, model)?;
        fee::pending(state.kernel_route.as_ref().ok_or(DeltaMismatch("missing book fee ledger"))?, row)?;
        let (book, old) = books.entry(model).or_insert((
            Book::open(model, now, profile.rules()).map_err(|_| DeltaMismatch("batch rules"))?,
            creator,
        ));
        if *old != creator || period != book.period {
            return Err(DeltaMismatch("mixed auction contracts"));
        }
        let id = Hash64::from_slice(&k[OPEN.len()..]);
        book.admit(period * PERIOD_MS, id, limit(row), creator)
            .map_err(|_| DeltaMismatch("invalid restored batch order"))?;
    }
    Ok(books)
}

pub(super) fn apply(
    builder: &mut TransitionBuilder<'_>,
    ctx: &PalwBlockContextV2,
    order: Order,
    payer: Hash64,
    txid: Hash64,
    source: Option<Hash64>,
) -> Result<(), PalwStateV2Error> {
    let sources = Sources::at(builder.extras, ctx.daa_score);
    apply_cached(builder, ctx, order, payer, txid, sources.permits(source), &mut Default::default())
}

fn apply_cached(
    builder: &mut TransitionBuilder<'_>,
    ctx: &PalwBlockContextV2,
    order: Order,
    payer: Hash64,
    txid: Hash64,
    permitted: bool,
    books: &mut venue::Books,
) -> Result<(), PalwStateV2Error> {
    if !permitted {
        return refund(
            builder,
            ctx,
            txid,
            payer,
            order.side.deposit().map_or(0, |v| v.0),
        );
    }
    accept_cached(builder, ctx, order, payer, txid, books)
}

#[cfg(test)]
fn accept_order(
    builder: &mut TransitionBuilder<'_>,
    ctx: &PalwBlockContextV2,
    order: Order,
    payer: Hash64,
    txid: Hash64,
) -> Result<(), PalwStateV2Error> {
    accept_cached(builder,ctx,order,payer,txid,&mut Default::default())
}

fn accept_cached(
    builder: &mut TransitionBuilder<'_>,
    ctx: &PalwBlockContextV2,
    order: Order,
    payer: Hash64,
    txid: Hash64,
    books: &mut venue::Books,
) -> Result<(), PalwStateV2Error> {
    let profile = builder
        .extras
        .batch_auction
        .ok_or(DeltaMismatch("inactive batch"))?;
    let reject = |builder: &mut TransitionBuilder<'_>| {
        refund(
            builder,
            ctx,
            txid,
            payer,
            order.side.deposit().map_or(0, |v| v.0),
        )
    };
    // Transaction acceptance has already authenticated the original
    // payload and sink. A stale signed version may only refund that sink.
    let order = if profile.listing.is_some() {
        let Some(inside) = venue::internal_order(builder.state.t13_listing_enabled(), order) else { return reject(builder) };
        inside
    } else { order };
    if order.bond.is_some() || ctx.daa_score > order.deadline {
        return reject(builder);
    }
    let now = builder
        .state
        .batch_elapsed_ms()?
        .ok_or(DeltaMismatch("missing auction clock"))?;
    let model = order.model;
    let (period, nonce) = match order.side {
        Side::Limit { period, nonce, .. } | Side::Replace { period, nonce, .. } | Side::Cancel { period, nonce, .. } => (period, nonce),
        _ => return Err(DeltaMismatch("wrong auction tag")),
    };
    if matches!(order.side,Side::Replace{..}) && (profile.listing.is_none() || period==venue::CONTINUOUS) {return reject(builder);}
    let now=if profile.listing.is_some() {
        let Some((signed,elapsed,limits,cancels))=builder.state.internal_market_phase(model)? else{return reject(builder)};
        if period!=signed || !limits || (matches!(order.side,Side::Cancel{..}|Side::Replace{..}) && !cancels)
            || matches!(order.side,Side::Limit{tick,..}|Side::Replace{tick,..} if !venue::tick_allowed(&builder.state,profile,model,period,tick)?) {
            return reject(builder);
        }
        elapsed
    } else {
        if period != now / PERIOD_MS {return reject(builder);}
        now
    };
    if nonce == u64::MAX
        || builder.state.moe3_next_nonce(model, payer)? != nonce
    {
        return reject(builder);
    }
    if profile.listing.is_some() && period==venue::CONTINUOUS {
        if !venue::execute(builder,ctx,profile,order,payer,txid,now,books)? {
            // A declined plan never changed the block-local price/FIFO index.
            return reject(builder);
        }
    } else { match order.side {
        Side::Cancel { target, .. } => {
            let k = index(OPEN, target);
            let Some(raw) = builder
                .state
                .kernel_route
                .as_ref()
                .and_then(|r| r.aux.get(&(TABLE, k.clone())))
            else {
                return Ok(());
            };
            let row = decode(raw)?;
            if (row.0.0, row.0.1, row.0.2) != (model, payer, period) {
                return Ok(());
            }
            let assets = limit(row)
                .reservation(profile.rules())
                .map_err(|_| DeltaMismatch("invalid auction cancellation"))?;
            let changes = reservations::plan(&builder.state, profile, row, false)?
                .ok_or(DeltaMismatch("invalid cancellation totals"))?;
            reservations::apply(builder, changes)?;
            builder.write_kernel_row(TABLE, k, None)?;
            refund(builder, ctx, target, payer, assets.sompi)?;
            credit(builder, model, payer, assets.atoms)?;
            builder.write_kernel_row_encoded_v1(
                TABLE,
                &index(CANCEL, target),
                Some(&(ctx.block, txid)),
            )?;
        }
        Side::Limit { .. } | Side::Replace{..} => {
            if builder.state.kernel_route.as_ref().is_none_or(|r| {
                [OPEN, FILL, CANCEL]
                    .into_iter()
                    .any(|prefix| r.aux.contains_key(&(TABLE, index(prefix, txid))))
            }) {
                return reject(builder);
            }
            let Some(Prepared {
                row,
                assets,
                changes,
                remaining,
                replacement,
                ..
            }) = builder.state.prepare_limit(
                profile,
                order,
                payer,
                ctx.daa_score,
                builder.extras.current_protocol_cut,
                now,
            )?
            else {
                return reject(builder);
            };
            if assets.sompi != order.side.deposit().map_or(0, |v| v.0) {
                return Err(DeltaMismatch("batch deposit mismatch"));
            }
            if let Some((target, held)) = replacement {
                builder.write_kernel_row(TABLE,index(OPEN,target),None)?;
                builder.write_kernel_row_encoded_v1(TABLE,&index(CANCEL,target),Some(&(ctx.block,txid)))?;
                refund(builder,ctx,target,payer,held.sompi)?;
            }
            if let Some(rest) = remaining {
                write_atoms(builder, wallet_position(model, payer), rest)?;
            }
            reservations::apply(builder, changes)?;
            builder.write_kernel_row_encoded_v1(TABLE, &index(OPEN, txid), Some(&row))?;
        }
        _ => unreachable!(),
    }}
    builder.write_kernel_row_encoded_v1(
        TABLE,
        &account_key(b'N', model, payer),
        Some(&(nonce + 1)),
    )?;
    Ok(())
}

pub(in crate::palw_state_v2) fn advance(
    builder: &mut TransitionBuilder<'_>,
    ctx: &PalwBlockContextV2,
    profile: Profile,
) -> Result<(), PalwStateV2Error> {
    if !profile.valid() || ctx.daa_score < profile.activation_daa {
        return Err(DeltaMismatch("bad auction profile"));
    }
    seller::check_contract(builder.extras, profile, ctx.daa_score)?;
    let carrier = builder
        .extras
        .exec_carrier
        .as_ref()
        .and_then(|r| r.as_ref().ok())
        .ok_or(DeltaMismatch(
            "auction requires authenticated carrier clock",
        ))?;
    let time = carrier.inclusion_window().rate_clock_ms;
    advance_at(builder, ctx, profile, time)
}
fn advance_at(
    builder: &mut TransitionBuilder<'_>,
    ctx: &PalwBlockContextV2,
    profile: Profile,
    time: u64,
) -> Result<(), PalwStateV2Error> {
    let route = builder.state.kernel_route.as_ref().ok_or(DeltaMismatch("missing auction route"))?;
    let old = route.aux.get(&(TABLE, CLOCK.to_vec()));
    let pin = route.aux.get(&(TABLE, BURN_ONLY.to_vec()));
    if pin.is_some_and(|raw| old.is_none() || raw.as_slice() != profile.activation_daa.to_le_bytes())
        || (old.is_some() && pin.is_some() != builder.extras.moe3_burn_only) {
        return Err(DeltaMismatch("cannot reprice an existing auction"));
    }
    let opening = old.is_none();
    let initialize_fees = opening && builder.extras.moe3_burn_only;
    let (origin, last, saved): Clock = match old {
        Some(raw) => borsh::from_slice(raw).map_err(|_| DeltaMismatch("corrupt auction clock"))?,
        None => (time, time, profile),
    };
    if saved != profile || last < origin || time < last {
        return Err(DeltaMismatch("auction clock violation"));
    }
    let time = time.min(last.saturating_add(profile.max_step_ms));
    let now = time - origin;
    venue::control::activate(builder, profile, opening)?;
    if let Some(trial) = profile.mdc {
        mdc::mature(builder, trial, now, ctx.daa_score)?;
    }
    if profile.listing.is_some(){
        venue::advance(builder,ctx,profile,origin,now)?;
    }else if now / PERIOD_MS != (last - origin) / PERIOD_MS {
        let books = group(&builder.state, profile, last - origin)?;
        if books
            .values()
            .map(|(book, _)| book.orders().len())
            .sum::<usize>()
            != open_count(&builder.state)
        {
            return Err(DeltaMismatch("wrong auction index count"));
        }
        for (book, _) in books.values() {
            reservations::verify_levels(&builder.state, book)?;
        }
        reservations::drain(builder, profile)?;
        for (model, (book, creator)) in books {
            close(builder, ctx, model, book, creator, now,None)?;
        }
    }
    if initialize_fees {
        builder.write_kernel_row_encoded_v1(TABLE, BURN_ONLY, Some(&profile.activation_daa))?;
    }
    builder.write_kernel_row_encoded_v1(TABLE, CLOCK, Some(&(origin, time, profile)))?;
    Ok(())
}

fn receipt_id(block: Hash64, model: Hash64, period: u64, root: Hash64) -> Hash64 {
    kaspa_hashes::blake2b_512_keyed(
        b"MISAKA/auction/receipt/v1",
        &[
            block.as_byte_slice().as_slice(),
            model.as_byte_slice(),
            &period.to_be_bytes(),
            root.as_byte_slice(),
        ]
        .concat(),
    )
}
fn close(
    builder: &mut TransitionBuilder<'_>,
    ctx: &PalwBlockContextV2,
    model: Hash64,
    book: Book,
    creator: Creator,
    ms: u64,
    stage: Option<crate::palw_model_market_v1::moe3::auction::listing::Clock>,
) -> Result<(), PalwStateV2Error> {
    use kaspa_hashes::blake2b_512_keyed;
    // Retirement removes the live pool, not the escrow owed to each
    // trader. Only the authenticated former pool may price the release-only
    // receipt. Missing state alone never authorizes a synthetic pool.
    let (market, retired) = match builder.state.read_moe3_market(model)? {
        Some(market) if builder.state.bmr1_retirement(model).is_none() => (market, false),
        Some(_) => return Err(DeltaMismatch("retired pool cannot be traded")),
        None => (builder.state.frozen_market(model, ctx.daa_score)
            .ok_or(DeltaMismatch("missing or inconsistent market retirement"))?, true),
    };
    let cut = builder.extras.current_protocol_cut;
    let live = !retired && builder
        .state
        .model_mining_authorized_at_cut(model, ctx.daa_score, cut)
        && builder.state.moe3_trade_terms(model, ctx.daa_score, cut, builder.extras.moe3_burn_only).map(Creator::book_rate) == Some(creator)
        && builder
            .state
            .moe3_trade_payees_admitted(model, creator, ctx.daa_score, cut)
        && builder
            .check_model_payout_room(book.orders().len() * 2 + 2)
            .is_ok();
    let mut expired = BTreeSet::new();
    let mut input = borsh::to_vec(&book).map_err(|_| DeltaMismatch("auction encoding"))?;
    for &id in book.orders().keys() {
        let raw = builder
            .state
            .kernel_route
            .as_ref()
            .and_then(|r| r.aux.get(&(TABLE, index(OPEN, id))))
            .ok_or(DeltaMismatch("missing batch order"))?;
        input.extend(raw);
        if decode(raw)?.2.0 < ctx.daa_score {
            expired.insert(id);
        }
    }
    input.extend(borsh::to_vec(&market).map_err(|_| DeltaMismatch("pool encoding"))?);
    if let Some(stage)=stage {
        input.extend(borsh::to_vec(&stage).map_err(|_|DeltaMismatch("listing opening"))?);
    }
    let root = blake2b_512_keyed(b"MISAKA/auction/input/v1", &input);
    let digest = receipt_id(ctx.block, model, book.period, root);
    // A consumed payout is no longer in the queue. The selected receipt
    // still prevents recreating it, including on a book without MDC.
    if builder.extras.public_court_activation.is_some()
        && builder.state.kernel_route.as_ref().is_some_and(|r| r.aux.contains_key(&(TABLE, index(CLOSE, digest))))
    {
        return Err(DeltaMismatch("duplicate market auction settlement"));
    }
    let listing_policy = if stage.is_some() {
        let p = builder.extras.batch_auction.ok_or(DeltaMismatch("missing listing profile"))?;
        let r = builder.state.kernel_route.as_ref().ok_or(DeltaMismatch("missing listing route"))?;
        Some(venue::pricing::policy(r, p, model, venue::ROUND_BASE.checked_add(book.period).ok_or(DeltaMismatch("auction period"))?)?)
    } else { None };
    let settle = |enabled: bool| {
        let eligible=|id:Hash64,_:Hash64|enabled && !expired.contains(&id);
        if let Some(clock)=stage {
            let policy=listing_policy.ok_or(DeltaMismatch("missing listing policy"))?;
            book.clear_listing(clock,policy,market,creator,eligible)
        }else{book.clear_orders(ms,market,creator,eligible)}
        .map_err(|_| DeltaMismatch("invalid auction settlement"))
    };
    let mut result = settle(live)?;
    if retired && (result.tick.is_some() || result.matched != 0 || result.burn != 0 || result.creator != 0
        || result.after != market || !result.proceeds.is_empty())
    {
        return Err(DeltaMismatch("retirement may only release escrow"));
    }
    if result.creator != 0 {
        if creator == Creator::Developer {
            pay_developer(builder, ctx, model, digest, b"moe3-developer-batch", result.creator)?;
        } else if let Some(line) = builder.state.model_line_or_founding(&model) {
            match builder.distribute_model_leg(
                ctx,
                &model,
                &digest,
                b"moe3-batch",
                &line,
                result.creator,
            ) {
                Err(PalwStateV2Error::BondBudgetRefused(_)) => result = settle(false)?,
                Err(e) => return Err(e),
                Ok(_) => {}
            }
        } else {
            result = settle(false)?
        }
    }
    let mut credits = BTreeMap::<Hash64, u128>::new();
    for (&id, f) in &result.fills {
        let order = book.orders()[&id];
        let owner = order.owner;
        let outcome: Outcome = (
            (digest, owner, order.side == Direction::Buy),
            (order.lots, f.lots, f.release.sompi, f.release.atoms),
        );
        builder.write_kernel_row_encoded_v1(TABLE, &index(FILL, id), Some(&outcome))?;
        builder.write_kernel_row(TABLE, index(OPEN, id), None)?;
        if f.release.atoms != 0 {
            let v = credits.entry(owner).or_default();
            *v = v
                .checked_add(f.release.atoms)
                .ok_or(DeltaMismatch("sell release overflow"))?;
        }
        refund(builder, ctx, id, owner, f.release.sompi)?;
    }
    for (&owner, assets) in &result.proceeds {
        if assets.atoms != 0 {
            let v = credits.entry(owner).or_default();
            *v = v
                .checked_add(assets.atoms)
                .ok_or(DeltaMismatch("buy amount overflow"))?;
        }
        SellerLeg::Auction { receipt: digest }.queue(builder, ctx, model, owner, assets.sompi)?;
    }
    for (owner, atoms) in credits {
        credit(builder, model, owner, atoms)?;
    }
    if result.tick.is_some() {
        builder.write_kernel_row_encoded_v1(
            TABLE,
            &key(b'n', model.as_byte_slice()),
            Some(&result.after),
        )?;
    }
    let fills = borsh::to_vec(&(&result.fills, &result.proceeds))
        .map_err(|_| DeltaMismatch("invalid batch output"))?;
    let receipt: Receipt = (
        (ctx.block, model, book.period, root),
        (
            result.price,
            result.matched,
            result.pool_lots,
            result.burn,
            result.creator,
        ),
        blake2b_512_keyed(b"MISAKA/auction/fills/v1", &fills),
    );
    if builder.extras.batch_auction.and_then(|p| p.mdc).is_some_and(|t| t.rolling())
        && builder.state.kernel_route.as_ref().is_some_and(|r| r.aux.contains_key(&(TABLE, index(CLOSE, digest)))) {
        return Err(DeltaMismatch("duplicate MDC clearing"));
    }
    builder.write_kernel_row_encoded_v1(TABLE, &index(CLOSE, digest), Some(&receipt))?;
    if stage.is_some() {
        venue::pricing::record(builder, ctx, &book, &result, digest)?;
    }
    if let Some(trial) = builder.extras.batch_auction.and_then(|p| p.mdc) {
        mdc::enqueue(builder, trial, ctx.daa_score, digest, result.burn)?;
    }
    builder.model_moves += 1;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_kernel_route_v1::{PalwKernelRouteStateV1, palw_kernel_route_policy_v1};
    use crate::palw_model_market_v1::moe3::MarketAmounts;
    use misaka_palw_kernel::rows::LedgerScalarsV1;

    #[test]
    fn selected_orders_reserve_cancel_close_and_replay() { selected_round(16); }

    #[test]
    fn rolling_orders_reserve_cancel_close_and_replay() { selected_round(0); }

    fn selected_round(max_events: u32) {
        let h = Hash64::from_u64_word;
        let (model, a, b) = (h(10), h(21), h(22));
        let params =
            PalwStateParamsV2::new(100, 10, 40, 20, 500, 1000, h(1), 4, 1000, 100, 1000, 0)
                .unwrap();
        let mut state = PalwChainStateV2::genesis();
        let mut route = PalwKernelRouteStateV1::new(
            palw_kernel_route_policy_v1(h(1), h(2)),
            None,
            LedgerScalarsV1 { daa: 7, burned: 0 },
        );
        let initial = MarketAmounts {
            virtual_cash: 950000,
            real_cash: 0,
            seed_floor: 0,
            inventory: 100,
            holders: 100,
            issued: 200,
            retired: 0,
        };
        state.classes.insert(
            model,
            PalwClassStateV2 {
                artifact_root: model,
                slash_value_per_pwu: 1,
                pwu_rule: PalwPwuRuleV2::MaxPerAttempt(1),
                status: PalwClassStatusV2::Active,
                registered_daa: 0,
                registrant_bond: None,
                fused_attention: false,
            },
        );
        route.aux.insert(
            (TABLE, key(b'z', model.as_byte_slice())),
            borsh::to_vec(&model).unwrap(),
        );
        route.aux.insert(
            (TABLE, key(b'n', model.as_byte_slice())),
            borsh::to_vec(&initial).unwrap(),
        );
        route.aux.insert(
            (TABLE, wallet_position(model, b)),
            borsh::to_vec(&100u128).unwrap(),
        );
        state.kernel_route = Some(route);
        state.check_market_checkpoint_v1(None).unwrap();
        let mut fragmented = state.clone();
        let bond = PalwBondKeyV2(crate::tx::TransactionOutpoint::new(h(31), 2));
        let account = (TABLE, position(model, bond));
        let balances = &mut fragmented.kernel_route.as_mut().unwrap().aux;
        balances.insert((TABLE, wallet_position(model, b)), borsh::to_vec(&60u128).unwrap());
        balances.insert(account.clone(), borsh::to_vec(&40u128).unwrap());
        fragmented.check_position_supply().unwrap();
        // Each owner is below the cap individually, but together they exceed it.
        fragmented.kernel_route.as_mut().unwrap().aux.insert(account, borsh::to_vec(&41u128).unwrap());
        assert!(fragmented.check_position_supply().is_err());
        let mut orphan = state.clone();
        orphan.kernel_route.as_mut().unwrap().aux.insert((TABLE, wallet_position(h(91), b)), borsh::to_vec(&1u128).unwrap());
        assert!(orphan.check_position_supply().is_err());
        let before = state.state_root();
        let profile = Profile {
            activation_daa: 10,
            max_step_ms: PERIOD_MS,
            lot_atoms: 1,
            max_tick: 150,
            max_orders: 8,
            max_lots: 50,
            listing: None,
            mdc: Some(mdc::Trial {
                base_7_days: 7_000_000 * 100_000_000,
                supply_limit: u64::MAX,
                max_events,
                maturity_daa: 2,
            }),
        };
        let extras = PalwTransitionExtrasV1 {
            batch_auction: Some(profile),
            moe3_burn_only: max_events == 0,
            current_protocol_cut: Some(1),
            ..Default::default()
        };
        let point = PalwBlockContextV2 {
            block: h(50),
            daa_score: 11,
            blue_score: 10,
            subsidy: 0,
        };
        let mut builder =
            TransitionBuilder::new(&state, &params, false, false, false, false, &extras);
        let order = |side| Order {
            genesis: h(1),
            model,
            bond: None,
            deadline: 20,
            side,
        };
        let limit = |buy, lots, nonce| {
            order(Side::Limit {
                buy,
                lots,
                nonce,
                tick: 100,
                period: 0,
                max_fee: 10000,
                expires_ms: PERIOD_MS,
            })
        };
        advance_at(&mut builder, &point, profile, 127).unwrap();
        accept_order(&mut builder, &point, limit(false, 2, 0), b, h(51)).unwrap();
        assert_eq!(builder.state.moe3_wallet_atoms(model, b), 98);
        builder.state.check_position_supply().unwrap();
        assert!(builder.state.check_market_checkpoint_v1(None).is_err());
        // Sell locks are debited at acceptance. Queries must not deduct them again.
        assert_eq!(builder.state.moe3_position_view(model, b, a, None).unwrap().balance, 98);
        for free in [99u128, u128::MAX] {
            let mut broken = builder.state.clone();
            broken.kernel_route.as_mut().unwrap().aux.insert(
                (TABLE, wallet_position(model, b)),
                borsh::to_vec(&free).unwrap(),
            );
            assert!(broken.check_position_supply().is_err());
            assert_eq!(broken.moe3_position_view(model, b, a, None).err().unwrap().kind(), std::io::ErrorKind::InvalidData);
        }
        let preview = |ord| {
            builder
                .state
                .preview_batch_limit(profile, ord, b, point.daa_score, Some(1))
                .unwrap()
        };
        assert!(preview(limit(true, 1, 1)).is_none());
        assert!(preview(limit(false, 1, 0)).is_none());
        assert!(preview(limit(false, 49, 1)).is_none());
        assert_eq!(preview(limit(false, 1, 1)).unwrap().0.atoms, 1);
        assert_eq!(open_count(&builder.state), 1);
        accept_order(
            &mut builder,
            &point,
            order(Side::Cancel {
                period: 0,
                target: h(51),
                nonce: 1,
            }),
            b,
            h(52),
        )
        .unwrap();
        assert_eq!(builder.state.moe3_wallet_atoms(model, b), 100);
        assert_eq!(builder.state.moe3_position_view(model, b, a, None).unwrap().balance, 100);
        accept_order(&mut builder, &point, limit(false, 1, 2), b, h(53)).unwrap();
        accept_order(&mut builder, &point, limit(true, 2, 0), a, h(54)).unwrap();
        advance_at(&mut builder, &point, profile, 126 + PERIOD_MS).unwrap();
        assert_eq!(open_count(&builder.state), 2);
        assert_eq!(
            reservations::balances(&builder.state, model, a).unwrap(),
            (20000, 0)
        );
        assert_eq!(
            reservations::balances(&builder.state, model, b).unwrap(),
            (0, 1)
        );
        let route = builder.state.kernel_route.as_ref().unwrap();
        let mut missing = route.clone();
        missing.aux.retain(|(_, k), _| !reservations::recognizes(k));
        assert!(check_snapshot(&missing, &BTreeSet::new(), None).is_err());
        check_snapshot(
            route,
            &BTreeSet::new(),
            Some(&builder.state.pending_payouts),
        )
        .unwrap();
        assert!(check_snapshot(route, &BTreeSet::from([h(54)]), None).is_err());
        let mut bad = route.clone();
        assert_eq!(burn_only_book(route), extras.moe3_burn_only);
        let mut wrong = extras.clone();
        wrong.moe3_burn_only = !extras.moe3_burn_only;
        let mut fork = TransitionBuilder::new(&builder.state, &params, false, false, false, false, &wrong);
        assert!(matches!(advance_at(&mut fork, &point, profile, PERIOD_MS),
            Err(DeltaMismatch("cannot reprice an existing auction"))));
        assert!(fork.entries.is_empty());
        bad.aux.insert((TABLE, BURN_ONLY.to_vec()), (profile.activation_daa + 1).to_le_bytes().to_vec());
        assert!(check_snapshot(&bad, &BTreeSet::new(), None).is_err());
        bad.aux.remove(&(TABLE, CLOCK.to_vec()));
        assert!(check_snapshot(&bad, &BTreeSet::new(), None).is_err());
        let ids = [h(53), h(54)];
        assert!(builder.state.auction_orders(&[]).is_err());
        assert!(builder.state.auction_orders(&[h(53), h(53)]).is_err());
        let active = builder.state.auction_orders(&ids).unwrap();
        assert_eq!(active["orders"][h(53).to_string()]["ownerReservedModelAtoms"], "1");
        assert_eq!(active["orders"][h(54).to_string()]["ownerReservedSompi"], "20000");
        let mid = builder.state.state_root();
        let split = builder.entries.len();
        let end = PalwBlockContextV2 {
            block: h(55),
            daa_score: 12,
            blue_score: 11,
            subsidy: 0,
        };
        // A preserved fixed-period book may cross its first close after
        // retirement. Both owners receive escrow, with no swap or new burn.
        {
            use crate::palw_bmr1::{ReceiptScope, RetirementLotScope};
            use crate::palw_tb1::mad2_admission::retirement::{Ballot, Record};
            let mut fork = TransitionBuilder::new(&builder.state, &params, false, false, false, false, &extras);
            let retired = Record {
                ballot: Ballot {
                    genesis: h(1), parent: point.block, state_root: mid, case_id: h(82), opening: h(81), model,
                    artifact: model, sequence: 1, deadline: 70, market: initial,
                    lots: RetirementLotScope { digest: h(83), count: 0, registrant_sompi: 0, mining_sompi: 0 },
                    receipts: ReceiptScope { digest: h(84), claims: 0, remaining_quanta: 0, unissued_budget_sompi: 0 },
                },
                quorum: [1; 64], block: end.block, daa: end.daa_score,
            };
            fork.write_kernel_row(TABLE, key(b'n', model.as_byte_slice()), None).unwrap();
            fork.write_kernel_row_encoded_v1(TABLE, &index(b"BMR1/retired-model/", model), Some(&retired)).unwrap();
            fork.write_kernel_row_encoded_v1(TABLE, &index(b"BMR1/retired-root/", model), Some(&model)).unwrap();
            fork.state.check_position_supply().unwrap();
            advance_at(&mut fork, &end, profile, 127 + PERIOD_MS).unwrap();
            assert!(fork.state.moe3_market(model).is_none());
            assert_eq!(fork.state.moe3_wallet_atoms(model, b), 100);
            assert_eq!(fork.state.moe3_wallet_atoms(model, a), 0);
            assert_eq!(fork.state.pending_payout(&palw_model_refund_payout_key_v1(&h(54))).unwrap().amount, 20_000);
            assert_eq!(open_count(&fork.state), 0);
            fork.state.check_position_supply().unwrap();
            for e in fork.entries.iter().rev() {
                apply_delta_entry(&mut fork.state, e, true).unwrap();
            }
            assert_eq!(fork.state.state_root(), mid);
        }
        advance_at(&mut builder, &end, profile, 127 + PERIOD_MS).unwrap();
        assert_eq!(open_count(&builder.state), 0);
        assert_eq!(builder.state.moe3_wallet_atoms(model, a), 1);
        assert_eq!(builder.state.moe3_wallet_atoms(model, b), 99);
        assert_eq!(builder.state.moe3_market(model), Some(initial));
        assert_eq!(builder.state.moe3_next_nonce(model, b), Ok(3));
        assert_eq!(
            builder
                .state
                .pending_payout(&palw_model_refund_payout_key_v1(&h(54)))
                .unwrap()
                .amount,
            10000
        );
        let seller = model_payout_key(12, 0, &model, &b, b"moe3-batch-sell");
        assert_eq!(builder.state.pending_payout(&seller).unwrap().amount, 9025);
        assert_eq!(builder.state.mdc_trial().unwrap().unwrap().credit().0, 0);
        builder.state.check_position_supply().unwrap();
        let mut selected = builder.state.clone();
        selected.last_point = Some(end);
        let cursor = crate::palw_state_v2::exec_carrier::CURSOR;
        let put_clock = |s: &mut PalwChainStateV2, now: u64| {
            s.kernel_route.as_mut().unwrap().aux.insert((TABLE, cursor.to_vec()), borsh::to_vec(&(2u8, end.block, 0u64, now, true)).unwrap());
        };
        put_clock(&mut selected, 127 + PERIOD_MS + 1);
        selected.check_market_checkpoint_v1(Some(profile)).unwrap();
        assert!(selected.check_market_checkpoint_v1(Some(Profile { activation_daa: 9, ..profile })).is_err());
        put_clock(&mut selected, 126 + PERIOD_MS);
        assert!(selected.check_market_checkpoint_v1(Some(profile)).is_err());
        selected.last_point.as_mut().unwrap().daa_score = 11;
        assert!(mdc::history::validate_state(&selected).is_err());
        mdc::pending::check(&builder.state, end, &builder.entries[split..]).unwrap();
        assert!(mdc::pending::check(&builder.state, PalwBlockContextV2 { block: h(99), ..end }, &builder.entries[split..]).is_err());
        let closed = builder.state.auction_orders(&ids).unwrap();
        assert_eq!(closed["orders"][h(54).to_string()]["filledLots"], 1);
        assert_eq!(closed["orders"][h(53).to_string()]["clearing"], closed["orders"][h(54).to_string()]["clearing"]);
        if max_events != 0 {
            println!("auction-pair {}", serde_json::json!({"before":active,"after":closed}));
        }
        let mut with_bound = extras.clone();
        with_bound.batch_protected_before = Some(13);
        let future = PalwTransitionExtrasV1 { batch_protected_before: Some(15), ..with_bound.clone() };
        let mut invalid = TransitionBuilder::new(&builder.state, &params, false, false, false, false, &future);
        assert!(mdc::mature(&mut invalid, profile.mdc.unwrap(), PERIOD_MS, 14).is_err());
        assert!(invalid.entries.is_empty());
        let mut resumed = TransitionBuilder::new(
            &builder.state,
            &params,
            false,
            false,
            false,
            false,
            &with_bound,
        );
        let mature = PalwBlockContextV2 {
            block: h(56),
            daa_score: 14,
            blue_score: 13,
            subsidy: 0,
        };
        let tick = crate::palw_model_market_v1::moe3::mdc24::TICK;
        advance_at(&mut resumed, &mature, profile, 127 + PERIOD_MS + tick).unwrap();
        let mdc = resumed.state.mdc_trial().unwrap().unwrap();
        assert_eq!(resumed.state.mdc_trial_with_terms().unwrap(), Some((profile.mdc.unwrap(), mdc)));
        mdc::pending::check(&resumed.state, mature, &resumed.entries).unwrap();
        assert!(mdc::pending::check(&resumed.state, PalwBlockContextV2 { daa_score: 13, ..mature }, &resumed.entries).is_err());
        assert_eq!(mdc.credit().0, 780);
        assert_eq!(mdc.extra(), 0);
        let next = PalwBlockContextV2 {
            block: h(57),
            daa_score: 15,
            blue_score: 14,
            subsidy: 0,
        };
        advance_at(&mut resumed, &next, profile, 127 + PERIOD_MS + 2 * tick).unwrap();
        let mdc = resumed.state.mdc_trial().unwrap().unwrap();
        assert_eq!((mdc.credit().0, mdc.extra()), (780, 1));
        check_snapshot(
            resumed.state.kernel_route.as_ref().unwrap(),
            &BTreeSet::new(),
            Some(&resumed.state.pending_payouts),
        )
        .unwrap();
        let query = resumed.state.auction_status(Some(h(54))).unwrap();
        assert_eq!(query["order"]["filledLots"], 1);
        assert_eq!(query["order"]["releasedSompi"], 10000);
        assert_eq!(query["order"]["clearing"]["burnSompi"], 975);
        assert_eq!(query["mdcTrial"]["generated"], "780");
        assert_eq!(
            resumed.state.auction_status(Some(h(51))).unwrap()["order"]["status"],
            "cancelled"
        );
        let paid_root = resumed.state.state_root();
        let journal: Vec<PalwDeltaEntryV2> =
            borsh::from_slice(&borsh::to_vec(&resumed.entries).unwrap()).unwrap();
        for e in journal.iter().rev() {
            apply_delta_entry(&mut resumed.state, e, true).unwrap()
        }
        assert_eq!(resumed.state.state_root(), builder.state.state_root());
        assert_eq!(resumed.state.mdc_trial().unwrap().unwrap().credit().0, 0);
        assert_eq!(resumed.state.mdc_trial_with_terms().unwrap(), builder.state.mdc_trial_with_terms().unwrap());
        for e in &journal {
            apply_delta_entry(&mut resumed.state, e, false).unwrap()
        }
        assert_eq!(resumed.state.state_root(), paid_root);
        let after = builder.state.state_root();
        let bytes = borsh::to_vec(&builder.entries).unwrap();
        #[cfg(not(target_arch = "wasm32"))]
        storage_tests::reopen(&state, before, after, &bytes);
        let journal: Vec<PalwDeltaEntryV2> = borsh::from_slice(&bytes).unwrap();
        for e in journal[split..].iter().rev() {
            apply_delta_entry(&mut builder.state, e, true).unwrap()
        }
        assert_eq!(builder.state.state_root(), mid);
        assert_eq!(
            builder.state.auction_status(Some(h(54))).unwrap()["order"]["status"],
            "open"
        );
        assert_eq!(open_count(&builder.state), 2);
        for e in journal[..split].iter().rev() {
            apply_delta_entry(&mut builder.state, e, true).unwrap()
        }
        assert_eq!(builder.state.state_root(), before);
        for e in &journal {
            apply_delta_entry(&mut builder.state, e, false).unwrap()
        }
        assert_eq!(builder.state.state_root(), after);
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod storage_tests;
